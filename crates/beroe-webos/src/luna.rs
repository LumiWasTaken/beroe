use std::time::Duration;

use beroe_backend::{AudioCapabilities, AudioOutputKind};

// getARCState is in the public ACG group; getSoundOutput requires media ACG and is optional.
pub const LUNA_GET_ARC_STATE_URI: &str = "luna://com.webos.service.arccontroller/getARCState";
pub const LUNA_GET_SOUND_OUTPUT_URI: &str = "luna://com.webos.service.audio/getSoundOutput";
pub const LUNA_ONE_SHOT_PAYLOAD: &str = r#"{"subscribe":false}"#;
pub const DEFAULT_LUNA_PROBE_TIMEOUT: Duration = Duration::from_millis(750);

pub const LUNA_LIBRARY_CANDIDATES: &[&str] = &[
    "libluna-service2.so.3",
    "libluna-service2.so",
    "/usr/lib/libluna-service2.so.3",
];

pub const GLIB_LIBRARY_CANDIDATES: &[&str] = &[
    "libglib-2.0.so.0",
    "libglib-2.0.so",
    "/usr/lib/libglib-2.0.so.0",
];

pub fn parse_arc_state_payload(
    arc_reply_json: &str,
    sound_output_json: Option<&str>,
) -> Option<AudioCapabilities> {
    let arc_val: serde_json::Value = serde_json::from_str(arc_reply_json).ok()?;
    let return_ok = arc_val
        .get("returnValue")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);

    let sound_output_str = sound_output_json
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
        .filter(|v| {
            v.get("returnValue")
                .and_then(|b| b.as_bool())
                .unwrap_or(false)
        })
        .and_then(|v| {
            v.get("soundOutput")
                .and_then(|s| s.as_str())
                .map(|s| s.to_ascii_lowercase())
        });

    if !return_ok && sound_output_str.is_none() {
        return None;
    }

    let mut caps_tokens: Vec<String> = Vec::new();
    for key in [
        "earcCapability",
        "arcCapability",
        "audioCodecs",
        "supportedCodecs",
    ] {
        if let Some(arr) = arc_val.get(key).and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(s) = item.as_str() {
                    caps_tokens.push(s.trim().to_ascii_uppercase());
                }
            }
        }
    }

    let earc_atmos = arc_val
        .get("earcATMOS")
        .or_else(|| arc_val.get("earcAtmos"))
        .or_else(|| arc_val.get("atmos"))
        .and_then(|v| match v {
            serde_json::Value::Bool(b) => Some(*b),
            serde_json::Value::String(s) => {
                Some(s.eq_ignore_ascii_case("true") || s.eq_ignore_ascii_case("on"))
            }
            _ => None,
        })
        .unwrap_or(false);

    let raw_arc_mode = extract_mode_string(&arc_val);
    let earc_bool = extract_bool_like(&arc_val, &["earcActive", "isEarc", "eArc"]);
    let arc_bool = extract_bool_like(&arc_val, &["arcActive", "isArc", "connected"]);

    let output_kind = classify_output_kind(
        sound_output_str.as_deref(),
        raw_arc_mode.as_deref(),
        earc_bool,
        arc_bool,
        &caps_tokens,
        earc_atmos,
    );

    let has_cap = |needle: &str| caps_tokens.iter().any(|t| t == needle);
    let has_explicit_caps = !caps_tokens.is_empty();

    let supports_ac3 = if has_explicit_caps {
        has_cap("DD") || has_cap("AC3") || has_cap("DD+") || has_cap("EAC3")
    } else {
        true
    };

    let supports_eac3 = match output_kind {
        AudioOutputKind::ExternalEarc => {
            if has_explicit_caps {
                has_cap("DD+") || has_cap("EAC3") || earc_atmos
            } else {
                true
            }
        }
        AudioOutputKind::ExternalArc => {
            if has_explicit_caps {
                has_cap("DD+") || has_cap("EAC3")
            } else {
                false
            }
        }
        AudioOutputKind::Optical => false,
        // Hardware ADEC decodes EAC3/AC3 to 2.0 LPCM for internal speakers and headphones.
        AudioOutputKind::TvSpeaker
        | AudioOutputKind::Headphones
        | AudioOutputKind::SystemDefault => true,
    };

    let supports_dts = match output_kind {
        AudioOutputKind::ExternalEarc | AudioOutputKind::ExternalArc | AudioOutputKind::Optical => {
            has_cap("DTS") || has_cap("DTS-HD") || has_cap("DTSHD")
        }
        _ => false,
    };

    match output_kind {
        AudioOutputKind::ExternalEarc => {
            let mut caps = AudioCapabilities::webos_earc_passthrough();
            caps.supports_ac3 = supports_ac3;
            caps.supports_eac3 = supports_eac3;
            caps.supports_eac3_atmos = supports_eac3 && (earc_atmos || !has_explicit_caps);
            // webOS 5+ internal apps lack audio/x-truehd passthrough;
            // leave false so Jellyfin direct-streams video and remuxes TrueHD to EAC3.
            caps.supports_truehd = false;
            caps.supports_dts = supports_dts;
            Some(caps)
        }
        AudioOutputKind::ExternalArc => {
            let mut caps = AudioCapabilities::webos_arc();
            caps.supports_ac3 = supports_ac3;
            caps.supports_eac3 = supports_eac3;
            caps.supports_eac3_atmos = supports_eac3 && earc_atmos;
            caps.supports_dts = supports_dts;
            Some(caps)
        }
        AudioOutputKind::Optical => {
            let mut caps = AudioCapabilities::webos_optical();
            caps.supports_ac3 = supports_ac3;
            caps.supports_dts = supports_dts;
            Some(caps)
        }
        AudioOutputKind::Headphones => {
            let mut caps = AudioCapabilities::webos_tv_speaker();
            caps.output_kind = AudioOutputKind::Headphones;
            Some(caps)
        }
        AudioOutputKind::TvSpeaker | AudioOutputKind::SystemDefault => {
            Some(AudioCapabilities::webos_tv_speaker())
        }
    }
}

fn extract_mode_string(val: &serde_json::Value) -> Option<String> {
    for key in [
        "arcActivation",
        "earcState",
        "arcState",
        "arcMode",
        "mode",
        "state",
        "status",
        "soundOutput",
    ] {
        match val.get(key) {
            Some(serde_json::Value::String(s)) if !s.trim().is_empty() => {
                return Some(s.trim().to_ascii_lowercase());
            }
            Some(serde_json::Value::Bool(b)) => {
                return Some(if *b { "on" } else { "off" }.to_string());
            }
            _ => {}
        }
    }
    None
}

fn extract_bool_like(val: &serde_json::Value, keys: &[&str]) -> Option<bool> {
    for key in keys {
        match val.get(*key) {
            Some(serde_json::Value::Bool(b)) => return Some(*b),
            Some(serde_json::Value::String(s)) => {
                let lower = s.trim().to_ascii_lowercase();
                if matches!(lower.as_str(), "true" | "on" | "1" | "active" | "connected") {
                    return Some(true);
                }
                if matches!(
                    lower.as_str(),
                    "false" | "off" | "0" | "inactive" | "disconnected"
                ) {
                    return Some(false);
                }
            }
            _ => {}
        }
    }
    None
}

fn classify_output_kind(
    sound_output: Option<&str>,
    arc_mode: Option<&str>,
    earc_bool: Option<bool>,
    arc_bool: Option<bool>,
    caps_tokens: &[String],
    earc_atmos: bool,
) -> AudioOutputKind {
    if let Some(so) = sound_output {
        if so.contains("tv_speaker") || so.contains("internal") {
            return AudioOutputKind::TvSpeaker;
        }
        if so.contains("optical") {
            return AudioOutputKind::Optical;
        }
        if so.contains("headphone") || so.contains("lineout") || so.contains("bt_") {
            return AudioOutputKind::Headphones;
        }
    }

    if earc_bool == Some(true) {
        return AudioOutputKind::ExternalEarc;
    }

    if let Some(mode) = arc_mode {
        if matches!(
            mode,
            "off"
                | "none"
                | "false"
                | "disable"
                | "disabled"
                | "disconnected"
                | "inactive"
                | "mute"
        ) {
            return AudioOutputKind::TvSpeaker;
        }
        if mode.contains("earc") {
            return AudioOutputKind::ExternalEarc;
        }
        if mode.contains("optical") {
            return AudioOutputKind::Optical;
        }
        if mode.contains("headphone") {
            return AudioOutputKind::Headphones;
        }
        if mode.contains("arc") || matches!(mode, "on" | "true" | "active" | "connected") {
            let has_earc_only_caps = earc_atmos
                || caps_tokens
                    .iter()
                    .any(|c| matches!(c.as_str(), "TRUEHD" | "MAT2PCM" | "MAT" | "LPCM_8CH"));
            return if has_earc_only_caps {
                AudioOutputKind::ExternalEarc
            } else {
                AudioOutputKind::ExternalArc
            };
        }
    }

    if arc_bool == Some(false) || earc_bool == Some(false) {
        return AudioOutputKind::TvSpeaker;
    }

    let has_earc_evidence = earc_atmos
        || caps_tokens
            .iter()
            .any(|c| matches!(c.as_str(), "TRUEHD" | "MAT2PCM" | "MAT"));
    if has_earc_evidence {
        return AudioOutputKind::ExternalEarc;
    }

    if !caps_tokens.is_empty() || arc_bool == Some(true) || sound_output == Some("external_arc") {
        return AudioOutputKind::ExternalArc;
    }

    AudioOutputKind::TvSpeaker
}

#[cfg(target_os = "linux")]
mod imp {
    use std::ffi::{c_void, CStr, CString};
    use std::os::raw::{c_char, c_int, c_ulong};
    use std::ptr;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use beroe_backend::{BackendError, BackendResult};
    use libloading::Library;

    use super::{GLIB_LIBRARY_CANDIDATES, LUNA_LIBRARY_CANDIDATES};

    // LSError layout from libluna-service2.so.3.
    #[repr(C)]
    struct LsError {
        error_code: c_int,
        message: *mut c_char,
        file: *const c_char,
        line: c_int,
        func: *const c_char,
        padding: *mut c_void,
        magic: u32,
    }

    impl Default for LsError {
        fn default() -> Self {
            Self {
                error_code: 0,
                message: ptr::null_mut(),
                file: ptr::null(),
                line: 0,
                func: ptr::null(),
                padding: ptr::null_mut(),
                magic: 0,
            }
        }
    }

    type LsFilterFunc = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> bool;

    type LsErrorInitFn = unsafe extern "C" fn(*mut LsError) -> bool;
    type LsErrorIsSetFn = unsafe extern "C" fn(*mut LsError) -> bool;
    type LsErrorFreeFn = unsafe extern "C" fn(*mut LsError);
    type LsRegisterFn = unsafe extern "C" fn(*const c_char, *mut *mut c_void, *mut LsError) -> bool;
    type LsUnregisterFn = unsafe extern "C" fn(*mut c_void, *mut LsError) -> bool;
    type LsGmainContextAttachFn =
        unsafe extern "C" fn(*mut c_void, *mut c_void, *mut LsError) -> bool;
    type LsCallOneReplyFn = unsafe extern "C" fn(
        *mut c_void,
        *const c_char,
        *const c_char,
        LsFilterFunc,
        *mut c_void,
        *mut c_ulong,
        *mut LsError,
    ) -> bool;
    type LsCallCancelFn = unsafe extern "C" fn(*mut c_void, c_ulong, *mut LsError) -> bool;
    type LsMessageGetPayloadFn = unsafe extern "C" fn(*mut c_void) -> *const c_char;

    type GMainContextNewFn = unsafe extern "C" fn() -> *mut c_void;
    type GMainContextIterationFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
    type GMainContextUnrefFn = unsafe extern "C" fn(*mut c_void);

    struct ReplySlot {
        get_payload: LsMessageGetPayloadFn,
        payload: Arc<Mutex<Option<String>>>,
    }

    unsafe extern "C" fn one_reply_trampoline(
        _sh: *mut c_void,
        msg: *mut c_void,
        ctx: *mut c_void,
    ) -> bool {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if msg.is_null() || ctx.is_null() {
                return;
            }
            let slot = unsafe { &*(ctx as *const ReplySlot) };
            let raw_ptr = unsafe { (slot.get_payload)(msg) };
            if !raw_ptr.is_null() {
                let text = unsafe { CStr::from_ptr(raw_ptr) }
                    .to_string_lossy()
                    .into_owned();
                if let Ok(mut guard) = slot.payload.lock() {
                    *guard = Some(text);
                }
            }
        }));
        true
    }

    pub struct NativeLunaClient {
        _glib_lib: Library,
        _ls2_lib: Library,
        ls_error_init: LsErrorInitFn,
        ls_error_is_set: LsErrorIsSetFn,
        ls_error_free: LsErrorFreeFn,
        ls_register: LsRegisterFn,
        ls_unregister: LsUnregisterFn,
        ls_gmain_context_attach: LsGmainContextAttachFn,
        ls_call_one_reply: LsCallOneReplyFn,
        ls_call_cancel: Option<LsCallCancelFn>,
        ls_message_get_payload: LsMessageGetPayloadFn,
        g_main_context_new: GMainContextNewFn,
        g_main_context_iteration: GMainContextIterationFn,
        g_main_context_unref: GMainContextUnrefFn,
    }

    // SAFETY: Each call allocates a private LSHandle + GMainContext and destroys both before returning.
    unsafe impl Send for NativeLunaClient {}
    unsafe impl Sync for NativeLunaClient {}

    impl NativeLunaClient {
        pub fn try_load() -> BackendResult<Self> {
            let glib_lib = load_first_library(GLIB_LIBRARY_CANDIDATES, "libglib-2.0.so.0")?;
            let ls2_lib = load_first_library(LUNA_LIBRARY_CANDIDATES, "libluna-service2.so.3")?;

            unsafe {
                let ls_error_init = *ls2_lib
                    .get::<LsErrorInitFn>(b"LSErrorInit\0")
                    .map_err(|e| symbol_err("libluna-service2.so.3", "LSErrorInit", e))?;
                let ls_error_is_set = *ls2_lib
                    .get::<LsErrorIsSetFn>(b"LSErrorIsSet\0")
                    .map_err(|e| symbol_err("libluna-service2.so.3", "LSErrorIsSet", e))?;
                let ls_error_free = *ls2_lib
                    .get::<LsErrorFreeFn>(b"LSErrorFree\0")
                    .map_err(|e| symbol_err("libluna-service2.so.3", "LSErrorFree", e))?;
                let ls_register = *ls2_lib
                    .get::<LsRegisterFn>(b"LSRegister\0")
                    .map_err(|e| symbol_err("libluna-service2.so.3", "LSRegister", e))?;
                let ls_unregister = *ls2_lib
                    .get::<LsUnregisterFn>(b"LSUnregister\0")
                    .map_err(|e| symbol_err("libluna-service2.so.3", "LSUnregister", e))?;
                let ls_gmain_context_attach = *ls2_lib
                    .get::<LsGmainContextAttachFn>(b"LSGmainContextAttach\0")
                    .map_err(|e| symbol_err("libluna-service2.so.3", "LSGmainContextAttach", e))?;
                let ls_call_one_reply = *ls2_lib
                    .get::<LsCallOneReplyFn>(b"LSCallOneReply\0")
                    .map_err(|e| symbol_err("libluna-service2.so.3", "LSCallOneReply", e))?;
                let ls_call_cancel = ls2_lib
                    .get::<LsCallCancelFn>(b"LSCallCancel\0")
                    .ok()
                    .map(|s| *s);
                let ls_message_get_payload = *ls2_lib
                    .get::<LsMessageGetPayloadFn>(b"LSMessageGetPayload\0")
                    .map_err(|e| symbol_err("libluna-service2.so.3", "LSMessageGetPayload", e))?;

                let g_main_context_new = *glib_lib
                    .get::<GMainContextNewFn>(b"g_main_context_new\0")
                    .map_err(|e| symbol_err("libglib-2.0.so.0", "g_main_context_new", e))?;
                let g_main_context_iteration = *glib_lib
                    .get::<GMainContextIterationFn>(b"g_main_context_iteration\0")
                    .map_err(|e| symbol_err("libglib-2.0.so.0", "g_main_context_iteration", e))?;
                let g_main_context_unref = *glib_lib
                    .get::<GMainContextUnrefFn>(b"g_main_context_unref\0")
                    .map_err(|e| symbol_err("libglib-2.0.so.0", "g_main_context_unref", e))?;

                Ok(Self {
                    _glib_lib: glib_lib,
                    _ls2_lib: ls2_lib,
                    ls_error_init,
                    ls_error_is_set,
                    ls_error_free,
                    ls_register,
                    ls_unregister,
                    ls_gmain_context_attach,
                    ls_call_one_reply,
                    ls_call_cancel,
                    ls_message_get_payload,
                    g_main_context_new,
                    g_main_context_iteration,
                    g_main_context_unref,
                })
            }
        }

        pub fn call_one_reply(
            &self,
            app_id: Option<&str>,
            uri: &str,
            payload_json: &str,
            timeout: Duration,
        ) -> BackendResult<String> {
            let uri_c = CString::new(uri).map_err(|_| BackendError::InvalidParameter {
                detail: "ls2 uri contains nul byte".to_string(),
            })?;
            let payload_c =
                CString::new(payload_json).map_err(|_| BackendError::InvalidParameter {
                    detail: "ls2 payload contains nul byte".to_string(),
                })?;

            unsafe {
                let mut lserr = LsError::default();
                (self.ls_error_init)(&mut lserr);

                let mut sh: *mut c_void = ptr::null_mut();
                // Fall back to anonymous NULL client if SAM has no service role registered for app_id.
                let registered = if let Some(id) = app_id.filter(|s| !s.trim().is_empty()) {
                    if let Ok(id_c) = CString::new(id.trim()) {
                        if (self.ls_register)(id_c.as_ptr(), &mut sh, &mut lserr) && !sh.is_null() {
                            true
                        } else {
                            self.free_if_set(&mut lserr);
                            lserr = LsError::default();
                            (self.ls_error_init)(&mut lserr);
                            (self.ls_register)(ptr::null(), &mut sh, &mut lserr) && !sh.is_null()
                        }
                    } else {
                        (self.ls_register)(ptr::null(), &mut sh, &mut lserr) && !sh.is_null()
                    }
                } else {
                    (self.ls_register)(ptr::null(), &mut sh, &mut lserr) && !sh.is_null()
                };

                if !registered || sh.is_null() {
                    let (err_code, err_msg) = self.extract_and_free_error(&mut lserr);
                    return Err(BackendError::NativeCallFailed {
                        operation: "LSRegister",
                        code: err_code,
                        message: err_msg,
                    });
                }

                let gctx = (self.g_main_context_new)();
                if gctx.is_null() {
                    self.unregister_handle(sh);
                    return Err(BackendError::NativeCallFailed {
                        operation: "g_main_context_new",
                        code: None,
                        message: "null gmaincontext".to_string(),
                    });
                }

                if !(self.ls_gmain_context_attach)(sh, gctx, &mut lserr) {
                    let (err_code, err_msg) = self.extract_and_free_error(&mut lserr);
                    self.unregister_handle(sh);
                    (self.g_main_context_unref)(gctx);
                    return Err(BackendError::NativeCallFailed {
                        operation: "LSGmainContextAttach",
                        code: err_code,
                        message: err_msg,
                    });
                }

                let reply_arc: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
                let mut slot = Box::new(ReplySlot {
                    get_payload: self.ls_message_get_payload,
                    payload: Arc::clone(&reply_arc),
                });
                let slot_ptr: *mut ReplySlot = &mut *slot;

                let mut token: c_ulong = 0;
                let called = (self.ls_call_one_reply)(
                    sh,
                    uri_c.as_ptr(),
                    payload_c.as_ptr(),
                    one_reply_trampoline,
                    slot_ptr as *mut c_void,
                    &mut token,
                    &mut lserr,
                );

                if !called {
                    let (err_code, err_msg) = self.extract_and_free_error(&mut lserr);
                    self.unregister_handle(sh);
                    (self.g_main_context_unref)(gctx);
                    return Err(BackendError::NativeCallFailed {
                        operation: "LSCallOneReply",
                        code: err_code,
                        message: err_msg,
                    });
                }

                let deadline = Instant::now() + timeout;
                loop {
                    let _ = (self.g_main_context_iteration)(gctx, 0);
                    if reply_arc.lock().is_ok_and(|g| g.is_some()) || Instant::now() >= deadline {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(8));
                }

                let result_opt = reply_arc.lock().ok().and_then(|mut guard| guard.take());

                if result_opt.is_none() && token != 0 {
                    if let Some(cancel_fn) = self.ls_call_cancel {
                        let mut cancel_err = LsError::default();
                        (self.ls_error_init)(&mut cancel_err);
                        let _ = cancel_fn(sh, token, &mut cancel_err);
                        self.free_if_set(&mut cancel_err);
                    }
                }

                self.unregister_handle(sh);
                (self.g_main_context_unref)(gctx);
                drop(slot);

                result_opt.ok_or_else(|| BackendError::NativeCallFailed {
                    operation: "LSCallOneReply",
                    code: None,
                    message: format!("ls2 reply timeout: {uri}"),
                })
            }
        }

        unsafe fn unregister_handle(&self, sh: *mut c_void) {
            let mut err = LsError::default();
            unsafe {
                (self.ls_error_init)(&mut err);
                let _ = (self.ls_unregister)(sh, &mut err);
                self.free_if_set(&mut err);
            }
        }

        unsafe fn extract_and_free_error(&self, err: *mut LsError) -> (Option<c_int>, String) {
            if err.is_null() {
                return (None, "unknown ls2 error".to_string());
            }
            if unsafe { (self.ls_error_is_set)(err) } {
                // LSErrorFree tail-calls LSErrorInit and zeroes error_code.
                let code = unsafe { (*err).error_code };
                let ptr = unsafe { (*err).message };
                let s = if ptr.is_null() {
                    "ls2 error".to_string()
                } else {
                    unsafe { CStr::from_ptr(ptr) }
                        .to_string_lossy()
                        .into_owned()
                };
                unsafe { (self.ls_error_free)(err) };
                (Some(code), s)
            } else {
                (None, "ls2 call failed".to_string())
            }
        }

        unsafe fn free_if_set(&self, err: *mut LsError) {
            if !err.is_null() && unsafe { (self.ls_error_is_set)(err) } {
                unsafe { (self.ls_error_free)(err) };
            }
        }
    }

    fn load_first_library(candidates: &[&str], label: &str) -> BackendResult<Library> {
        let mut last_err = String::new();
        for path in candidates {
            match unsafe { Library::new(path) } {
                Ok(lib) => return Ok(lib),
                Err(e) => last_err = e.to_string(),
            }
        }
        Err(BackendError::LibraryUnavailable {
            library: label.to_string(),
            reason: last_err,
        })
    }

    fn symbol_err(library: &str, symbol: &str, err: libloading::Error) -> BackendError {
        BackendError::LibraryUnavailable {
            library: format!("{library}:{symbol}"),
            reason: err.to_string(),
        }
    }
}

pub struct LunaArcProbe {
    app_id: String,
    timeout: Duration,
    #[cfg(target_os = "linux")]
    client: Option<imp::NativeLunaClient>,
}

impl std::fmt::Debug for LunaArcProbe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LunaArcProbe")
            .field("app_id", &self.app_id)
            .field("timeout", &self.timeout)
            .field("is_available", &self.is_available())
            .finish()
    }
}

impl LunaArcProbe {
    pub fn new(app_id: &str) -> Self {
        Self::with_timeout(app_id, DEFAULT_LUNA_PROBE_TIMEOUT)
    }

    pub fn with_timeout(app_id: &str, timeout: Duration) -> Self {
        #[cfg(target_os = "linux")]
        let client = imp::NativeLunaClient::try_load().ok();

        Self {
            app_id: app_id.trim().to_string(),
            timeout,
            #[cfg(target_os = "linux")]
            client,
        }
    }

    pub const fn is_available(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.client.is_some()
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    pub fn probe_audio_capabilities(&self) -> AudioCapabilities {
        self.try_probe_audio_capabilities()
            .unwrap_or_else(AudioCapabilities::webos_tv_speaker)
    }

    pub fn try_probe_audio_capabilities(&self) -> Option<AudioCapabilities> {
        #[cfg(target_os = "linux")]
        {
            let client = self.client.as_ref()?;
            let app_id_opt = (!self.app_id.is_empty()).then_some(self.app_id.as_str());

            let arc_reply = client
                .call_one_reply(
                    app_id_opt,
                    LUNA_GET_ARC_STATE_URI,
                    LUNA_ONE_SHOT_PAYLOAD,
                    self.timeout,
                )
                .ok()?;

            let sound_timeout = self.timeout.min(Duration::from_millis(250));
            let sound_reply = client
                .call_one_reply(
                    app_id_opt,
                    LUNA_GET_SOUND_OUTPUT_URI,
                    LUNA_ONE_SHOT_PAYLOAD,
                    sound_timeout,
                )
                .ok();

            parse_arc_state_payload(&arc_reply, sound_reply.as_deref())
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_active_webos_earc_passthrough_with_atmos_and_caps_truehd_to_remux() {
        let arc_json = r#"{
            "returnValue": true,
            "arcState": "eARC",
            "earcCapability": ["DD", "DD+", "MAT2PCM", "TrueHD", "PCM"],
            "earcATMOS": true
        }"#;

        let caps = parse_arc_state_payload(arc_json, None).expect("valid eARC payload");
        assert_eq!(caps.output_kind, AudioOutputKind::ExternalEarc);
        assert_eq!(caps.max_channels, 8);
        assert!(caps.earc_active);
        assert!(caps.supports_ac3);
        assert!(caps.supports_eac3);
        assert!(caps.supports_eac3_atmos);
        assert!(!caps.supports_truehd);
        assert!(!caps.supports_dts);
    }

    #[test]
    fn parses_inactive_arc_or_tv_speaker_override_as_2ch_stereo() {
        let arc_off = r#"{"returnValue": true, "arcState": "off", "earcATMOS": false}"#;
        let caps = parse_arc_state_payload(arc_off, None).expect("valid off payload");
        assert_eq!(caps.output_kind, AudioOutputKind::TvSpeaker);
        assert_eq!(caps.max_channels, 2);
        assert!(!caps.earc_active);

        let arc_cable = r#"{
            "returnValue": true,
            "arcState": "eARC",
            "earcCapability": ["DD", "DD+", "PCM"],
            "earcATMOS": true
        }"#;
        let sound_tv = r#"{"returnValue": true, "soundOutput": "tv_speaker"}"#;
        let overridden =
            parse_arc_state_payload(arc_cable, Some(sound_tv)).expect("tv_speaker override");
        assert_eq!(overridden.output_kind, AudioOutputKind::TvSpeaker);
        assert_eq!(overridden.max_channels, 2);
        assert!(!overridden.earc_active);
    }

    #[test]
    fn parses_standard_arc_5_1_and_optical_outputs() {
        let arc_legacy = r#"{
            "returnValue": true,
            "arcState": "ARC",
            "arcCapability": ["DD", "PCM"],
            "earcATMOS": false
        }"#;
        let caps = parse_arc_state_payload(arc_legacy, None).expect("legacy ARC");
        assert_eq!(caps.output_kind, AudioOutputKind::ExternalArc);
        assert_eq!(caps.max_channels, 6);
        assert!(!caps.earc_active);
        assert!(caps.supports_ac3);
        assert!(!caps.supports_eac3);

        let optical_sound = r#"{"returnValue": true, "soundOutput": "external_optical"}"#;
        let opt_caps =
            parse_arc_state_payload(arc_legacy, Some(optical_sound)).expect("optical output");
        assert_eq!(opt_caps.output_kind, AudioOutputKind::Optical);
        assert_eq!(opt_caps.max_channels, 6);
        assert!(opt_caps.supports_ac3);
        assert!(!opt_caps.supports_eac3);
    }

    #[test]
    fn parses_arc_activation_earc_and_off_with_cached_capabilities() {
        let earc_non_atmos = r#"{
            "returnValue": true,
            "arcActivation": "eARC",
            "earcCapability": ["DD", "DD+", "PCM"],
            "earcATMOS": false
        }"#;
        let earc_caps =
            parse_arc_state_payload(earc_non_atmos, None).expect("webOS 5+ eARC activation");
        assert_eq!(earc_caps.output_kind, AudioOutputKind::ExternalEarc);
        assert_eq!(earc_caps.max_channels, 8);
        assert!(earc_caps.earc_active);
        assert!(earc_caps.supports_eac3);
        assert!(!earc_caps.supports_eac3_atmos);

        let arc_off_cached = r#"{
            "returnValue": true,
            "arcActivation": "off",
            "earcCapability": ["DD", "DD+", "MAT2PCM", "PCM"],
            "earcATMOS": true
        }"#;
        let off_caps =
            parse_arc_state_payload(arc_off_cached, None).expect("webOS 5+ arcActivation off");
        assert_eq!(off_caps.output_kind, AudioOutputKind::TvSpeaker);
        assert_eq!(off_caps.max_channels, 2);
        assert!(!off_caps.earc_active);
    }
}
