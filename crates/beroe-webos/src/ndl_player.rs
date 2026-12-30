use std::collections::VecDeque;
#[cfg(target_os = "linux")]
use std::sync::OnceLock;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use beroe_backend::{
    BackendError, BackendResult, GlFboTarget, PlayerEvent, RenderMode, VideoPlayerBackend,
    VideoRect,
};
use beroe_models::{MediaTransportProtocol, PlayMethod, PlaybackPlan, SubtitleDelivery};
use beroe_ui::{LOGICAL_CANVAS_HEIGHT, LOGICAL_CANVAS_WIDTH};

use crate::app_id::{resolve_webos_app_id_or, DEFAULT_WEBOS_APP_ID};

pub const NDL_MEDIA_LIBRARY_CANDIDATES: &[&str] = &[
    "libNDL_media.so.1",
    "libNDL_media.so",
    "/usr/lib/libNDL_media.so.1",
];

pub const NDL_DEFAULT_PREBUFFER_MS: u64 = 1_500;
pub const NDL_POSITION_POLL_INTERVAL: Duration = Duration::from_millis(250);

// NDL_MediaSetDisplayWindow flags: 1 = custom rect, 2 = fullscreen.
pub const NDL_DISPLAY_FLAG_CUSTOM_RECT: i32 = 1;
pub const NDL_DISPLAY_FLAG_FULLSCREEN: i32 = 2;

#[cfg(any(target_os = "linux", test))]
const INITIAL_SEEK_TOLERANCE_MS: u64 = 2_500;

pub fn build_ndl_load_option_json(
    plan: &PlaybackPlan,
    app_id: &str,
    exported_window_id: Option<&str>,
) -> String {
    let transport_type = match plan.transport {
        MediaTransportProtocol::Fmp4Hls => "HLS",
        MediaTransportProtocol::HttpProgressive => {
            let path = plan
                .stream_url
                .split('?')
                .next()
                .unwrap_or(&plan.stream_url);
            if path.ends_with(".m3u8") || plan.stream_url.contains(".m3u8") {
                "HLS"
            } else {
                plan.transport.webos_transport_type()
            }
        }
    };

    let mut option = serde_json::Map::new();
    option.insert(
        "appId".to_string(),
        serde_json::Value::String(if app_id.trim().is_empty() {
            DEFAULT_WEBOS_APP_ID.to_string()
        } else {
            app_id.trim().to_string()
        }),
    );

    if let Some(win_id) = exported_window_id.map(str::trim).filter(|s| !s.is_empty()) {
        option.insert(
            "windowId".to_string(),
            serde_json::Value::String(win_id.to_string()),
        );
    }

    option.insert(
        "mediaTransportType".to_string(),
        serde_json::Value::String(transport_type.to_string()),
    );

    let mut transmission = serde_json::Map::new();
    if !plan.http_headers.is_empty() {
        let mut headers = serde_json::Map::new();
        for (k, v) in &plan.http_headers {
            headers.insert(k.clone(), serde_json::Value::String(v.clone()));
        }
        transmission.insert("httpHeader".to_string(), serde_json::Value::Object(headers));
    }
    if plan.start_position_ms > 0 {
        transmission.insert(
            "playTime".to_string(),
            serde_json::json!({ "start": plan.start_position_ms }),
        );
    }
    if !transmission.is_empty() {
        option.insert(
            "transmission".to_string(),
            serde_json::Value::Object(transmission),
        );
    }

    option.insert(
        "bufferControl".to_string(),
        serde_json::json!({
            "preBufferByteTime": NDL_DEFAULT_PREBUFFER_MS,
            "maxBufferBytes": plan.recommended_tv_buffer_bytes(),
        }),
    );

    option.insert(
        "adaptiveStreaming".to_string(),
        serde_json::json!({
            "maxWidth": 3840,
            "maxHeight": 2160,
            "bps": {
                "max": plan.max_bitrate_bps,
            }
        }),
    );

    serde_json::json!({
        "mediaTransportType": transport_type,
        "option": serde_json::Value::Object(option),
    })
    .to_string()
}

#[cfg(any(target_os = "linux", test))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct DeferredNdlCommands {
    pub play_state: Option<bool>,
    pub deferred_seek_ms: Option<u64>,
    pub playback_rate: Option<f32>,
    pub subtitle_track_ordinal: Option<Option<u32>>,
    pub audio_track_ordinal: Option<u32>,
    pub fallback_seek_ms: Option<u64>,
}

#[derive(Debug, Default)]
pub(crate) struct NdlCallbackState {
    pub position_ms: u64,
    pub duration_ms: Option<u64>,
    pub paused: bool,
    pub loaded: bool,
    pub playing_seen: bool,
    pub source_info_seen: bool,
    pub observed_clock_ms: Option<u64>,
    pub buffering: bool,
    pub seek_in_flight: bool,
    pub pending_play_state: Option<bool>,
    pub deferred_seek_ms: Option<u64>,
    pub pending_playback_rate: Option<f32>,
    pub pending_seek_target_ms: Option<u64>,
    pub pending_initial_seek_ms: Option<u64>,
    pub pending_audio_track_ordinal: Option<u32>,
    pub pending_subtitle_track_ordinal: Option<Option<u32>>,
    pub audio_retried_after_source_info: bool,
    pub subtitle_retried_after_source_info: bool,
    pub direct_play_active: bool,
    pub events: VecDeque<PlayerEvent>,
}

impl NdlCallbackState {
    fn reset_for_new_load(&mut self, plan: &PlaybackPlan) {
        self.position_ms = plan.start_position_ms;
        self.duration_ms = plan.duration_ms;
        self.paused = false;
        self.loaded = false;
        self.playing_seen = false;
        self.source_info_seen = false;
        self.observed_clock_ms = None;
        self.buffering = false;
        self.seek_in_flight = false;
        self.pending_play_state = Some(true);
        self.deferred_seek_ms = None;
        self.pending_playback_rate = None;
        self.pending_seek_target_ms = None;
        self.pending_initial_seek_ms =
            (plan.start_position_ms > 0).then_some(plan.start_position_ms);
        self.pending_audio_track_ordinal = if plan.play_method == PlayMethod::DirectPlay {
            plan.selected_audio_stream_index
                .and_then(|idx| plan.player_audio_track_ordinal(idx))
                .and_then(|ord| u32::try_from(ord).ok())
        } else {
            None
        };
        self.pending_subtitle_track_ordinal = match &plan.subtitle_delivery {
            SubtitleDelivery::Embedded { stream_index, .. } => plan
                .embedded_subtitle_track_ordinal(*stream_index)
                .and_then(|ord| u32::try_from(ord).ok())
                .map(Some)
                .or(Some(None)),
            _ => Some(None),
        };
        self.audio_retried_after_source_info = false;
        self.subtitle_retried_after_source_info = false;
        self.direct_play_active = plan.play_method == PlayMethod::DirectPlay;
        self.events.clear();
    }

    fn reset_unloaded(&mut self) {
        *self = Self {
            paused: true,
            ..Self::default()
        };
    }

    #[cfg(any(target_os = "linux", test))]
    pub(crate) const fn is_ready_for_commands(&self) -> bool {
        self.loaded || self.playing_seen
    }

    #[cfg(any(target_os = "linux", test))]
    pub(crate) fn take_ready_commands(
        &mut self,
        used_load_with_option: bool,
        hw_position_ms: Option<u64>,
    ) -> DeferredNdlCommands {
        if !self.is_ready_for_commands() {
            return DeferredNdlCommands::default();
        }

        let play_state = self.pending_play_state.take();
        let deferred_seek_ms = self.deferred_seek_ms.take();
        let playback_rate = self.pending_playback_rate.take();
        let subtitle_track_ordinal = self.pending_subtitle_track_ordinal.take();
        let audio_track_ordinal = self.pending_audio_track_ordinal.take();

        let mut fallback_seek_ms = None;
        if let Some(target) = self.pending_initial_seek_ms {
            if !used_load_with_option {
                self.pending_initial_seek_ms = None;
                fallback_seek_ms = Some(target);
            } else if let Some(obs) = self
                .observed_clock_ms
                .or_else(|| hw_position_ms.filter(|_| self.playing_seen))
            {
                self.pending_initial_seek_ms = None;
                if obs.saturating_add(INITIAL_SEEK_TOLERANCE_MS) < target {
                    fallback_seek_ms = Some(target);
                }
            }
        }

        DeferredNdlCommands {
            play_state,
            deferred_seek_ms,
            playback_rate,
            subtitle_track_ordinal,
            audio_track_ordinal,
            fallback_seek_ms,
        }
    }
}

fn resolve_audio_switch_ordinal(
    plan: Option<&PlaybackPlan>,
    stream_index: u32,
) -> BackendResult<u32> {
    let Some(plan) = plan else {
        return Ok(stream_index);
    };
    if plan.requires_renegotiation_for_audio_switch() {
        return Err(BackendError::Unsupported {
            feature: "audio switch on hls requires renegotiation",
        });
    }
    if plan.audio_tracks.is_empty() {
        return Ok(stream_index);
    }
    let Some(ord) = plan.player_audio_track_ordinal(stream_index) else {
        return Err(BackendError::InvalidParameter {
            detail: format!("audio stream index {stream_index} not found"),
        });
    };
    u32::try_from(ord).map_err(|_| BackendError::InvalidParameter {
        detail: format!("audio track ordinal {ord} exceeds u32"),
    })
}

fn resolve_subtitle_switch_ordinal(
    plan: Option<&PlaybackPlan>,
    stream_index: Option<u32>,
) -> BackendResult<Option<u32>> {
    let Some(idx) = stream_index else {
        return Ok(None);
    };
    let Some(plan) = plan else {
        return Ok(Some(idx));
    };
    if plan.subtitle_tracks.is_empty() {
        return Ok(Some(idx));
    }
    let Some(ord) = plan.embedded_subtitle_track_ordinal(idx) else {
        return Err(BackendError::Unsupported {
            feature: "non-embedded subtitle requires client render or server burn-in",
        });
    };
    u32::try_from(ord)
        .map(Some)
        .map_err(|_| BackendError::InvalidParameter {
            detail: format!("subtitle track ordinal {ord} exceeds u32"),
        })
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn apply_ndl_event_json(raw_json: &str, state: &mut NdlCallbackState) {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw_json) else {
        return;
    };
    let Some(obj) = val.as_object() else {
        return;
    };

    if let Some(src_info) = obj.get("sourceInfo") {
        state.source_info_seen = true;
        if let Some(dur) = extract_duration_ms(src_info) {
            state.duration_ms = Some(dur);
        }
    }

    if obj.contains_key("unloadCompleted") {
        state.loaded = false;
        state.playing_seen = false;
        state.source_info_seen = false;
        state.buffering = false;
    }

    if (obj.contains_key("loadCompleted") || obj.contains_key("preloadCompleted")) && !state.loaded
    {
        state.loaded = true;
        state.events.push_back(PlayerEvent::Loaded {
            duration_ms: state.duration_ms,
        });
    }

    if obj.contains_key("playing")
        || obj
            .get("state")
            .and_then(|v| v.as_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("PLAYING"))
    {
        state.playing_seen = true;
        state.paused = false;
        state.pending_play_state = None;
        state.events.push_back(PlayerEvent::Playing);
    }

    if obj.contains_key("paused")
        || obj
            .get("state")
            .and_then(|v| v.as_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("PAUSED"))
    {
        state.paused = true;
        state.events.push_back(PlayerEvent::Paused);
    }

    if obj.contains_key("bufferingStart") {
        state.buffering = true;
        state.events.push_back(PlayerEvent::BufferingStarted);
    }
    if let Some(pct) = obj
        .get("bufferRange")
        .or_else(|| obj.get("bufferingProgress"))
        .and_then(|v| {
            v.as_u64().or_else(|| {
                v.get("percentage")
                    .or_else(|| v.get("percent"))
                    .and_then(|p| p.as_u64())
            })
        })
    {
        state.events.push_back(PlayerEvent::BufferingProgress {
            percent: pct.min(100) as u8,
        });
    }
    if obj.contains_key("bufferingEnd") {
        state.buffering = false;
        state.events.push_back(PlayerEvent::BufferingEnded);
    }

    if let Some(ct_val) = obj.get("currentTime") {
        let pos_opt = ct_val
            .as_i64()
            .or_else(|| ct_val.get("currentTime").and_then(|inner| inner.as_i64()));
        if let Some(pos) = pos_opt.filter(|&p| p >= 0) {
            let pos_u64 = pos as u64;
            state.observed_clock_ms = Some(pos_u64);
            if let Some(target) = state.pending_initial_seek_ms {
                if pos_u64.saturating_add(INITIAL_SEEK_TOLERANCE_MS) >= target {
                    state.pending_initial_seek_ms = None;
                }
            }
            if !state.seek_in_flight && state.pending_initial_seek_ms.is_none() {
                state.position_ms = pos_u64;
                push_coalesced_position(&mut state.events, pos_u64);
            }
        }
    }

    if obj.contains_key("seekDone") {
        state.seek_in_flight = false;
        state.pending_initial_seek_ms = None;
        if let Some(target) = state.pending_seek_target_ms.take() {
            state.position_ms = target;
        }
        state.events.push_back(PlayerEvent::SeekCompleted {
            position_ms: state.position_ms,
        });
    }

    if obj.contains_key("endOfStream") {
        state.paused = true;
        state.events.push_back(PlayerEvent::EndOfStream);
    }

    if let Some(err_val) = obj.get("error") {
        let code = err_val
            .get("errorCode")
            .and_then(|v| v.as_i64())
            .or_else(|| obj.get("errorCode").and_then(|v| v.as_i64()));
        let text = err_val
            .get("errorText")
            .and_then(|v| v.as_str())
            .or_else(|| err_val.as_str())
            .or_else(|| obj.get("errorText").and_then(|v| v.as_str()))
            .unwrap_or("smp pipeline error");

        let message = match code {
            Some(c) => format!("SMP error {c}: {text}"),
            None => text.to_string(),
        };

        if is_recoverable_decode_error(code, text, state.direct_play_active) {
            state.events.push_back(PlayerEvent::DecodeError {
                message,
                recoverable: true,
            });
        } else {
            state.events.push_back(PlayerEvent::Error { message });
        }
    }
}

#[cfg(any(target_os = "linux", test))]
fn extract_duration_ms(src_info: &serde_json::Value) -> Option<u64> {
    if let Some(d) = src_info.get("duration").and_then(|v| v.as_i64()) {
        if d > 0 {
            return Some(d as u64);
        }
    }
    if let Some(progs) = src_info.get("programInfo").and_then(|v| v.as_array()) {
        for prog in progs {
            if let Some(d) = prog.get("duration").and_then(|v| v.as_i64()) {
                if d > 0 {
                    return Some(d as u64);
                }
            }
        }
    }
    None
}

#[cfg(any(target_os = "linux", test))]
fn is_recoverable_decode_error(code: Option<i64>, text: &str, direct_play_active: bool) -> bool {
    let lower = text.to_ascii_lowercase();
    let decode_keyword = [
        "codec",
        "decode",
        "unsupported",
        "not supported",
        "vdec",
        "adec",
        "av1",
        "av01",
        "resource",
        "demux",
    ]
    .iter()
    .any(|kw| lower.contains(kw));

    // SMP codec/decoder error codes: 5, 6, 200..399, 1000+.
    let codec_code =
        matches!(code, Some(c) if (200..400).contains(&c) || c == 5 || c == 6 || c >= 1000);
    decode_keyword || (direct_play_active && codec_code)
}

#[cfg(any(target_os = "linux", test))]
fn push_coalesced_position(queue: &mut VecDeque<PlayerEvent>, position_ms: u64) {
    if let Some(PlayerEvent::PositionUpdated {
        position_ms: last_pos,
    }) = queue.back_mut()
    {
        *last_pos = position_ms;
    } else {
        queue.push_back(PlayerEvent::PositionUpdated { position_ms });
    }
}

#[cfg(target_os = "linux")]
fn global_callback_slot() -> &'static Mutex<Option<Arc<Mutex<NdlCallbackState>>>> {
    static SLOT: OnceLock<Mutex<Option<Arc<Mutex<NdlCallbackState>>>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

#[cfg(target_os = "linux")]
mod imp {
    use std::ffi::{c_void, CStr, CString};
    use std::os::raw::{c_char, c_int};
    use std::ptr;
    use std::sync::{Arc, Mutex};

    use beroe_backend::{BackendError, BackendResult, VideoRect};
    use libloading::Library;

    use super::{apply_ndl_event_json, global_callback_slot, NdlCallbackState};

    type NdlEventCallbackFn = unsafe extern "C" fn(*const c_char);
    type NdlMediaInitFn = unsafe extern "C" fn(*mut c_void) -> c_int;
    type NdlMediaQuitFn = unsafe extern "C" fn(*mut c_void) -> c_int;
    type NdlMediaSubscribeEventsFn = unsafe extern "C" fn(NdlEventCallbackFn) -> c_int;
    type NdlMediaLoadWithOptionFn = unsafe extern "C" fn(*const c_char, *const c_char) -> c_int;
    type NdlMediaLoadFn = unsafe extern "C" fn(*const c_char) -> c_int;
    type NdlMediaPlayFn = unsafe extern "C" fn() -> c_int;
    type NdlMediaPauseFn = unsafe extern "C" fn() -> c_int;
    type NdlMediaSeekFn = unsafe extern "C" fn(i64) -> c_int;
    type NdlMediaGetCurrentPositionFn = unsafe extern "C" fn() -> i64;
    type NdlMediaUnloadFn = unsafe extern "C" fn() -> c_int;
    type NdlMediaSelectTrackFn = unsafe extern "C" fn(*const c_char, c_int) -> c_int;
    type NdlMediaSelectAudioTrackFn = unsafe extern "C" fn(c_int) -> c_int;
    type NdlMediaSetPlaybackRateFn = unsafe extern "C" fn(f64) -> c_int;
    type NdlMediaSetDisplayWindowFn =
        unsafe extern "C" fn(c_int, c_int, c_int, c_int, c_int) -> c_int;
    type NdlMediaSetSubtitleEnableFn = unsafe extern "C" fn(c_int) -> c_int;
    type NdlMediaGetErrorFn = unsafe extern "C" fn() -> *const c_char;

    unsafe extern "C" fn ndl_event_trampoline(msg_ptr: *const c_char) {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if msg_ptr.is_null() {
                return;
            }
            let raw = unsafe { CStr::from_ptr(msg_ptr) }.to_string_lossy();
            let state_arc = global_callback_slot()
                .lock()
                .ok()
                .and_then(|slot| slot.as_ref().cloned());
            if let Some(arc) = state_arc {
                if let Ok(mut guard) = arc.lock() {
                    apply_ndl_event_json(&raw, &mut guard);
                }
            }
        }));
    }

    pub struct NativeNdlLibrary {
        _lib: Library,
        pub ndl_quit: Option<NdlMediaQuitFn>,
        pub ndl_load_with_option: Option<NdlMediaLoadWithOptionFn>,
        pub ndl_load: NdlMediaLoadFn,
        pub ndl_play: NdlMediaPlayFn,
        pub ndl_pause: NdlMediaPauseFn,
        pub ndl_seek: NdlMediaSeekFn,
        pub ndl_get_current_position: Option<NdlMediaGetCurrentPositionFn>,
        pub ndl_unload: NdlMediaUnloadFn,
        pub ndl_select_track: Option<NdlMediaSelectTrackFn>,
        pub ndl_select_audio_track: Option<NdlMediaSelectAudioTrackFn>,
        pub ndl_set_playback_rate: Option<NdlMediaSetPlaybackRateFn>,
        pub ndl_set_display_window: Option<NdlMediaSetDisplayWindowFn>,
        pub ndl_set_subtitle_enable: Option<NdlMediaSetSubtitleEnableFn>,
        pub ndl_get_error: Option<NdlMediaGetErrorFn>,
        initialized: bool,
    }

    impl NativeNdlLibrary {
        pub fn load_from_candidates(
            candidates: &[&str],
            callback_state: Arc<Mutex<NdlCallbackState>>,
        ) -> BackendResult<Self> {
            let mut last_err = String::new();
            let mut loaded_lib = None;
            for path in candidates {
                match unsafe { Library::new(path) } {
                    Ok(lib) => {
                        loaded_lib = Some(lib);
                        break;
                    }
                    Err(e) => last_err = e.to_string(),
                }
            }

            let lib = loaded_lib.ok_or_else(|| BackendError::LibraryUnavailable {
                library: "libNDL_media.so.1".to_string(),
                reason: last_err,
            })?;

            unsafe {
                let ndl_init = *lib
                    .get::<NdlMediaInitFn>(b"NDL_MediaInit\0")
                    .map_err(|e| sym_err("NDL_MediaInit", e))?;
                let ndl_quit = lib
                    .get::<NdlMediaQuitFn>(b"NDL_MediaQuit\0")
                    .ok()
                    .map(|s| *s);
                let ndl_subscribe_events = lib
                    .get::<NdlMediaSubscribeEventsFn>(b"NDL_MediaSubscribeEvents\0")
                    .ok()
                    .map(|s| *s);
                let ndl_load_with_option = lib
                    .get::<NdlMediaLoadWithOptionFn>(b"NDL_MediaLoadWithOption\0")
                    .ok()
                    .map(|s| *s);
                let ndl_load = *lib
                    .get::<NdlMediaLoadFn>(b"NDL_MediaLoad\0")
                    .map_err(|e| sym_err("NDL_MediaLoad", e))?;
                let ndl_play = *lib
                    .get::<NdlMediaPlayFn>(b"NDL_MediaPlay\0")
                    .map_err(|e| sym_err("NDL_MediaPlay", e))?;
                let ndl_pause = *lib
                    .get::<NdlMediaPauseFn>(b"NDL_MediaPause\0")
                    .map_err(|e| sym_err("NDL_MediaPause", e))?;

                // webOS 7 exports NDL_MediaSeekTo(long long); accept NDL_MediaSeek as mock alias.
                let ndl_seek = match lib.get::<NdlMediaSeekFn>(b"NDL_MediaSeekTo\0") {
                    Ok(sym) => *sym,
                    Err(_) => *lib
                        .get::<NdlMediaSeekFn>(b"NDL_MediaSeek\0")
                        .map_err(|e| sym_err("NDL_MediaSeekTo", e))?,
                };

                let ndl_get_current_position = lib
                    .get::<NdlMediaGetCurrentPositionFn>(b"NDL_MediaGetCurrentPosition\0")
                    .ok()
                    .map(|s| *s);
                let ndl_unload = *lib
                    .get::<NdlMediaUnloadFn>(b"NDL_MediaUnload\0")
                    .map_err(|e| sym_err("NDL_MediaUnload", e))?;

                let ndl_select_track = lib
                    .get::<NdlMediaSelectTrackFn>(b"NDL_MediaSelectTrack\0")
                    .ok()
                    .map(|s| *s);
                let ndl_select_audio_track = lib
                    .get::<NdlMediaSelectAudioTrackFn>(b"NDL_MediaSelectAudioTrack\0")
                    .ok()
                    .map(|s| *s);

                let ndl_set_playback_rate = lib
                    .get::<NdlMediaSetPlaybackRateFn>(b"NDL_MediaSetPlaybackRate\0")
                    .ok()
                    .map(|s| *s);
                let ndl_set_display_window = lib
                    .get::<NdlMediaSetDisplayWindowFn>(b"NDL_MediaSetDisplayWindow\0")
                    .ok()
                    .map(|s| *s);
                let ndl_set_subtitle_enable = lib
                    .get::<NdlMediaSetSubtitleEnableFn>(b"NDL_MediaSetSubtitleEnable\0")
                    .ok()
                    .map(|s| *s);
                let ndl_get_error = lib
                    .get::<NdlMediaGetErrorFn>(b"NDL_MediaGetError\0")
                    .ok()
                    .map(|s| *s);

                // NDL_IMPL_MediaInit requires reserved == NULL, reads APPID, and attaches to
                // SDL_GL_GetCurrentWindow(). Set global_callback_slot only after init succeeds.
                let init_rc = ndl_init(ptr::null_mut());
                if init_rc != 0 {
                    return Err(BackendError::NativeCallFailed {
                        operation: "NDL_MediaInit",
                        code: Some(init_rc),
                        message: read_ndl_error(ndl_get_error, "NDL_MediaInit failed"),
                    });
                }

                if let Ok(mut slot) = global_callback_slot().lock() {
                    *slot = Some(callback_state);
                }

                if let Some(sub_fn) = ndl_subscribe_events {
                    let _ = sub_fn(ndl_event_trampoline);
                }

                Ok(Self {
                    _lib: lib,
                    ndl_quit,
                    ndl_load_with_option,
                    ndl_load,
                    ndl_play,
                    ndl_pause,
                    ndl_seek,
                    ndl_get_current_position,
                    ndl_unload,
                    ndl_select_track,
                    ndl_select_audio_track,
                    ndl_set_playback_rate,
                    ndl_set_display_window,
                    ndl_set_subtitle_enable,
                    ndl_get_error,
                    initialized: true,
                })
            }
        }

        pub fn load_media(&self, url: &str, option_json: &str) -> BackendResult<bool> {
            let url_c = CString::new(url).map_err(|_| BackendError::InvalidParameter {
                detail: "stream url contains nul byte".to_string(),
            })?;
            let opt_c = CString::new(option_json).map_err(|_| BackendError::InvalidParameter {
                detail: "ndl option json contains nul byte".to_string(),
            })?;

            unsafe {
                let (op, used_opt, rc) = if let Some(load_opt) = self.ndl_load_with_option {
                    (
                        "NDL_MediaLoadWithOption",
                        true,
                        load_opt(url_c.as_ptr(), opt_c.as_ptr()),
                    )
                } else {
                    ("NDL_MediaLoad", false, (self.ndl_load)(url_c.as_ptr()))
                };

                if rc != 0 {
                    return Err(BackendError::NativeCallFailed {
                        operation: op,
                        code: Some(rc),
                        message: read_ndl_error(self.ndl_get_error, "media load failed"),
                    });
                }
                Ok(used_opt)
            }
        }

        pub fn play(&self) -> BackendResult<()> {
            let rc = unsafe { (self.ndl_play)() };
            if rc != 0 {
                return Err(BackendError::NativeCallFailed {
                    operation: "NDL_MediaPlay",
                    code: Some(rc),
                    message: unsafe { read_ndl_error(self.ndl_get_error, "play failed") },
                });
            }
            Ok(())
        }

        pub fn pause(&self) -> BackendResult<()> {
            let rc = unsafe { (self.ndl_pause)() };
            if rc != 0 {
                return Err(BackendError::NativeCallFailed {
                    operation: "NDL_MediaPause",
                    code: Some(rc),
                    message: unsafe { read_ndl_error(self.ndl_get_error, "pause failed") },
                });
            }
            Ok(())
        }

        pub fn seek_ms(&self, position_ms: u64) -> BackendResult<()> {
            let clamped = position_ms.min(i64::MAX as u64) as i64;
            let rc = unsafe { (self.ndl_seek)(clamped) };
            if rc != 0 {
                return Err(BackendError::NativeCallFailed {
                    operation: "NDL_MediaSeekTo",
                    code: Some(rc),
                    message: unsafe { read_ndl_error(self.ndl_get_error, "seek failed") },
                });
            }
            Ok(())
        }

        pub fn current_position_ms(&self) -> Option<u64> {
            let get_pos = self.ndl_get_current_position?;
            let raw = unsafe { get_pos() };
            (raw >= 0).then_some(raw as u64)
        }

        pub fn unload(&self) -> BackendResult<()> {
            let rc = unsafe { (self.ndl_unload)() };
            if rc != 0 {
                return Err(BackendError::NativeCallFailed {
                    operation: "NDL_MediaUnload",
                    code: Some(rc),
                    message: unsafe { read_ndl_error(self.ndl_get_error, "unload failed") },
                });
            }
            Ok(())
        }

        pub fn select_audio_track(&self, ordinal: u32) -> BackendResult<()> {
            let idx = ordinal as c_int;
            unsafe {
                if let Some(select_track) = self.ndl_select_track {
                    let rc = select_track(c"audio".as_ptr(), idx);
                    if rc != 0 {
                        return Err(BackendError::NativeCallFailed {
                            operation: "NDL_MediaSelectTrack",
                            code: Some(rc),
                            message: read_ndl_error(
                                self.ndl_get_error,
                                "select audio track failed",
                            ),
                        });
                    }
                    return Ok(());
                }
                if let Some(select_audio) = self.ndl_select_audio_track {
                    let rc = select_audio(idx);
                    if rc != 0 {
                        return Err(BackendError::NativeCallFailed {
                            operation: "NDL_MediaSelectAudioTrack",
                            code: Some(rc),
                            message: read_ndl_error(
                                self.ndl_get_error,
                                "select audio track failed",
                            ),
                        });
                    }
                    return Ok(());
                }
            }
            Err(BackendError::Unsupported {
                feature: "NDL_MediaSelectTrack",
            })
        }

        pub fn select_subtitle_track(&self, track_ordinal: Option<u32>) -> BackendResult<()> {
            unsafe {
                match track_ordinal {
                    None => {
                        if let Some(set_enable) = self.ndl_set_subtitle_enable {
                            let _ = set_enable(0);
                        }
                        Ok(())
                    }
                    Some(idx) => {
                        let Some(select_track) = self.ndl_select_track else {
                            return Err(BackendError::Unsupported {
                                feature: "NDL_MediaSelectTrack",
                            });
                        };
                        if let Some(set_enable) = self.ndl_set_subtitle_enable {
                            let _ = set_enable(1);
                        }
                        let rc = select_track(c"text".as_ptr(), idx as c_int);
                        if rc != 0 {
                            return Err(BackendError::NativeCallFailed {
                                operation: "NDL_MediaSelectTrack",
                                code: Some(rc),
                                message: read_ndl_error(
                                    self.ndl_get_error,
                                    "select subtitle track failed",
                                ),
                            });
                        }
                        Ok(())
                    }
                }
            }
        }

        pub fn set_playback_rate(&self, rate: f32) -> BackendResult<()> {
            if !(0.1..=16.0).contains(&rate) {
                return Err(BackendError::InvalidParameter {
                    detail: format!("invalid playback rate {rate}"),
                });
            }
            let Some(set_rate) = self.ndl_set_playback_rate else {
                return Err(BackendError::Unsupported {
                    feature: "NDL_MediaSetPlaybackRate",
                });
            };
            let rc = unsafe { set_rate(rate as f64) };
            if rc != 0 {
                return Err(BackendError::NativeCallFailed {
                    operation: "NDL_MediaSetPlaybackRate",
                    code: Some(rc),
                    message: unsafe {
                        read_ndl_error(self.ndl_get_error, "set playback rate failed")
                    },
                });
            }
            Ok(())
        }

        pub fn set_display_window(&self, rect: VideoRect, flag: c_int) -> BackendResult<()> {
            let Some(set_win) = self.ndl_set_display_window else {
                return Ok(());
            };
            let rc = unsafe {
                set_win(
                    rect.x.max(0),
                    rect.y.max(0),
                    rect.width as c_int,
                    rect.height as c_int,
                    flag,
                )
            };
            if rc != 0 {
                return Err(BackendError::NativeCallFailed {
                    operation: "NDL_MediaSetDisplayWindow",
                    code: Some(rc),
                    message: unsafe {
                        read_ndl_error(self.ndl_get_error, "set display window failed")
                    },
                });
            }
            Ok(())
        }
    }

    impl Drop for NativeNdlLibrary {
        fn drop(&mut self) {
            if self.initialized {
                unsafe {
                    let _ = (self.ndl_unload)();
                    if let Some(quit_fn) = self.ndl_quit {
                        let _ = quit_fn(ptr::null_mut());
                    }
                }
                if let Ok(mut slot) = global_callback_slot().lock() {
                    *slot = None;
                }
                self.initialized = false;
            }
        }
    }

    unsafe fn read_ndl_error(
        get_err: Option<NdlMediaGetErrorFn>,
        fallback: &'static str,
    ) -> String {
        if let Some(f) = get_err {
            let ptr = unsafe { f() };
            if !ptr.is_null() {
                let text = unsafe { CStr::from_ptr(ptr) }
                    .to_string_lossy()
                    .into_owned();
                if !text.trim().is_empty() {
                    return text;
                }
            }
        }
        fallback.to_string()
    }

    fn sym_err(symbol: &str, err: libloading::Error) -> BackendError {
        BackendError::LibraryUnavailable {
            library: format!("libNDL_media.so.1:{symbol}"),
            reason: err.to_string(),
        }
    }
}

/// Drop [`WebOsNdlBackend`] before [`crate::WebOsSdlWindow`] so `NDL_MediaQuit` runs while the EGL context is valid.
pub struct WebOsNdlBackend {
    app_id: String,
    exported_window_id: Option<String>,
    surface_size: (u32, u32),
    volume_percent: u8,
    stream_loaded: bool,
    #[cfg(target_os = "linux")]
    used_load_with_option: bool,
    active_plan: Option<PlaybackPlan>,
    last_position_poll: Option<Instant>,
    callback_state: Arc<Mutex<NdlCallbackState>>,
    #[cfg(target_os = "linux")]
    native: imp::NativeNdlLibrary,
}

impl std::fmt::Debug for WebOsNdlBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebOsNdlBackend")
            .field("app_id", &self.app_id)
            .field("exported_window_id", &self.exported_window_id)
            .field("volume_percent", &self.volume_percent)
            .field("stream_loaded", &self.stream_loaded)
            .field("position_ms", &self.position_ms())
            .field("duration_ms", &self.duration_ms())
            .field("is_paused", &self.is_paused())
            .finish()
    }
}

impl WebOsNdlBackend {
    pub fn new(exported_window_id: Option<String>) -> BackendResult<Self> {
        Self::with_candidates(
            DEFAULT_WEBOS_APP_ID,
            exported_window_id,
            NDL_MEDIA_LIBRARY_CANDIDATES,
        )
    }

    pub fn with_candidates(
        preferred_app_id: &str,
        exported_window_id: Option<String>,
        candidates: &[&str],
    ) -> BackendResult<Self> {
        let app_id = resolve_webos_app_id_or(preferred_app_id);
        let callback_state = Arc::new(Mutex::new(NdlCallbackState {
            paused: true,
            ..Default::default()
        }));

        #[cfg(target_os = "linux")]
        {
            let native = imp::NativeNdlLibrary::load_from_candidates(
                candidates,
                Arc::clone(&callback_state),
            )?;
            Ok(Self {
                app_id,
                exported_window_id,
                surface_size: (LOGICAL_CANVAS_WIDTH, LOGICAL_CANVAS_HEIGHT),
                volume_percent: 100,
                stream_loaded: false,
                used_load_with_option: true,
                active_plan: None,
                last_position_poll: None,
                callback_state,
                native,
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (candidates, app_id, exported_window_id, callback_state);
            Err(BackendError::Unsupported {
                feature: "libNDL_media.so.1 requires linux",
            })
        }
    }

    pub fn app_id(&self) -> &str {
        &self.app_id
    }

    pub const fn volume_percent(&self) -> u8 {
        self.volume_percent
    }

    pub fn set_exported_window_id(&mut self, window_id: Option<String>) {
        self.exported_window_id = window_id;
    }

    pub fn set_surface_size(&mut self, width: u32, height: u32) {
        self.surface_size = (width.max(1), height.max(1));
    }

    fn scale_custom_video_rect(&self, rect: VideoRect) -> VideoRect {
        let (sw, sh) = self.surface_size;
        if sw == LOGICAL_CANVAS_WIDTH && sh == LOGICAL_CANVAS_HEIGHT {
            return rect;
        }
        let sx = f64::from(sw) / f64::from(LOGICAL_CANVAS_WIDTH);
        let sy = f64::from(sh) / f64::from(LOGICAL_CANVAS_HEIGHT);
        VideoRect {
            x: (f64::from(rect.x) * sx).round() as i32,
            y: (f64::from(rect.y) * sy).round() as i32,
            width: ((f64::from(rect.width) * sx).round().max(1.0)) as u32,
            height: ((f64::from(rect.height) * sy).round().max(1.0)) as u32,
        }
    }

    #[cfg(target_os = "linux")]
    fn flush_deferred_commands(&mut self) {
        if !self.stream_loaded {
            return;
        }

        let hw_pos = self.native.current_position_ms();
        let (cmds, source_info_seen, audio_retried, sub_retried) = {
            let Ok(mut guard) = self.callback_state.lock() else {
                return;
            };
            let src_seen = guard.source_info_seen;
            let a_retried = guard.audio_retried_after_source_info;
            let s_retried = guard.subtitle_retried_after_source_info;
            let cmds = guard.take_ready_commands(self.used_load_with_option, hw_pos);
            (cmds, src_seen, a_retried, s_retried)
        };

        match cmds.play_state {
            Some(true) => {
                let _ = self.native.play();
            }
            Some(false) => {
                let _ = self.native.pause();
            }
            None => {}
        }

        if let Some(rate) = cmds.playback_rate {
            let _ = self.native.set_playback_rate(rate);
        }

        if let Some(sub_ord) = cmds.subtitle_track_ordinal {
            if self.native.select_subtitle_track(sub_ord).is_err()
                && sub_ord.is_some()
                && (!source_info_seen || !sub_retried)
            {
                if let Ok(mut guard) = self.callback_state.lock() {
                    guard.subtitle_retried_after_source_info = source_info_seen;
                    if guard.pending_subtitle_track_ordinal.is_none() {
                        guard.pending_subtitle_track_ordinal = Some(sub_ord);
                    }
                }
            }
        }

        if let Some(audio_ord) = cmds.audio_track_ordinal {
            if self.native.select_audio_track(audio_ord).is_err()
                && (!source_info_seen || !audio_retried)
            {
                if let Ok(mut guard) = self.callback_state.lock() {
                    guard.audio_retried_after_source_info = source_info_seen;
                    if guard.pending_audio_track_ordinal.is_none() {
                        guard.pending_audio_track_ordinal = Some(audio_ord);
                    }
                }
            }
        }

        if let Some(seek_target) = cmds.deferred_seek_ms.or(cmds.fallback_seek_ms) {
            let _ = self.seek_ms(seek_target);
        }
    }

    fn maybe_poll_hardware_clock(&mut self) {
        if !self.stream_loaded {
            return;
        }
        let now = Instant::now();
        let due = self
            .last_position_poll
            .is_none_or(|prev| now.duration_since(prev) >= NDL_POSITION_POLL_INTERVAL);
        if !due {
            return;
        }
        self.last_position_poll = Some(now);

        #[cfg(target_os = "linux")]
        if let Some(pos_ms) = self.native.current_position_ms() {
            if let Ok(mut guard) = self.callback_state.lock() {
                if !guard.seek_in_flight
                    && guard.pending_initial_seek_ms.is_none()
                    && pos_ms != guard.position_ms
                {
                    guard.position_ms = pos_ms;
                    push_coalesced_position(&mut guard.events, pos_ms);
                }
            }
        }
    }
}

impl VideoPlayerBackend for WebOsNdlBackend {
    fn render_mode(&self) -> RenderMode {
        RenderMode::HardwareOverlayPunchThrough
    }

    fn load(&mut self, plan: &PlaybackPlan) -> BackendResult<()> {
        if plan.stream_url.trim().is_empty() {
            return Err(BackendError::InvalidParameter {
                detail: "empty stream url".to_string(),
            });
        }

        if self.stream_loaded {
            #[cfg(target_os = "linux")]
            let _ = self.native.unload();
            self.stream_loaded = false;
        }

        if let Ok(mut guard) = self.callback_state.lock() {
            guard.reset_for_new_load(plan);
        }

        let option_json =
            build_ndl_load_option_json(plan, &self.app_id, self.exported_window_id.as_deref());

        #[cfg(target_os = "linux")]
        {
            self.used_load_with_option = self.native.load_media(&plan.stream_url, &option_json)?;
            let _ = self.native.set_display_window(
                VideoRect {
                    x: 0,
                    y: 0,
                    width: self.surface_size.0,
                    height: self.surface_size.1,
                },
                NDL_DISPLAY_FLAG_FULLSCREEN,
            );
            // uMediaClient::loadAsync transitions IsLoaded() only after loadCompleted arrives;
            // calling NDL_MediaPlay while IsLoading() fails with -1 on webOS 7 hardware.
            let loaded_sync = self.callback_state.lock().is_ok_and(|mut g| {
                if g.loaded {
                    g.pending_play_state = None;
                    true
                } else {
                    false
                }
            });
            if loaded_sync {
                self.native.play()?;
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = option_json;
        }

        self.active_plan = Some(plan.clone());
        self.stream_loaded = true;
        self.last_position_poll = Some(Instant::now());
        #[cfg(target_os = "linux")]
        self.flush_deferred_commands();
        Ok(())
    }

    fn play(&mut self) -> BackendResult<()> {
        if !self.stream_loaded {
            return Err(BackendError::NotInitialized {
                subsystem: "WebOsNdlBackend::stream",
            });
        }
        #[cfg(target_os = "linux")]
        {
            let ready = self.callback_state.lock().map_or(true, |mut g| {
                g.paused = false;
                if g.is_ready_for_commands() {
                    g.pending_play_state = None;
                    true
                } else {
                    g.pending_play_state = Some(true);
                    false
                }
            });
            if ready {
                self.native.play()?;
            }
        }
        #[cfg(not(target_os = "linux"))]
        if let Ok(mut guard) = self.callback_state.lock() {
            guard.paused = false;
        }
        Ok(())
    }

    fn pause(&mut self) -> BackendResult<()> {
        if !self.stream_loaded {
            return Err(BackendError::NotInitialized {
                subsystem: "WebOsNdlBackend::stream",
            });
        }
        #[cfg(target_os = "linux")]
        {
            let ready = self.callback_state.lock().map_or(true, |mut g| {
                g.paused = true;
                if g.is_ready_for_commands() {
                    g.pending_play_state = None;
                    true
                } else {
                    g.pending_play_state = Some(false);
                    false
                }
            });
            if ready {
                self.native.pause()?;
            }
        }
        #[cfg(not(target_os = "linux"))]
        if let Ok(mut guard) = self.callback_state.lock() {
            guard.paused = true;
        }
        Ok(())
    }

    fn seek_ms(&mut self, position_ms: u64) -> BackendResult<()> {
        if !self.stream_loaded {
            return Err(BackendError::NotInitialized {
                subsystem: "WebOsNdlBackend::stream",
            });
        }
        let mut ready = true;
        if let Ok(mut guard) = self.callback_state.lock() {
            guard.seek_in_flight = true;
            guard.pending_initial_seek_ms = None;
            guard.pending_seek_target_ms = Some(position_ms);
            guard.position_ms = position_ms;
            #[cfg(target_os = "linux")]
            if !guard.is_ready_for_commands() {
                guard.deferred_seek_ms = Some(position_ms);
                ready = false;
            }
        }
        #[cfg(target_os = "linux")]
        if ready {
            if let Err(err) = self.native.seek_ms(position_ms) {
                if let Ok(mut guard) = self.callback_state.lock() {
                    guard.seek_in_flight = false;
                    guard.pending_seek_target_ms = None;
                }
                return Err(err);
            }
        }
        #[cfg(not(target_os = "linux"))]
        let _ = ready;
        Ok(())
    }

    fn position_ms(&self) -> u64 {
        #[cfg(target_os = "linux")]
        {
            let hold_initial_or_seek = self
                .callback_state
                .lock()
                .is_ok_and(|g| g.seek_in_flight || g.pending_initial_seek_ms.is_some());
            if self.stream_loaded && !hold_initial_or_seek {
                if let Some(hw_pos) = self.native.current_position_ms() {
                    if let Ok(mut guard) = self.callback_state.lock() {
                        guard.position_ms = hw_pos;
                    }
                    return hw_pos;
                }
            }
        }
        self.callback_state
            .lock()
            .map(|g| g.position_ms)
            .unwrap_or(0)
    }

    fn duration_ms(&self) -> Option<u64> {
        self.callback_state.lock().ok().and_then(|g| g.duration_ms)
    }

    fn is_paused(&self) -> bool {
        self.callback_state.lock().map(|g| g.paused).unwrap_or(true)
    }

    fn is_seekable(&self) -> bool {
        self.stream_loaded
    }

    fn set_volume(&mut self, volume_percent: u8) -> BackendResult<()> {
        // Master speaker and HDMI eARC volume are controlled by webOS hardware.
        self.volume_percent = volume_percent.min(100);
        Ok(())
    }

    fn stop(&mut self) -> BackendResult<()> {
        if self.stream_loaded {
            #[cfg(target_os = "linux")]
            self.native.unload()?;
            self.stream_loaded = false;
        }
        self.active_plan = None;
        self.last_position_poll = None;
        if let Ok(mut guard) = self.callback_state.lock() {
            guard.reset_unloaded();
        }
        Ok(())
    }

    fn poll_event(&mut self) -> Option<PlayerEvent> {
        #[cfg(target_os = "linux")]
        self.flush_deferred_commands();
        self.maybe_poll_hardware_clock();
        self.callback_state
            .lock()
            .ok()
            .and_then(|mut guard| guard.events.pop_front())
    }

    fn render_gl_frame(&mut self, _target: GlFboTarget) -> BackendResult<bool> {
        Ok(false)
    }

    fn set_display_rect(&mut self, rect: VideoRect) -> BackendResult<()> {
        let is_full = rect.x == 0
            && rect.y == 0
            && ((rect.width == LOGICAL_CANVAS_WIDTH && rect.height == LOGICAL_CANVAS_HEIGHT)
                || (rect.width == self.surface_size.0 && rect.height == self.surface_size.1));
        let (target_rect, flag) = if is_full {
            (rect, NDL_DISPLAY_FLAG_FULLSCREEN)
        } else {
            (
                self.scale_custom_video_rect(rect),
                NDL_DISPLAY_FLAG_CUSTOM_RECT,
            )
        };
        #[cfg(target_os = "linux")]
        {
            self.native.set_display_window(target_rect, flag)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (target_rect, flag);
            Ok(())
        }
    }

    fn select_audio_track(&mut self, stream_index: u32) -> BackendResult<()> {
        if !self.stream_loaded {
            return Err(BackendError::NotInitialized {
                subsystem: "WebOsNdlBackend::stream",
            });
        }
        let ordinal = resolve_audio_switch_ordinal(self.active_plan.as_ref(), stream_index)?;

        #[cfg(target_os = "linux")]
        {
            let (ready, src_seen) = if let Ok(mut guard) = self.callback_state.lock() {
                let s = guard.source_info_seen;
                if guard.is_ready_for_commands() {
                    guard.pending_audio_track_ordinal = None;
                    (true, s)
                } else {
                    guard.pending_audio_track_ordinal = Some(ordinal);
                    (false, s)
                }
            } else {
                (true, true)
            };

            if ready {
                if let Err(err) = self.native.select_audio_track(ordinal) {
                    if !src_seen {
                        if let Ok(mut guard) = self.callback_state.lock() {
                            guard.pending_audio_track_ordinal = Some(ordinal);
                        }
                        return Ok(());
                    }
                    return Err(err);
                }
            }
            Ok(())
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = ordinal;
            Err(BackendError::Unsupported {
                feature: "libNDL_media.so.1 requires linux",
            })
        }
    }

    fn select_subtitle_track(&mut self, stream_index: Option<u32>) -> BackendResult<()> {
        if !self.stream_loaded {
            return Err(BackendError::NotInitialized {
                subsystem: "WebOsNdlBackend::stream",
            });
        }
        let ordinal = resolve_subtitle_switch_ordinal(self.active_plan.as_ref(), stream_index)?;

        #[cfg(target_os = "linux")]
        {
            let (ready, src_seen) = if let Ok(mut guard) = self.callback_state.lock() {
                let s = guard.source_info_seen;
                if guard.is_ready_for_commands() {
                    guard.pending_subtitle_track_ordinal = None;
                    (true, s)
                } else {
                    guard.pending_subtitle_track_ordinal = Some(ordinal);
                    (false, s)
                }
            } else {
                (true, true)
            };

            if ready {
                if let Err(err) = self.native.select_subtitle_track(ordinal) {
                    if !src_seen && ordinal.is_some() {
                        if let Ok(mut guard) = self.callback_state.lock() {
                            guard.pending_subtitle_track_ordinal = Some(ordinal);
                        }
                        return Ok(());
                    }
                    return Err(err);
                }
            }
            Ok(())
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = ordinal;
            Err(BackendError::Unsupported {
                feature: "libNDL_media.so.1 requires linux",
            })
        }
    }

    fn set_playback_rate(&mut self, rate: f32) -> BackendResult<()> {
        if !self.stream_loaded {
            return Err(BackendError::NotInitialized {
                subsystem: "WebOsNdlBackend::stream",
            });
        }
        if !(0.1..=16.0).contains(&rate) {
            return Err(BackendError::InvalidParameter {
                detail: format!("invalid playback rate {rate}"),
            });
        }
        #[cfg(target_os = "linux")]
        {
            let ready = self.callback_state.lock().map_or(true, |mut g| {
                if g.is_ready_for_commands() {
                    g.pending_playback_rate = None;
                    true
                } else {
                    g.pending_playback_rate = Some(rate);
                    false
                }
            });
            if ready {
                self.native.set_playback_rate(rate)?;
            }
            Ok(())
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(BackendError::Unsupported {
                feature: "libNDL_media.so.1 requires linux",
            })
        }
    }

    fn exported_window_id(&self) -> Option<&str> {
        self.exported_window_id.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use beroe_models::{MediaStream, MediaStreamType, DEFAULT_TV_MAX_BITRATE_BPS};

    use super::*;

    #[test]
    fn display_window_flags_match_ndl_media_impl_abi() {
        assert_eq!(NDL_DISPLAY_FLAG_CUSTOM_RECT, 1);
        assert_eq!(NDL_DISPLAY_FLAG_FULLSCREEN, 2);
        assert_eq!(NDL_MEDIA_LIBRARY_CANDIDATES[0], "libNDL_media.so.1");
    }

    #[test]
    fn builds_direct_play_uri_and_hls_ndl_option_payloads_accurately() {
        let mut headers = BTreeMap::new();
        headers.insert(
            "Authorization".to_string(),
            "MediaBrowser Token=\"tok-xyz\"".to_string(),
        );

        let dp_plan = PlaybackPlan {
            item_id: "mov-1".to_string(),
            item_title: "Sample Film".to_string(),
            media_source_id: "src-1".to_string(),
            play_session_id: "sess-1".to_string(),
            stream_url: "https://jellyfin.example.test/Videos/mov-1/stream.mkv".to_string(),
            play_method: PlayMethod::DirectPlay,
            transport: MediaTransportProtocol::HttpProgressive,
            start_position_ms: 42_000,
            max_bitrate_bps: DEFAULT_TV_MAX_BITRATE_BPS,
            http_headers: headers,
            ..Default::default()
        };

        let raw = build_ndl_load_option_json(&dp_plan, "org.beroe.app", Some("_export_win_1"));
        let parsed: serde_json::Value = serde_json::from_str(&raw).expect("valid option json");
        assert_eq!(parsed["mediaTransportType"], "URI");
        assert_eq!(parsed["option"]["appId"], "org.beroe.app");
        assert_eq!(parsed["option"]["windowId"], "_export_win_1");
        assert_eq!(parsed["option"]["mediaTransportType"], "URI");
        assert_eq!(
            parsed["option"]["bufferControl"]["maxBufferBytes"],
            33_554_432
        );
        assert_eq!(
            parsed["option"]["transmission"]["playTime"]["start"],
            42_000
        );
        assert_eq!(
            parsed["option"]["transmission"]["httpHeader"]["Authorization"],
            "MediaBrowser Token=\"tok-xyz\""
        );

        let hls_plan = PlaybackPlan {
            transport: MediaTransportProtocol::Fmp4Hls,
            play_method: PlayMethod::Transcode,
            stream_url: "https://jellyfin.example.test/Videos/mov-1/master.m3u8".to_string(),
            ..dp_plan
        };
        let hls_raw = build_ndl_load_option_json(&hls_plan, "org.beroe.app", None);
        let hls_parsed: serde_json::Value = serde_json::from_str(&hls_raw).expect("valid hls json");
        assert_eq!(hls_parsed["mediaTransportType"], "HLS");
        assert_eq!(hls_parsed["option"]["mediaTransportType"], "HLS");
        assert_eq!(
            hls_parsed["option"]["bufferControl"]["maxBufferBytes"],
            25_165_824
        );
        assert!(hls_parsed["option"].get("windowId").is_none());
    }

    #[test]
    fn defers_zero_based_audio_ordinal_and_fallback_seek_until_loaded_or_playing() {
        let jpn_audio = MediaStream {
            index: 1,
            stream_type: MediaStreamType::Audio,
            ..Default::default()
        };
        let eng_audio = MediaStream {
            index: 3,
            stream_type: MediaStreamType::Audio,
            ..Default::default()
        };

        let mut plan = PlaybackPlan {
            item_id: "ep-1".to_string(),
            play_method: PlayMethod::DirectPlay,
            start_position_ms: 42_000,
            selected_audio_stream_index: Some(1),
            audio_tracks: vec![jpn_audio, eng_audio],
            ..Default::default()
        };

        let mut state = NdlCallbackState::default();
        state.reset_for_new_load(&plan);

        assert_eq!(
            state.take_ready_commands(true, Some(0)),
            DeferredNdlCommands::default()
        );

        apply_ndl_event_json(r#"{"loadCompleted":{}}"#, &mut state);
        let cmds_on_load = state.take_ready_commands(true, Some(0));
        assert_eq!(cmds_on_load.play_state, Some(true));
        assert_eq!(cmds_on_load.audio_track_ordinal, Some(0));
        assert_eq!(cmds_on_load.subtitle_track_ordinal, Some(None));
        assert_eq!(cmds_on_load.fallback_seek_ms, None);

        apply_ndl_event_json(r#"{"playing":{}}"#, &mut state);
        let cmds_on_play_zero = state.take_ready_commands(true, Some(0));
        assert_eq!(cmds_on_play_zero.fallback_seek_ms, Some(42_000));

        plan.selected_audio_stream_index = Some(3);
        state.reset_for_new_load(&plan);
        apply_ndl_event_json(r#"{"playing":{}}"#, &mut state);
        apply_ndl_event_json(r#"{"currentTime":42100}"#, &mut state);
        let cmds_honored = state.take_ready_commands(true, Some(42_100));
        assert_eq!(cmds_honored.audio_track_ordinal, Some(1));
        assert_eq!(cmds_honored.fallback_seek_ms, None);

        let hls_plan = PlaybackPlan {
            play_method: PlayMethod::Transcode,
            ..plan.clone()
        };
        assert!(matches!(
            resolve_audio_switch_ordinal(Some(&hls_plan), 3),
            Err(BackendError::Unsupported { .. })
        ));
        assert_eq!(resolve_audio_switch_ordinal(Some(&plan), 1), Ok(0));
        assert_eq!(resolve_audio_switch_ordinal(Some(&plan), 3), Ok(1));

        let ext_sub = MediaStream {
            index: 2,
            stream_type: MediaStreamType::Subtitle,
            is_external: true,
            ..Default::default()
        };
        let emb_sub = MediaStream {
            index: 5,
            stream_type: MediaStreamType::Subtitle,
            is_external: false,
            ..Default::default()
        };
        plan.subtitle_tracks = vec![ext_sub, emb_sub];
        assert!(matches!(
            resolve_subtitle_switch_ordinal(Some(&plan), Some(2)),
            Err(BackendError::Unsupported { .. })
        ));
        assert_eq!(
            resolve_subtitle_switch_ordinal(Some(&plan), Some(5)),
            Ok(Some(0))
        );
    }

    #[test]
    fn ndl_event_parser_tracks_duration_position_seek_and_recoverable_av1_decode_errors() {
        let mut state = NdlCallbackState {
            direct_play_active: true,
            ..Default::default()
        };

        apply_ndl_event_json(
            r#"{"sourceInfo":{"programInfo":[{"duration":180000}]}}"#,
            &mut state,
        );
        apply_ndl_event_json(r#"{"loadCompleted":{}}"#, &mut state);
        apply_ndl_event_json(r#"{"playing":{}}"#, &mut state);
        apply_ndl_event_json(r#"{"currentTime":{"currentTime":15250}}"#, &mut state);
        apply_ndl_event_json(r#"{"currentTime":15500}"#, &mut state);

        state.seek_in_flight = true;
        state.pending_seek_target_ms = Some(60_000);
        apply_ndl_event_json(r#"{"seekDone":{}}"#, &mut state);

        apply_ndl_event_json(
            r#"{"error":{"errorCode":201,"errorText":"VDEC unsupported video/x-av1 profile"}}"#,
            &mut state,
        );
        apply_ndl_event_json(r#"{"endOfStream":{}}"#, &mut state);

        assert_eq!(
            state.events.pop_front(),
            Some(PlayerEvent::Loaded {
                duration_ms: Some(180_000)
            })
        );
        assert_eq!(state.events.pop_front(), Some(PlayerEvent::Playing));
        assert_eq!(
            state.events.pop_front(),
            Some(PlayerEvent::PositionUpdated {
                position_ms: 15_500
            })
        );
        assert_eq!(
            state.events.pop_front(),
            Some(PlayerEvent::SeekCompleted {
                position_ms: 60_000
            })
        );
        assert!(matches!(
            state.events.pop_front(),
            Some(PlayerEvent::DecodeError {
                recoverable: true,
                ..
            })
        ));
        assert_eq!(state.events.pop_front(), Some(PlayerEvent::EndOfStream));
    }
}
