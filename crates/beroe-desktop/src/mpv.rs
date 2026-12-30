use std::collections::VecDeque;
use std::ffi::{c_char, c_double, c_int, c_void, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use beroe_backend::{
    BackendError, BackendResult, GlFboTarget, NullVideoPlayerBackend, PlayerEvent, RenderMode,
    VideoPlayerBackend,
};
use beroe_models::{PlaybackPlan, SubtitleDelivery};

pub use crate::mpv_ffi::ensure_c_numeric_locale;
use crate::mpv_ffi::{
    candidate_libmpv_names, mpv_event_end_file, mpv_event_log_message, mpv_event_property,
    mpv_handle, mpv_opengl_fbo, mpv_opengl_init_params, mpv_render_context, mpv_render_param,
    MpvLibrary, MPV_END_FILE_REASON_EOF, MPV_END_FILE_REASON_ERROR, MPV_END_FILE_REASON_QUIT,
    MPV_END_FILE_REASON_REDIRECT, MPV_END_FILE_REASON_STOP, MPV_ERROR_LOADING_FAILED,
    MPV_ERROR_SUCCESS, MPV_ERROR_UNKNOWN_FORMAT, MPV_ERROR_UNSUPPORTED, MPV_ERROR_VO_INIT_FAILED,
    MPV_EVENT_END_FILE, MPV_EVENT_FILE_LOADED, MPV_EVENT_LOG_MESSAGE, MPV_EVENT_NONE,
    MPV_EVENT_PLAYBACK_RESTART, MPV_EVENT_PROPERTY_CHANGE, MPV_EVENT_SEEK, MPV_EVENT_SHUTDOWN,
    MPV_EVENT_START_FILE, MPV_FORMAT_DOUBLE, MPV_FORMAT_FLAG, MPV_FORMAT_INT64,
    MPV_RENDER_API_TYPE_OPENGL, MPV_RENDER_PARAM_API_TYPE, MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
    MPV_RENDER_PARAM_FLIP_Y, MPV_RENDER_PARAM_INVALID, MPV_RENDER_PARAM_OPENGL_FBO,
    MPV_RENDER_PARAM_OPENGL_INIT_PARAMS, MPV_RENDER_UPDATE_FRAME,
};

const OBS_TIME_POS: u64 = 1;
const OBS_DURATION: u64 = 2;
const OBS_PAUSE: u64 = 3;
const OBS_PAUSED_FOR_CACHE: u64 = 4;
const OBS_CACHE_BUFFERING: u64 = 5;
const OBS_MUTE: u64 = 6;
const OBS_SEEKABLE: u64 = 7;

const POSITION_EVENT_MIN_INTERVAL: Duration = Duration::from_millis(250);

type GlProcAddressResolver = Box<dyn FnMut(&str) -> *const c_void>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MpvLibraryProbe {
    pub library_name: String,
    pub client_api_major: u32,
    pub client_api_minor: u32,
}

unsafe extern "C" fn trampoline_get_proc_address(
    ctx: *mut c_void,
    name: *const c_char,
) -> *mut c_void {
    catch_unwind(AssertUnwindSafe(|| {
        if name.is_null() {
            return ptr::null_mut();
        }
        let raw_ptr = if ctx.is_null() {
            unsafe { sdl2::sys::SDL_GL_GetProcAddress(name) as *const c_void }
        } else {
            let resolver = unsafe { &mut *ctx.cast::<GlProcAddressResolver>() };
            let symbol = unsafe { CStr::from_ptr(name) }.to_string_lossy();
            resolver(symbol.as_ref())
        };
        crate::window::sanitize_gl_proc_ptr(raw_ptr) as *mut c_void
    }))
    .unwrap_or(ptr::null_mut())
}

unsafe extern "C" fn trampoline_render_update(cb_ctx: *mut c_void) {
    let _ = catch_unwind(|| {
        if !cb_ctx.is_null() {
            let flag = unsafe { &*cb_ctx.cast::<AtomicBool>() };
            flag.store(true, Ordering::Release);
        }
    });
}

fn resolve_plan_mpv_aid(plan: &PlaybackPlan) -> Option<u32> {
    if plan.requires_renegotiation_for_audio_switch() {
        // Jellyfin HLS muxes only the negotiated audio stream as track #1 in master.m3u8.
        return Some(1);
    }
    let audio_idx = plan.selected_audio_stream_index?;
    if let Some(ord) = plan.player_audio_track_ordinal(audio_idx) {
        Some((ord + 1) as u32)
    } else if plan.audio_tracks.is_empty() {
        Some(audio_idx.max(1))
    } else {
        None
    }
}

fn map_direct_audio_stream_to_aid(
    audio_stream_indices: &[u32],
    stream_index: u32,
) -> BackendResult<u32> {
    if let Some(pos) = audio_stream_indices
        .iter()
        .position(|&idx| idx == stream_index)
    {
        Ok((pos + 1) as u32)
    } else if audio_stream_indices.is_empty() {
        Ok(stream_index.max(1))
    } else {
        Err(BackendError::InvalidParameter {
            detail: format!("unknown audio stream {stream_index}"),
        })
    }
}

fn collect_embedded_subtitle_indices(plan: &PlaybackPlan) -> Vec<u32> {
    plan.subtitle_tracks
        .iter()
        .filter(|s| !s.is_external)
        .map(|s| s.index)
        .collect()
}

fn map_embedded_subtitle_to_sid(embedded_indices: &[u32], stream_index: u32) -> Option<u32> {
    embedded_indices
        .iter()
        .position(|&idx| idx == stream_index)
        .map(|pos| (pos + 1) as u32)
}

#[derive(Clone, Debug)]
struct MpvSessionState {
    position_ms: u64,
    duration_ms: Option<u64>,
    paused: bool,
    muted: bool,
    seekable: bool,
    buffering: bool,
    seek_in_flight: bool,
    has_active_media: bool,
    load_generation: u64,
    awaiting_load_generation: Option<u64>,
    started_current_load: bool,
    audio_switch_requires_renegotiation: bool,
    allow_av1_fallback: bool,
}

impl Default for MpvSessionState {
    fn default() -> Self {
        Self {
            position_ms: 0,
            duration_ms: None,
            paused: true,
            muted: false,
            seekable: true,
            buffering: false,
            seek_in_flight: false,
            has_active_media: false,
            load_generation: 0,
            awaiting_load_generation: None,
            started_current_load: false,
            audio_switch_requires_renegotiation: false,
            allow_av1_fallback: false,
        }
    }
}

impl MpvSessionState {
    fn begin_load(&mut self, plan: &PlaybackPlan) {
        self.load_generation = self.load_generation.wrapping_add(1);
        self.awaiting_load_generation = Some(self.load_generation);
        self.started_current_load = false;
        self.audio_switch_requires_renegotiation = plan.requires_renegotiation_for_audio_switch();
        self.allow_av1_fallback = plan.allow_av1_fallback;
        self.position_ms = plan.start_position_ms;
        self.duration_ms = plan.duration_ms;
        self.buffering = false;
        self.seek_in_flight = false;
        self.seekable = true;
        self.has_active_media = true;
        self.paused = false;
    }

    fn rollback_failed_load(&mut self) {
        self.awaiting_load_generation = None;
        self.started_current_load = false;
        self.has_active_media = false;
        self.paused = true;
    }

    fn reset_stopped(&mut self) {
        self.load_generation = self.load_generation.wrapping_add(1);
        self.awaiting_load_generation = None;
        self.started_current_load = false;
        self.has_active_media = false;
        self.paused = true;
        self.buffering = false;
        self.seek_in_flight = false;
        self.position_ms = 0;
        self.duration_ms = None;
    }

    const fn ignores_stale_pre_start_events(&self) -> bool {
        self.awaiting_load_generation.is_some() && !self.started_current_load
    }

    fn on_start_file(&mut self) {
        if self.awaiting_load_generation.is_some() || self.has_active_media {
            self.started_current_load = true;
            self.has_active_media = true;
        }
    }

    fn on_file_loaded(&mut self) -> bool {
        if self.awaiting_load_generation.take().is_some() || self.has_active_media {
            self.started_current_load = true;
            self.has_active_media = true;
            true
        } else {
            false
        }
    }

    fn on_end_file(&mut self, reason: c_int) -> bool {
        match reason {
            MPV_END_FILE_REASON_REDIRECT => {
                if self.has_active_media || self.awaiting_load_generation.is_some() {
                    self.awaiting_load_generation = Some(self.load_generation);
                    self.started_current_load = false;
                    self.has_active_media = true;
                }
                false
            }
            MPV_END_FILE_REASON_STOP => {
                // `loadfile ... replace` emits STOP for the previous stream right before START_FILE.
                if self.awaiting_load_generation.is_none() {
                    self.has_active_media = false;
                    self.paused = true;
                }
                false
            }
            MPV_END_FILE_REASON_QUIT => {
                self.awaiting_load_generation = None;
                self.started_current_load = false;
                self.has_active_media = false;
                self.paused = true;
                false
            }
            MPV_END_FILE_REASON_EOF | MPV_END_FILE_REASON_ERROR => {
                if self.ignores_stale_pre_start_events() {
                    false
                } else {
                    self.awaiting_load_generation = None;
                    self.started_current_load = false;
                    self.has_active_media = false;
                    self.paused = true;
                    true
                }
            }
            _ => false,
        }
    }
}

/// Detach or drop before destroying the owning GL context so `mpv_render_context_free` runs with GL current.
pub struct DesktopMpvBackend {
    lib: Arc<MpvLibrary>,
    mpv: *mut mpv_handle,
    render_ctx: *mut mpv_render_context,
    gl_proc_resolver: Option<Box<GlProcAddressResolver>>,
    frame_ready_flag: Arc<AtomicBool>,
    events: VecDeque<PlayerEvent>,
    state: MpvSessionState,
    pending_external_sub_url: Option<String>,
    audio_stream_indices: Vec<u32>,
    embedded_subtitle_stream_indices: Vec<u32>,
    external_subtitle_urls: Vec<(u32, String)>,
    last_position_emit: Option<Instant>,
    last_log_error: Option<String>,
}

impl std::fmt::Debug for DesktopMpvBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DesktopMpvBackend")
            .field("library", &self.lib.loaded_name())
            .field("has_render_ctx", &(!self.render_ctx.is_null()))
            .field("position_ms", &self.state.position_ms)
            .field("duration_ms", &self.state.duration_ms)
            .field("paused", &self.state.paused)
            .field("muted", &self.state.muted)
            .finish()
    }
}

impl DesktopMpvBackend {
    pub fn probe_library() -> BackendResult<MpvLibraryProbe> {
        let lib = MpvLibrary::load()?;
        #[allow(clippy::useless_conversion)]
        let raw_ver = u64::from(unsafe { (lib.client_api_version)() });
        Ok(MpvLibraryProbe {
            library_name: lib.loaded_name().to_string(),
            client_api_major: ((raw_ver >> 16) & 0xFFFF) as u32,
            client_api_minor: (raw_ver & 0xFFFF) as u32,
        })
    }

    pub fn candidate_library_names() -> &'static [&'static str] {
        candidate_libmpv_names()
    }

    pub fn new_sdl() -> BackendResult<Self> {
        let mut backend = Self::new_headless()?;
        backend.attach_sdl_opengl_context()?;
        Ok(backend)
    }

    pub fn new<F>(get_proc_address: F) -> BackendResult<Self>
    where
        F: FnMut(&str) -> *const c_void + 'static,
    {
        let mut backend = Self::new_headless()?;
        backend.attach_opengl_context(get_proc_address)?;
        Ok(backend)
    }

    pub fn with_library_path<F>(path: &Path, get_proc_address: F) -> BackendResult<Self>
    where
        F: FnMut(&str) -> *const c_void + 'static,
    {
        let lib = Arc::new(MpvLibrary::load_from_path(path)?);
        let mut backend = Self::from_loaded_library(lib)?;
        backend.attach_opengl_context(get_proc_address)?;
        Ok(backend)
    }

    pub fn new_headless() -> BackendResult<Self> {
        let lib = Arc::new(MpvLibrary::load()?);
        Self::from_loaded_library(lib)
    }

    fn from_loaded_library(lib: Arc<MpvLibrary>) -> BackendResult<Self> {
        ensure_c_numeric_locale();

        let mpv = unsafe { (lib.create)() };
        if mpv.is_null() {
            return Err(BackendError::NativeCallFailed {
                operation: "mpv_create",
                code: None,
                message: "mpv_create returned null".to_string(),
            });
        }

        let mut backend = Self {
            lib,
            mpv,
            render_ctx: ptr::null_mut(),
            gl_proc_resolver: None,
            frame_ready_flag: Arc::new(AtomicBool::new(false)),
            events: VecDeque::with_capacity(32),
            state: MpvSessionState::default(),
            pending_external_sub_url: None,
            audio_stream_indices: Vec::new(),
            embedded_subtitle_stream_indices: Vec::new(),
            external_subtitle_urls: Vec::new(),
            last_position_emit: None,
            last_log_error: None,
        };

        backend.configure_pre_init_options()?;

        let init_rc = unsafe { (backend.lib.initialize)(backend.mpv) };
        if init_rc < MPV_ERROR_SUCCESS {
            return Err(backend.native_err("mpv_initialize", init_rc));
        }

        backend.register_observers()?;
        Ok(backend)
    }

    pub fn attach_sdl_opengl_context(&mut self) -> BackendResult<()> {
        if !self.render_ctx.is_null() {
            return Ok(());
        }
        self.attach_opengl_context_raw(ptr::null_mut())
    }

    pub fn attach_opengl_context<F>(&mut self, get_proc_address: F) -> BackendResult<()>
    where
        F: FnMut(&str) -> *const c_void + 'static,
    {
        if !self.render_ctx.is_null() {
            return Ok(());
        }

        let mut boxed_resolver: Box<GlProcAddressResolver> = Box::new(Box::new(get_proc_address));
        let ctx_ptr = (&mut *boxed_resolver as *mut GlProcAddressResolver).cast::<c_void>();
        self.attach_opengl_context_raw(ctx_ptr)?;
        self.gl_proc_resolver = Some(boxed_resolver);
        Ok(())
    }

    fn attach_opengl_context_raw(
        &mut self,
        get_proc_address_ctx: *mut c_void,
    ) -> BackendResult<()> {
        let mut gl_init = mpv_opengl_init_params {
            get_proc_address: Some(trampoline_get_proc_address),
            get_proc_address_ctx,
            extra_exts_v1_compat: ptr::null(),
        };

        let mut params = [
            mpv_render_param {
                type_: MPV_RENDER_PARAM_API_TYPE,
                data: MPV_RENDER_API_TYPE_OPENGL.as_ptr() as *mut c_void,
            },
            mpv_render_param {
                type_: MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                data: (&mut gl_init as *mut mpv_opengl_init_params).cast::<c_void>(),
            },
            mpv_render_param {
                type_: MPV_RENDER_PARAM_INVALID,
                data: ptr::null_mut(),
            },
        ];

        let mut out_ctx: *mut mpv_render_context = ptr::null_mut();
        let rc = unsafe {
            (self.lib.render_context_create)(&mut out_ctx, self.mpv, params.as_mut_ptr())
        };
        if rc < MPV_ERROR_SUCCESS || out_ctx.is_null() {
            return Err(self.native_err("mpv_render_context_create", rc));
        }

        let flag_ptr = Arc::as_ptr(&self.frame_ready_flag) as *mut c_void;
        unsafe {
            (self.lib.render_context_set_update_callback)(
                out_ctx,
                Some(trampoline_render_update),
                flag_ptr,
            );
        }

        self.render_ctx = out_ctx;
        Ok(())
    }

    pub fn detach_opengl_context(&mut self) {
        if !self.render_ctx.is_null() {
            unsafe {
                (self.lib.render_context_set_update_callback)(
                    self.render_ctx,
                    None,
                    ptr::null_mut(),
                );
                (self.lib.render_context_free)(self.render_ctx);
            }
            self.render_ctx = ptr::null_mut();
        }
        self.gl_proc_resolver = None;
        self.frame_ready_flag.store(false, Ordering::Release);
    }

    pub fn report_gl_swap(&mut self) {
        if !self.render_ctx.is_null() {
            unsafe {
                (self.lib.render_context_report_swap)(self.render_ctx);
            }
        }
    }

    pub fn loaded_library_name(&self) -> &str {
        self.lib.loaded_name()
    }

    pub fn has_opengl_context(&self) -> bool {
        !self.render_ctx.is_null()
    }

    fn configure_pre_init_options(&mut self) -> BackendResult<()> {
        self.set_option_str("vo", "libmpv")?;
        self.set_option_str("hwdec", "auto-safe")?;
        for (k, v) in [
            ("sub-ass", "yes"),
            ("sub-ass-override", "no"),
            ("embeddedfonts", "yes"),
            ("sub-visibility", "yes"),
            ("osc", "no"),
            ("osd-level", "0"),
            ("terminal", "no"),
            ("input-default-bindings", "no"),
            ("input-vo-keyboard", "no"),
            ("ytdl", "no"),
            ("keep-open", "no"),
            ("idle", "yes"),
            ("cache", "yes"),
            ("demuxer-max-bytes", "134217728"),
            ("audio-client-name", "Beroe"),
            ("title", "Beroe"),
        ] {
            let _ = self.set_option_str(k, v);
        }
        Ok(())
    }

    fn register_observers(&mut self) -> BackendResult<()> {
        unsafe {
            let _ = (self.lib.request_log_messages)(self.mpv, c"error".as_ptr());
        }

        self.observe_prop(OBS_TIME_POS, "time-pos", MPV_FORMAT_DOUBLE)?;
        self.observe_prop(OBS_DURATION, "duration", MPV_FORMAT_DOUBLE)?;
        self.observe_prop(OBS_PAUSE, "pause", MPV_FORMAT_FLAG)?;
        self.observe_prop(OBS_PAUSED_FOR_CACHE, "paused-for-cache", MPV_FORMAT_FLAG)?;
        self.observe_prop(
            OBS_CACHE_BUFFERING,
            "cache-buffering-state",
            MPV_FORMAT_INT64,
        )?;
        let _ = self.observe_prop(OBS_MUTE, "mute", MPV_FORMAT_FLAG);
        let _ = self.observe_prop(OBS_SEEKABLE, "seekable", MPV_FORMAT_FLAG);
        Ok(())
    }

    fn observe_prop(&mut self, userdata: u64, name: &str, format: c_int) -> BackendResult<()> {
        let c_name = Self::c_string("property_name", name)?;
        let rc =
            unsafe { (self.lib.observe_property)(self.mpv, userdata, c_name.as_ptr(), format) };
        if rc < MPV_ERROR_SUCCESS {
            Err(self.native_err("mpv_observe_property", rc))
        } else {
            Ok(())
        }
    }

    fn set_option_str(&mut self, name: &str, value: &str) -> BackendResult<()> {
        let c_name = Self::c_string("option_name", name)?;
        let c_val = Self::c_string("option_value", value)?;
        let rc = unsafe { (self.lib.set_option_string)(self.mpv, c_name.as_ptr(), c_val.as_ptr()) };
        if rc < MPV_ERROR_SUCCESS {
            Err(self.native_err("mpv_set_option_string", rc))
        } else {
            Ok(())
        }
    }

    fn set_property_str(&mut self, name: &str, value: &str) -> BackendResult<()> {
        let c_name = Self::c_string("property_name", name)?;
        let c_val = Self::c_string("property_value", value)?;
        let rc =
            unsafe { (self.lib.set_property_string)(self.mpv, c_name.as_ptr(), c_val.as_ptr()) };
        if rc < MPV_ERROR_SUCCESS {
            Err(self.native_err("mpv_set_property_string", rc))
        } else {
            Ok(())
        }
    }

    fn set_property_flag(&mut self, name: &str, value: bool) -> BackendResult<()> {
        let c_name = Self::c_string("property_name", name)?;
        let mut flag: c_int = c_int::from(value);
        let rc = unsafe {
            (self.lib.set_property)(
                self.mpv,
                c_name.as_ptr(),
                MPV_FORMAT_FLAG,
                (&mut flag as *mut c_int).cast::<c_void>(),
            )
        };
        if rc < MPV_ERROR_SUCCESS {
            Err(self.native_err("mpv_set_property", rc))
        } else {
            Ok(())
        }
    }

    fn set_property_f64(&mut self, name: &str, mut value: f64) -> BackendResult<()> {
        let c_name = Self::c_string("property_name", name)?;
        let rc = unsafe {
            (self.lib.set_property)(
                self.mpv,
                c_name.as_ptr(),
                MPV_FORMAT_DOUBLE,
                (&mut value as *mut c_double).cast::<c_void>(),
            )
        };
        if rc < MPV_ERROR_SUCCESS {
            Err(self.native_err("mpv_set_property", rc))
        } else {
            Ok(())
        }
    }

    fn get_property_f64(&self, name: &str) -> Option<f64> {
        let c_name = CString::new(name).ok()?;
        let mut out: c_double = 0.0;
        let rc = unsafe {
            (self.lib.get_property)(
                self.mpv,
                c_name.as_ptr(),
                MPV_FORMAT_DOUBLE,
                (&mut out as *mut c_double).cast::<c_void>(),
            )
        };
        if rc == MPV_ERROR_SUCCESS && out.is_finite() && out >= 0.0 {
            Some(out)
        } else {
            None
        }
    }

    fn run_command(&mut self, args: &[&str]) -> BackendResult<()> {
        let mut c_args = Vec::with_capacity(args.len());
        for &arg in args {
            c_args.push(Self::c_string("command_arg", arg)?);
        }
        let mut ptrs: Vec<*const c_char> = c_args.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(ptr::null());

        let rc = unsafe { (self.lib.command)(self.mpv, ptrs.as_ptr()) };
        if rc < MPV_ERROR_SUCCESS {
            Err(self.native_err("mpv_command", rc))
        } else {
            Ok(())
        }
    }

    fn apply_http_headers(&mut self, plan: &PlaybackPlan) -> BackendResult<()> {
        // Use `change-list` so commas inside `Authorization: MediaBrowser ...` are not split.
        let _ = self.run_command(&["change-list", "http-header-fields", "clr", ""]);
        for (key, val) in &plan.http_headers {
            let clean_key = key.replace(['\r', '\n'], "");
            let clean_val = val.replace(['\r', '\n'], "");
            let line = format!("{clean_key}: {clean_val}");
            self.run_command(&["change-list", "http-header-fields", "append", &line])?;
        }
        Ok(())
    }

    fn drain_stale_raw_events(&mut self) {
        for _ in 0..128 {
            let ev_ptr = unsafe { (self.lib.wait_event)(self.mpv, 0.0) };
            if ev_ptr.is_null() {
                break;
            }
            let ev = unsafe { *ev_ptr };
            if ev.event_id == MPV_EVENT_NONE {
                break;
            }
            if ev.event_id == MPV_EVENT_SHUTDOWN {
                self.state.reset_stopped();
            }
        }
    }

    fn pump_mpv_events(&mut self) {
        if self.frame_ready_flag.swap(false, Ordering::AcqRel) {
            let should_emit = if !self.render_ctx.is_null() {
                let flags = unsafe { (self.lib.render_context_update)(self.render_ctx) };
                (flags & MPV_RENDER_UPDATE_FRAME) != 0
            } else {
                true
            };
            if should_emit {
                self.events.push_back(PlayerEvent::FrameReady);
            }
        }

        for _ in 0..64 {
            let ev_ptr = unsafe { (self.lib.wait_event)(self.mpv, 0.0) };
            if ev_ptr.is_null() {
                break;
            }
            let ev = unsafe { *ev_ptr };
            if ev.event_id == MPV_EVENT_NONE {
                break;
            }
            self.handle_mpv_event(ev);
        }
    }

    fn handle_mpv_event(&mut self, ev: crate::mpv_ffi::mpv_event) {
        match ev.event_id {
            MPV_EVENT_START_FILE => {
                self.last_log_error = None;
                self.state.on_start_file();
                if self.state.has_active_media {
                    let _ = self.set_property_flag("pause", self.state.paused);
                }
            }
            MPV_EVENT_FILE_LOADED => {
                if self.state.on_file_loaded() {
                    let _ = self.set_property_flag("pause", self.state.paused);
                    if let Some(ext_sub_url) = self.pending_external_sub_url.take() {
                        let _ = self.run_command(&["sub-add", &ext_sub_url, "select"]);
                    }
                    if let Some(dur_sec) = self.get_property_f64("duration") {
                        self.state.duration_ms = Some((dur_sec * 1000.0).round() as u64);
                    }
                    self.events.push_back(PlayerEvent::Loaded {
                        duration_ms: self.state.duration_ms,
                    });
                    if !self.state.paused {
                        self.events.push_back(PlayerEvent::Playing);
                    }
                }
            }
            MPV_EVENT_SEEK => {
                if !self.state.ignores_stale_pre_start_events() {
                    self.state.seek_in_flight = true;
                }
            }
            MPV_EVENT_PLAYBACK_RESTART => {
                if self.state.ignores_stale_pre_start_events() {
                    return;
                }
                if let Some(pos_sec) = self.get_property_f64("time-pos") {
                    self.state.position_ms = (pos_sec * 1000.0).round() as u64;
                }
                if self.state.seek_in_flight {
                    self.state.seek_in_flight = false;
                    self.events.push_back(PlayerEvent::SeekCompleted {
                        position_ms: self.state.position_ms,
                    });
                }
            }
            MPV_EVENT_END_FILE if !ev.data.is_null() => {
                let end = unsafe { *ev.data.cast::<mpv_event_end_file>() };
                if !self.state.on_end_file(end.reason) {
                    return;
                }
                match end.reason {
                    MPV_END_FILE_REASON_EOF => {
                        self.events.push_back(PlayerEvent::EndOfStream);
                    }
                    MPV_END_FILE_REASON_ERROR => {
                        let base_msg = self.lib.error_message(end.error);
                        let detail = match self.last_log_error.take() {
                            Some(log_line) => format!("{base_msg}: {log_line}"),
                            None => base_msg,
                        };
                        let recoverable = self.state.allow_av1_fallback
                            || matches!(
                                end.error,
                                MPV_ERROR_LOADING_FAILED
                                    | MPV_ERROR_UNKNOWN_FORMAT
                                    | MPV_ERROR_UNSUPPORTED
                                    | MPV_ERROR_VO_INIT_FAILED
                            );
                        self.events.push_back(PlayerEvent::DecodeError {
                            message: detail,
                            recoverable,
                        });
                    }
                    _ => {}
                }
            }
            MPV_EVENT_LOG_MESSAGE if !ev.data.is_null() => {
                let log = unsafe { *ev.data.cast::<mpv_event_log_message>() };
                if !log.text.is_null() {
                    let text = unsafe { CStr::from_ptr(log.text) }
                        .to_string_lossy()
                        .trim()
                        .to_string();
                    if !text.is_empty() {
                        self.last_log_error = Some(text);
                    }
                }
            }
            MPV_EVENT_PROPERTY_CHANGE if !ev.data.is_null() => {
                let prop = unsafe { *ev.data.cast::<mpv_event_property>() };
                self.handle_property_change(ev.reply_userdata, prop);
            }
            MPV_EVENT_SHUTDOWN => {
                self.state.reset_stopped();
            }
            _ => {}
        }
    }

    fn handle_property_change(&mut self, userdata: u64, prop: mpv_event_property) {
        if prop.data.is_null() {
            return;
        }
        match (userdata, prop.format) {
            (OBS_TIME_POS, MPV_FORMAT_DOUBLE) => {
                if self.state.ignores_stale_pre_start_events() {
                    return;
                }
                let secs = unsafe { *prop.data.cast::<c_double>() };
                if secs.is_finite() && secs >= 0.0 {
                    let ms = (secs * 1000.0).round() as u64;
                    self.state.position_ms = ms;
                    let now = Instant::now();
                    if self.last_position_emit.is_none_or(|prev| {
                        now.saturating_duration_since(prev) >= POSITION_EVENT_MIN_INTERVAL
                    }) {
                        self.last_position_emit = Some(now);
                        self.events
                            .push_back(PlayerEvent::PositionUpdated { position_ms: ms });
                    }
                }
            }
            (OBS_DURATION, MPV_FORMAT_DOUBLE) => {
                if self.state.ignores_stale_pre_start_events() {
                    return;
                }
                let secs = unsafe { *prop.data.cast::<c_double>() };
                if secs.is_finite() && secs > 0.0 {
                    self.state.duration_ms = Some((secs * 1000.0).round() as u64);
                }
            }
            (OBS_PAUSE, MPV_FORMAT_FLAG) => {
                if self.state.ignores_stale_pre_start_events() {
                    return;
                }
                let flag = unsafe { *prop.data.cast::<c_int>() } != 0;
                if self.state.paused != flag {
                    self.state.paused = flag;
                    if self.state.has_active_media {
                        self.events.push_back(if flag {
                            PlayerEvent::Paused
                        } else {
                            PlayerEvent::Playing
                        });
                    }
                }
            }
            (OBS_PAUSED_FOR_CACHE, MPV_FORMAT_FLAG) => {
                if self.state.ignores_stale_pre_start_events() {
                    return;
                }
                let stalled = unsafe { *prop.data.cast::<c_int>() } != 0;
                if self.state.buffering != stalled {
                    self.state.buffering = stalled;
                    self.events.push_back(if stalled {
                        PlayerEvent::BufferingStarted
                    } else {
                        PlayerEvent::BufferingEnded
                    });
                }
            }
            (OBS_CACHE_BUFFERING, MPV_FORMAT_INT64) if self.state.buffering => {
                let pct = unsafe { *prop.data.cast::<i64>() }.clamp(0, 100) as u8;
                self.events
                    .push_back(PlayerEvent::BufferingProgress { percent: pct });
            }
            (OBS_MUTE, MPV_FORMAT_FLAG) => {
                self.state.muted = unsafe { *prop.data.cast::<c_int>() } != 0;
            }
            (OBS_SEEKABLE, MPV_FORMAT_FLAG) if !self.state.ignores_stale_pre_start_events() => {
                self.state.seekable = unsafe { *prop.data.cast::<c_int>() } != 0;
            }
            _ => {}
        }
    }

    fn c_string(field: &'static str, value: &str) -> BackendResult<CString> {
        CString::new(value).map_err(|_| BackendError::InvalidParameter {
            detail: format!("{field} contains interior nul"),
        })
    }

    fn native_err(&self, operation: &'static str, code: c_int) -> BackendError {
        BackendError::NativeCallFailed {
            operation,
            code: Some(code),
            message: self.lib.error_message(code),
        }
    }
}

impl VideoPlayerBackend for DesktopMpvBackend {
    fn render_mode(&self) -> RenderMode {
        RenderMode::OpenGlFramebuffer
    }

    fn load(&mut self, plan: &PlaybackPlan) -> BackendResult<()> {
        let url = plan.stream_url.trim();
        if url.is_empty() {
            return Err(BackendError::InvalidParameter {
                detail: "empty stream url".to_string(),
            });
        }

        self.drain_stale_raw_events();
        self.events.clear();

        self.audio_stream_indices = plan.audio_tracks.iter().map(|s| s.index).collect();
        self.embedded_subtitle_stream_indices = collect_embedded_subtitle_indices(plan);
        self.external_subtitle_urls = plan
            .subtitle_tracks
            .iter()
            .filter(|s| s.is_external)
            .filter_map(|s| s.delivery_url.as_ref().map(|u| (s.index, u.clone())))
            .collect();
        self.pending_external_sub_url = None;
        self.last_position_emit = None;
        self.last_log_error = None;

        self.apply_http_headers(plan)?;

        if plan.start_position_ms > 0 {
            let start_sec = format!("{:.3}", plan.start_position_ms as f64 / 1000.0);
            let _ = self.set_property_str("start", &start_sec);
        } else {
            let _ = self.set_property_str("start", "none");
        }

        if let Some(aid) = resolve_plan_mpv_aid(plan) {
            let _ = self.set_property_str("aid", &aid.to_string());
        } else {
            let _ = self.set_property_str("aid", "auto");
        }

        match &plan.subtitle_delivery {
            SubtitleDelivery::None
            | SubtitleDelivery::ExternalText { .. }
            | SubtitleDelivery::ServerBurnIn { .. } => {
                let _ = self.set_property_str("sid", "no");
            }
            SubtitleDelivery::Embedded {
                stream_index,
                external_url,
                ..
            } => {
                let _ = self.set_property_flag("sub-visibility", true);
                if let Some(ext_url) = external_url {
                    let _ = self.set_property_str("sid", "no");
                    self.pending_external_sub_url = Some(ext_url.clone());
                } else if let Some(sid) = map_embedded_subtitle_to_sid(
                    &self.embedded_subtitle_stream_indices,
                    *stream_index,
                ) {
                    let _ = self.set_property_str("sid", &sid.to_string());
                } else if self.embedded_subtitle_stream_indices.is_empty()
                    && plan.subtitle_tracks.is_empty()
                {
                    let _ = self.set_property_str("sid", &(*stream_index).max(1).to_string());
                } else {
                    let _ = self.set_property_str("sid", "auto");
                }
            }
        }

        self.state.begin_load(plan);
        let _ = self.set_property_flag("pause", false);
        if let Err(err) = self.run_command(&["loadfile", url, "replace"]) {
            self.state.rollback_failed_load();
            return Err(err);
        }
        Ok(())
    }

    fn play(&mut self) -> BackendResult<()> {
        self.set_property_flag("pause", false)?;
        self.state.paused = false;
        Ok(())
    }

    fn pause(&mut self) -> BackendResult<()> {
        self.set_property_flag("pause", true)?;
        self.state.paused = true;
        Ok(())
    }

    fn seek_ms(&mut self, position_ms: u64) -> BackendResult<()> {
        if !self.state.has_active_media {
            return Err(BackendError::NotInitialized {
                subsystem: "mpv stream",
            });
        }
        let target_sec = format!("{:.3}", position_ms as f64 / 1000.0);
        self.state.seek_in_flight = true;
        self.state.position_ms = position_ms;
        self.run_command(&["seek", &target_sec, "absolute"])
    }

    fn position_ms(&self) -> u64 {
        self.state.position_ms
    }

    fn duration_ms(&self) -> Option<u64> {
        self.state.duration_ms
    }

    fn is_paused(&self) -> bool {
        self.state.paused
    }

    fn set_volume(&mut self, volume_percent: u8) -> BackendResult<()> {
        self.set_property_f64("volume", f64::from(volume_percent.min(100)))
    }

    fn set_muted(&mut self, muted: bool) -> BackendResult<()> {
        self.set_property_flag("mute", muted)?;
        self.state.muted = muted;
        Ok(())
    }

    fn is_muted(&self) -> bool {
        self.state.muted
    }

    fn is_seekable(&self) -> bool {
        self.state.has_active_media && self.state.seekable
    }

    fn stop(&mut self) -> BackendResult<()> {
        if self.state.has_active_media || self.state.awaiting_load_generation.is_some() {
            let _ = self.run_command(&["stop"]);
        }
        let _ = self.set_property_str("start", "none");
        self.state.reset_stopped();
        self.pending_external_sub_url = None;
        self.last_position_emit = None;
        self.last_log_error = None;
        self.drain_stale_raw_events();
        self.events.clear();
        Ok(())
    }

    fn poll_event(&mut self) -> Option<PlayerEvent> {
        if self.events.is_empty() {
            self.pump_mpv_events();
        }
        self.events.pop_front()
    }

    fn render_gl_frame(&mut self, target: GlFboTarget) -> BackendResult<bool> {
        if self.render_ctx.is_null() {
            return Err(BackendError::NotInitialized {
                subsystem: "mpv render context",
            });
        }
        if target.width <= 0 || target.height <= 0 {
            return Ok(false);
        }

        if self.frame_ready_flag.swap(false, Ordering::AcqRel) {
            unsafe {
                let _ = (self.lib.render_context_update)(self.render_ctx);
            }
        }

        let mut fbo_desc = mpv_opengl_fbo {
            fbo: target.fbo_id as c_int,
            w: target.width,
            h: target.height,
            internal_format: target.internal_format as c_int,
        };
        let mut flip_y: c_int = c_int::from(target.flip_y);
        let mut block_for_target_time: c_int = 0;

        let mut params = [
            mpv_render_param {
                type_: MPV_RENDER_PARAM_OPENGL_FBO,
                data: (&mut fbo_desc as *mut mpv_opengl_fbo).cast::<c_void>(),
            },
            mpv_render_param {
                type_: MPV_RENDER_PARAM_FLIP_Y,
                data: (&mut flip_y as *mut c_int).cast::<c_void>(),
            },
            mpv_render_param {
                type_: MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                data: (&mut block_for_target_time as *mut c_int).cast::<c_void>(),
            },
            mpv_render_param {
                type_: MPV_RENDER_PARAM_INVALID,
                data: ptr::null_mut(),
            },
        ];

        let rc = unsafe { (self.lib.render_context_render)(self.render_ctx, params.as_mut_ptr()) };
        if rc < MPV_ERROR_SUCCESS {
            return Err(self.native_err("mpv_render_context_render", rc));
        }

        Ok(true)
    }

    fn report_gl_swap(&mut self) {
        if !self.render_ctx.is_null() {
            unsafe {
                (self.lib.render_context_report_swap)(self.render_ctx);
            }
        }
    }

    fn select_audio_track(&mut self, stream_index: u32) -> BackendResult<()> {
        if self.state.audio_switch_requires_renegotiation {
            return Err(BackendError::Unsupported {
                feature: "in-stream audio switch over HLS",
            });
        }
        let aid = map_direct_audio_stream_to_aid(&self.audio_stream_indices, stream_index)?;
        self.set_property_str("aid", &aid.to_string())
    }

    fn select_subtitle_track(&mut self, stream_index: Option<u32>) -> BackendResult<()> {
        match stream_index {
            Some(idx) => {
                let _ = self.set_property_flag("sub-visibility", true);
                if let Some(sid) =
                    map_embedded_subtitle_to_sid(&self.embedded_subtitle_stream_indices, idx)
                {
                    self.set_property_str("sid", &sid.to_string())
                } else if let Some((_, url)) = self
                    .external_subtitle_urls
                    .iter()
                    .find(|(ext_idx, _)| *ext_idx == idx)
                    .cloned()
                {
                    if self.state.has_active_media {
                        self.run_command(&["sub-add", &url, "select"])
                    } else {
                        self.pending_external_sub_url = Some(url);
                        Ok(())
                    }
                } else if self.embedded_subtitle_stream_indices.is_empty()
                    && self.external_subtitle_urls.is_empty()
                {
                    self.set_property_str("sid", &idx.max(1).to_string())
                } else {
                    Err(BackendError::InvalidParameter {
                        detail: format!("unknown subtitle stream {idx}"),
                    })
                }
            }
            None => self.set_property_str("sid", "no"),
        }
    }

    fn set_playback_rate(&mut self, rate: f32) -> BackendResult<()> {
        if !rate.is_finite() || rate <= 0.0 {
            return Err(BackendError::InvalidParameter {
                detail: format!("invalid playback rate {rate}"),
            });
        }
        self.set_property_f64("speed", f64::from(rate.clamp(0.25, 4.0)))
    }
}

impl Drop for DesktopMpvBackend {
    fn drop(&mut self) {
        self.detach_opengl_context();
        if !self.mpv.is_null() {
            unsafe {
                (self.lib.terminate_destroy)(self.mpv);
            }
            self.mpv = ptr::null_mut();
        }
    }
}

#[derive(Debug)]
pub enum DesktopVideoPlayer {
    Mpv(DesktopMpvBackend),
    Unavailable {
        error: BackendError,
        fallback: NullVideoPlayerBackend,
        pending_events: VecDeque<PlayerEvent>,
    },
}

impl DesktopVideoPlayer {
    pub fn open_sdl_graceful() -> Self {
        Self::from_init_result(DesktopMpvBackend::new_sdl())
    }

    pub fn open_graceful<F>(get_proc_address: F) -> Self
    where
        F: FnMut(&str) -> *const c_void + 'static,
    {
        Self::from_init_result(DesktopMpvBackend::new(get_proc_address))
    }

    fn from_init_result(res: BackendResult<DesktopMpvBackend>) -> Self {
        match res {
            Ok(mpv) => Self::Mpv(mpv),
            Err(error) => {
                let mut pending_events = VecDeque::new();
                pending_events.push_back(PlayerEvent::Error {
                    message: error.to_string(),
                });
                Self::Unavailable {
                    error,
                    fallback: NullVideoPlayerBackend::new(RenderMode::OpenGlFramebuffer),
                    pending_events,
                }
            }
        }
    }

    pub fn unavailable_error(&self) -> Option<&BackendError> {
        match self {
            Self::Mpv(_) => None,
            Self::Unavailable { error, .. } => Some(error),
        }
    }

    pub const fn is_mpv_ready(&self) -> bool {
        matches!(self, Self::Mpv(_))
    }

    pub fn detach_opengl_context(&mut self) {
        if let Self::Mpv(mpv) = self {
            mpv.detach_opengl_context();
        }
    }

    pub fn report_gl_swap(&mut self) {
        if let Self::Mpv(mpv) = self {
            mpv.report_gl_swap();
        }
    }
}

impl VideoPlayerBackend for DesktopVideoPlayer {
    fn render_mode(&self) -> RenderMode {
        RenderMode::OpenGlFramebuffer
    }

    fn load(&mut self, plan: &PlaybackPlan) -> BackendResult<()> {
        match self {
            Self::Mpv(mpv) => mpv.load(plan),
            Self::Unavailable {
                error,
                pending_events,
                ..
            } => {
                pending_events.clear();
                pending_events.push_back(PlayerEvent::Error {
                    message: error.to_string(),
                });
                Err(error.clone())
            }
        }
    }

    fn play(&mut self) -> BackendResult<()> {
        match self {
            Self::Mpv(mpv) => mpv.play(),
            Self::Unavailable { error, .. } => Err(error.clone()),
        }
    }

    fn pause(&mut self) -> BackendResult<()> {
        match self {
            Self::Mpv(mpv) => mpv.pause(),
            Self::Unavailable { fallback, .. } => fallback.pause(),
        }
    }

    fn seek_ms(&mut self, position_ms: u64) -> BackendResult<()> {
        match self {
            Self::Mpv(mpv) => mpv.seek_ms(position_ms),
            Self::Unavailable { error, .. } => Err(error.clone()),
        }
    }

    fn position_ms(&self) -> u64 {
        match self {
            Self::Mpv(mpv) => mpv.position_ms(),
            Self::Unavailable { fallback, .. } => fallback.position_ms(),
        }
    }

    fn duration_ms(&self) -> Option<u64> {
        match self {
            Self::Mpv(mpv) => mpv.duration_ms(),
            Self::Unavailable { fallback, .. } => fallback.duration_ms(),
        }
    }

    fn is_paused(&self) -> bool {
        match self {
            Self::Mpv(mpv) => mpv.is_paused(),
            Self::Unavailable { fallback, .. } => fallback.is_paused(),
        }
    }

    fn set_volume(&mut self, volume_percent: u8) -> BackendResult<()> {
        match self {
            Self::Mpv(mpv) => mpv.set_volume(volume_percent),
            Self::Unavailable { fallback, .. } => fallback.set_volume(volume_percent),
        }
    }

    fn set_muted(&mut self, muted: bool) -> BackendResult<()> {
        match self {
            Self::Mpv(mpv) => mpv.set_muted(muted),
            Self::Unavailable { fallback, .. } => fallback.set_muted(muted),
        }
    }

    fn is_muted(&self) -> bool {
        match self {
            Self::Mpv(mpv) => mpv.is_muted(),
            Self::Unavailable { fallback, .. } => fallback.is_muted(),
        }
    }

    fn is_seekable(&self) -> bool {
        match self {
            Self::Mpv(mpv) => mpv.is_seekable(),
            Self::Unavailable { fallback, .. } => fallback.is_seekable(),
        }
    }

    fn stop(&mut self) -> BackendResult<()> {
        match self {
            Self::Mpv(mpv) => mpv.stop(),
            Self::Unavailable {
                fallback,
                pending_events,
                ..
            } => {
                pending_events.clear();
                fallback.stop()
            }
        }
    }

    fn poll_event(&mut self) -> Option<PlayerEvent> {
        match self {
            Self::Mpv(mpv) => mpv.poll_event(),
            Self::Unavailable {
                fallback,
                pending_events,
                ..
            } => pending_events.pop_front().or_else(|| fallback.poll_event()),
        }
    }

    fn render_gl_frame(&mut self, target: GlFboTarget) -> BackendResult<bool> {
        match self {
            Self::Mpv(mpv) => mpv.render_gl_frame(target),
            Self::Unavailable { .. } => Ok(false),
        }
    }

    fn report_gl_swap(&mut self) {
        if let Self::Mpv(mpv) = self {
            mpv.report_gl_swap();
        }
    }

    fn select_audio_track(&mut self, stream_index: u32) -> BackendResult<()> {
        match self {
            Self::Mpv(mpv) => mpv.select_audio_track(stream_index),
            Self::Unavailable { error, .. } => Err(error.clone()),
        }
    }

    fn select_subtitle_track(&mut self, stream_index: Option<u32>) -> BackendResult<()> {
        match self {
            Self::Mpv(mpv) => mpv.select_subtitle_track(stream_index),
            Self::Unavailable { error, .. } => Err(error.clone()),
        }
    }

    fn set_playback_rate(&mut self, rate: f32) -> BackendResult<()> {
        match self {
            Self::Mpv(mpv) => mpv.set_playback_rate(rate),
            Self::Unavailable { error, .. } => Err(error.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::c_void;
    use std::path::Path;
    use std::ptr;

    use beroe_backend::{BackendError, RenderMode, VideoPlayerBackend};
    use beroe_models::{MediaStream, MediaStreamType, PlayMethod, PlaybackPlan};

    use super::{
        collect_embedded_subtitle_indices, map_direct_audio_stream_to_aid,
        map_embedded_subtitle_to_sid, resolve_plan_mpv_aid, trampoline_get_proc_address,
        DesktopMpvBackend, DesktopVideoPlayer, GlProcAddressResolver, MpvSessionState,
    };
    use crate::mpv_ffi::{
        MPV_END_FILE_REASON_EOF, MPV_END_FILE_REASON_ERROR, MPV_END_FILE_REASON_REDIRECT,
        MPV_END_FILE_REASON_STOP,
    };

    #[test]
    fn candidate_list_covers_linux_windows_and_macos_sonames() {
        let names = DesktopMpvBackend::candidate_library_names();
        for expected in ["libmpv.so.2", "libmpv.so.1", "libmpv-2.dll", "libmpv.dylib"] {
            assert!(names.contains(&expected));
        }
    }

    #[test]
    fn missing_library_path_reports_library_unavailable_error() {
        let err = DesktopMpvBackend::with_library_path(
            Path::new("/nonexistent/beroe/libmpv-missing.so.99"),
            |_| ptr::null(),
        )
        .unwrap_err();

        match err {
            BackendError::LibraryUnavailable { library, reason } => {
                assert!(library.contains("libmpv-missing.so.99"));
                assert!(!reason.is_empty());
            }
            other => panic!("expected LibraryUnavailable, got {other:?}"),
        }
    }

    #[test]
    fn trampoline_catches_panics_and_filters_wgl_sentinels() {
        let mut panicking: Box<GlProcAddressResolver> =
            Box::new(Box::new(|_| panic!("resolver panic")));
        let ctx_panic = (&mut *panicking as *mut GlProcAddressResolver).cast::<c_void>();
        assert!(
            unsafe { trampoline_get_proc_address(ctx_panic, c"glGetString".as_ptr()) }.is_null()
        );

        let mut wgl_sentinel: Box<GlProcAddressResolver> =
            Box::new(Box::new(|_| 2usize as *const c_void));
        let ctx_wgl = (&mut *wgl_sentinel as *mut GlProcAddressResolver).cast::<c_void>();
        assert!(
            unsafe { trampoline_get_proc_address(ctx_wgl, c"glGenVertexArrays".as_ptr()) }
                .is_null()
        );
    }

    #[test]
    fn track_ordinal_mapping_handles_hls_aid1_and_skips_external_subtitles() {
        let stream = |index, stream_type, is_external| MediaStream {
            index,
            stream_type,
            is_external,
            ..Default::default()
        };

        let mut plan = PlaybackPlan {
            play_method: PlayMethod::DirectPlay,
            selected_audio_stream_index: Some(4),
            audio_tracks: vec![
                stream(1, MediaStreamType::Audio, false),
                stream(4, MediaStreamType::Audio, false),
            ],
            subtitle_tracks: vec![
                stream(2, MediaStreamType::Subtitle, true),
                stream(3, MediaStreamType::Subtitle, false),
            ],
            ..Default::default()
        };

        assert_eq!(resolve_plan_mpv_aid(&plan), Some(2));
        assert_eq!(map_direct_audio_stream_to_aid(&[1, 4], 1).unwrap(), 1);
        assert_eq!(map_direct_audio_stream_to_aid(&[1, 4], 4).unwrap(), 2);
        assert!(map_direct_audio_stream_to_aid(&[1, 4], 99).is_err());

        let embedded = collect_embedded_subtitle_indices(&plan);
        assert_eq!(embedded, vec![3]);
        assert_eq!(map_embedded_subtitle_to_sid(&embedded, 2), None);
        assert_eq!(map_embedded_subtitle_to_sid(&embedded, 3), Some(1));

        plan.play_method = PlayMethod::Transcode;
        assert_eq!(resolve_plan_mpv_aid(&plan), Some(1));
    }

    #[test]
    fn replacement_load_survives_async_stop_and_redirect_events() {
        let mut state = MpvSessionState::default();
        let plan1 = PlaybackPlan {
            stream_url: "https://media.example.com/1.mkv".to_string(),
            start_position_ms: 5_000,
            ..Default::default()
        };
        state.begin_load(&plan1);
        assert!(state.has_active_media && !state.paused);
        state.on_start_file();
        assert!(state.on_file_loaded());

        let plan2 = PlaybackPlan {
            stream_url: "https://media.example.com/2.mkv".to_string(),
            start_position_ms: 0,
            ..Default::default()
        };
        state.begin_load(&plan2);
        assert!(state.ignores_stale_pre_start_events());
        assert!(!state.on_end_file(MPV_END_FILE_REASON_STOP));
        assert!(state.has_active_media && !state.paused);

        state.on_start_file();
        assert!(!state.ignores_stale_pre_start_events());
        assert!(!state.on_end_file(MPV_END_FILE_REASON_REDIRECT));
        assert!(state.has_active_media);
        state.on_start_file();
        assert!(state.on_file_loaded());
        assert!(state.has_active_media);

        assert!(state.on_end_file(MPV_END_FILE_REASON_EOF));
        assert!(!state.has_active_media && state.paused);

        state.begin_load(&plan2);
        state.on_start_file();
        assert!(state.on_end_file(MPV_END_FILE_REASON_ERROR));
        assert!(!state.has_active_media);
    }

    #[test]
    fn fallback_wrapper_surfaces_error_event_when_unavailable() {
        let mut player = DesktopVideoPlayer::Unavailable {
            error: BackendError::LibraryUnavailable {
                library: "libmpv.so.2".to_string(),
                reason: "not installed".to_string(),
            },
            fallback: Default::default(),
            pending_events: std::collections::VecDeque::new(),
        };

        assert_eq!(player.render_mode(), RenderMode::OpenGlFramebuffer);
        assert!(!player.is_mpv_ready());
        player.detach_opengl_context();

        let plan = PlaybackPlan {
            item_id: "item-1".to_string(),
            item_title: "Sample".to_string(),
            media_source_id: "src-1".to_string(),
            play_session_id: "ps-1".to_string(),
            stream_url: "https://media.example.com/Videos/item-1/stream.mkv".to_string(),
            ..Default::default()
        };
        assert!(player.load(&plan).is_err());
        assert!(player.poll_event().is_some());
        player.stop().unwrap();
        assert!(player.poll_event().is_none());
    }
}
