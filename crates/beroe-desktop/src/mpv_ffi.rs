#![allow(non_camel_case_types)]

use std::env;
use std::ffi::{c_char, c_double, c_int, c_ulong, c_void, CStr};
use std::path::Path;

use beroe_backend::{BackendError, BackendResult};
use libloading::Library;

#[repr(C)]
pub struct mpv_handle {
    _private: [u8; 0],
}

#[repr(C)]
pub struct mpv_render_context {
    _private: [u8; 0],
}

pub const MPV_ERROR_SUCCESS: c_int = 0;
pub const MPV_ERROR_LOADING_FAILED: c_int = -13;
pub const MPV_ERROR_VO_INIT_FAILED: c_int = -15;
pub const MPV_ERROR_UNKNOWN_FORMAT: c_int = -17;
pub const MPV_ERROR_UNSUPPORTED: c_int = -18;

pub const MPV_FORMAT_FLAG: c_int = 3;
pub const MPV_FORMAT_INT64: c_int = 4;
pub const MPV_FORMAT_DOUBLE: c_int = 5;

pub const MPV_EVENT_NONE: c_int = 0;
pub const MPV_EVENT_SHUTDOWN: c_int = 1;
pub const MPV_EVENT_LOG_MESSAGE: c_int = 2;
pub const MPV_EVENT_START_FILE: c_int = 6;
pub const MPV_EVENT_END_FILE: c_int = 7;
pub const MPV_EVENT_FILE_LOADED: c_int = 8;
pub const MPV_EVENT_SEEK: c_int = 20;
pub const MPV_EVENT_PLAYBACK_RESTART: c_int = 21;
pub const MPV_EVENT_PROPERTY_CHANGE: c_int = 22;

pub const MPV_END_FILE_REASON_EOF: c_int = 0;
pub const MPV_END_FILE_REASON_STOP: c_int = 2;
pub const MPV_END_FILE_REASON_QUIT: c_int = 3;
pub const MPV_END_FILE_REASON_ERROR: c_int = 4;
pub const MPV_END_FILE_REASON_REDIRECT: c_int = 5;

pub const MPV_RENDER_PARAM_INVALID: c_int = 0;
pub const MPV_RENDER_PARAM_API_TYPE: c_int = 1;
pub const MPV_RENDER_PARAM_OPENGL_INIT_PARAMS: c_int = 2;
pub const MPV_RENDER_PARAM_OPENGL_FBO: c_int = 3;
pub const MPV_RENDER_PARAM_FLIP_Y: c_int = 4;
pub const MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME: c_int = 12;

pub const MPV_RENDER_UPDATE_FRAME: u64 = 1 << 0;
pub const MPV_RENDER_API_TYPE_OPENGL: &[u8] = b"opengl\0";

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct mpv_event {
    pub event_id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct mpv_event_property {
    pub name: *const c_char,
    pub format: c_int,
    pub data: *mut c_void,
}

// 8-byte v1 prefix (`reason` + `error`) so dereferencing `ev.data` on libmpv.so.1 (< 1.108)
// never reads past the allocation.
#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct mpv_event_end_file {
    pub reason: c_int,
    pub error: c_int,
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct mpv_event_log_message {
    pub prefix: *const c_char,
    pub level: *const c_char,
    pub text: *const c_char,
    pub log_level: c_int,
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct mpv_render_param {
    pub type_: c_int,
    pub data: *mut c_void,
}

pub type MpvOpenglGetProcAddressFn =
    unsafe extern "C" fn(ctx: *mut c_void, name: *const c_char) -> *mut c_void;

pub type MpvRenderUpdateFn = unsafe extern "C" fn(cb_ctx: *mut c_void);

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct mpv_opengl_init_params {
    pub get_proc_address: Option<MpvOpenglGetProcAddressFn>,
    pub get_proc_address_ctx: *mut c_void,
    // Trailing NULL `extra_exts` pointer for libmpv.so.1 ABI compatibility.
    pub extra_exts_v1_compat: *const c_char,
}

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct mpv_opengl_fbo {
    pub fbo: c_int,
    pub w: c_int,
    pub h: c_int,
    pub internal_format: c_int,
}

pub struct MpvLibrary {
    loaded_name: String,
    pub client_api_version: unsafe extern "C" fn() -> c_ulong,
    pub error_string: unsafe extern "C" fn(error: c_int) -> *const c_char,
    pub create: unsafe extern "C" fn() -> *mut mpv_handle,
    pub initialize: unsafe extern "C" fn(ctx: *mut mpv_handle) -> c_int,
    pub terminate_destroy: unsafe extern "C" fn(ctx: *mut mpv_handle),
    pub command: unsafe extern "C" fn(ctx: *mut mpv_handle, args: *const *const c_char) -> c_int,
    pub set_option_string: unsafe extern "C" fn(
        ctx: *mut mpv_handle,
        name: *const c_char,
        data: *const c_char,
    ) -> c_int,
    pub set_property: unsafe extern "C" fn(
        ctx: *mut mpv_handle,
        name: *const c_char,
        format: c_int,
        data: *mut c_void,
    ) -> c_int,
    pub set_property_string: unsafe extern "C" fn(
        ctx: *mut mpv_handle,
        name: *const c_char,
        data: *const c_char,
    ) -> c_int,
    pub get_property: unsafe extern "C" fn(
        ctx: *mut mpv_handle,
        name: *const c_char,
        format: c_int,
        data: *mut c_void,
    ) -> c_int,
    pub observe_property: unsafe extern "C" fn(
        mpv: *mut mpv_handle,
        reply_userdata: u64,
        name: *const c_char,
        format: c_int,
    ) -> c_int,
    pub wait_event: unsafe extern "C" fn(ctx: *mut mpv_handle, timeout: c_double) -> *mut mpv_event,
    pub request_log_messages:
        unsafe extern "C" fn(ctx: *mut mpv_handle, min_level: *const c_char) -> c_int,
    pub render_context_create: unsafe extern "C" fn(
        res: *mut *mut mpv_render_context,
        mpv: *mut mpv_handle,
        params: *mut mpv_render_param,
    ) -> c_int,
    pub render_context_set_update_callback: unsafe extern "C" fn(
        ctx: *mut mpv_render_context,
        callback: Option<MpvRenderUpdateFn>,
        callback_ctx: *mut c_void,
    ),
    pub render_context_update: unsafe extern "C" fn(ctx: *mut mpv_render_context) -> u64,
    pub render_context_render:
        unsafe extern "C" fn(ctx: *mut mpv_render_context, params: *mut mpv_render_param) -> c_int,
    pub render_context_report_swap: unsafe extern "C" fn(ctx: *mut mpv_render_context),
    pub render_context_free: unsafe extern "C" fn(ctx: *mut mpv_render_context),
    // Must drop last so `Library` outlives every resolved symbol pointer.
    _library: Library,
}

impl std::fmt::Debug for MpvLibrary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MpvLibrary")
            .field("loaded_name", &self.loaded_name)
            .finish()
    }
}

pub fn candidate_libmpv_names() -> &'static [&'static str] {
    #[cfg(target_os = "windows")]
    {
        &[
            "libmpv-2.dll",
            "mpv-2.dll",
            "mpv-1.dll",
            "libmpv.dll",
            "libmpv.so.2",
            "libmpv.so.1",
            "libmpv.dylib",
        ]
    }
    #[cfg(target_os = "macos")]
    {
        &[
            "libmpv.dylib",
            "libmpv.2.dylib",
            "libmpv.1.dylib",
            "/opt/homebrew/lib/libmpv.dylib",
            "/usr/local/lib/libmpv.dylib",
            "libmpv.so.2",
            "libmpv.so.1",
            "libmpv-2.dll",
        ]
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        &[
            "libmpv.so.2",
            "libmpv.so.1",
            "libmpv.so",
            "libmpv-2.dll",
            "libmpv.dylib",
        ]
    }
}

impl MpvLibrary {
    pub fn load() -> BackendResult<Self> {
        if let Ok(override_path) = env::var("BEROE_LIBMPV_PATH") {
            let trimmed = override_path.trim();
            if !trimmed.is_empty() {
                return Self::load_from_path(Path::new(trimmed));
            }
        }

        let candidates = candidate_libmpv_names();
        let mut primary_error = String::new();
        for &candidate in candidates {
            match unsafe { Library::new(candidate) } {
                Ok(lib) => return Self::from_library(candidate.to_string(), lib),
                Err(err) if primary_error.is_empty() => primary_error = err.to_string(),
                Err(_) => {}
            }
        }

        let primary = candidates.first().copied().unwrap_or("libmpv");
        Err(BackendError::LibraryUnavailable {
            library: primary.to_string(),
            reason: format!("dlopen failed ({}): {primary_error}", candidates.join(", ")),
        })
    }

    pub fn load_from_path(path: &Path) -> BackendResult<Self> {
        let display = path.display().to_string();
        let lib =
            unsafe { Library::new(path) }.map_err(|err| BackendError::LibraryUnavailable {
                library: display.clone(),
                reason: format!("dlopen '{display}': {err}"),
            })?;
        Self::from_library(display, lib)
    }

    pub fn loaded_name(&self) -> &str {
        &self.loaded_name
    }

    pub fn error_message(&self, code: c_int) -> String {
        unsafe {
            let ptr = (self.error_string)(code);
            if ptr.is_null() {
                format!("mpv error {code}")
            } else {
                CStr::from_ptr(ptr).to_string_lossy().into_owned()
            }
        }
    }

    fn from_library(loaded_name: String, lib: Library) -> BackendResult<Self> {
        macro_rules! sym {
            ($name:literal, $ty:ty) => {{
                let symbol = unsafe { lib.get::<$ty>($name) }.map_err(|err| {
                    BackendError::LibraryUnavailable {
                        library: loaded_name.clone(),
                        reason: format!(
                            "missing symbol '{}': {}",
                            String::from_utf8_lossy($name).trim_end_matches('\0'),
                            err
                        ),
                    }
                })?;
                *symbol
            }};
        }

        Ok(Self {
            client_api_version: sym!(
                b"mpv_client_api_version\0",
                unsafe extern "C" fn() -> c_ulong
            ),
            error_string: sym!(
                b"mpv_error_string\0",
                unsafe extern "C" fn(c_int) -> *const c_char
            ),
            create: sym!(b"mpv_create\0", unsafe extern "C" fn() -> *mut mpv_handle),
            initialize: sym!(
                b"mpv_initialize\0",
                unsafe extern "C" fn(*mut mpv_handle) -> c_int
            ),
            terminate_destroy: sym!(
                b"mpv_terminate_destroy\0",
                unsafe extern "C" fn(*mut mpv_handle)
            ),
            command: sym!(
                b"mpv_command\0",
                unsafe extern "C" fn(*mut mpv_handle, *const *const c_char) -> c_int
            ),
            set_option_string: sym!(
                b"mpv_set_option_string\0",
                unsafe extern "C" fn(*mut mpv_handle, *const c_char, *const c_char) -> c_int
            ),
            set_property: sym!(
                b"mpv_set_property\0",
                unsafe extern "C" fn(*mut mpv_handle, *const c_char, c_int, *mut c_void) -> c_int
            ),
            set_property_string: sym!(
                b"mpv_set_property_string\0",
                unsafe extern "C" fn(*mut mpv_handle, *const c_char, *const c_char) -> c_int
            ),
            get_property: sym!(
                b"mpv_get_property\0",
                unsafe extern "C" fn(*mut mpv_handle, *const c_char, c_int, *mut c_void) -> c_int
            ),
            observe_property: sym!(
                b"mpv_observe_property\0",
                unsafe extern "C" fn(*mut mpv_handle, u64, *const c_char, c_int) -> c_int
            ),
            wait_event: sym!(
                b"mpv_wait_event\0",
                unsafe extern "C" fn(*mut mpv_handle, c_double) -> *mut mpv_event
            ),
            request_log_messages: sym!(
                b"mpv_request_log_messages\0",
                unsafe extern "C" fn(*mut mpv_handle, *const c_char) -> c_int
            ),
            render_context_create: sym!(
                b"mpv_render_context_create\0",
                unsafe extern "C" fn(
                    *mut *mut mpv_render_context,
                    *mut mpv_handle,
                    *mut mpv_render_param,
                ) -> c_int
            ),
            render_context_set_update_callback: sym!(
                b"mpv_render_context_set_update_callback\0",
                unsafe extern "C" fn(
                    *mut mpv_render_context,
                    Option<MpvRenderUpdateFn>,
                    *mut c_void,
                )
            ),
            render_context_update: sym!(
                b"mpv_render_context_update\0",
                unsafe extern "C" fn(*mut mpv_render_context) -> u64
            ),
            render_context_render: sym!(
                b"mpv_render_context_render\0",
                unsafe extern "C" fn(*mut mpv_render_context, *mut mpv_render_param) -> c_int
            ),
            render_context_report_swap: sym!(
                b"mpv_render_context_report_swap\0",
                unsafe extern "C" fn(*mut mpv_render_context)
            ),
            render_context_free: sym!(
                b"mpv_render_context_free\0",
                unsafe extern "C" fn(*mut mpv_render_context)
            ),
            loaded_name,
            _library: lib,
        })
    }
}

// libmpv requires LC_NUMERIC="C"; check read-only first to avoid mutating global locale unnecessarily.
pub fn ensure_c_numeric_locale() {
    extern "C" {
        fn setlocale(category: c_int, locale: *const c_char) -> *mut c_char;
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    const LC_NUMERIC: c_int = 1;

    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    const LC_NUMERIC: c_int = 4;

    unsafe {
        let current = setlocale(LC_NUMERIC, std::ptr::null());
        if !current.is_null() && CStr::from_ptr(current).to_bytes() == b"C" {
            return;
        }
        let _ = setlocale(LC_NUMERIC, c"C".as_ptr());
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::c_int;

    use super::{ensure_c_numeric_locale, mpv_event_end_file};

    #[test]
    fn mpv_event_end_file_matches_8_byte_v1_layout() {
        assert_eq!(
            std::mem::size_of::<mpv_event_end_file>(),
            2 * std::mem::size_of::<c_int>()
        );
        assert_eq!(
            std::mem::align_of::<mpv_event_end_file>(),
            std::mem::align_of::<c_int>()
        );
    }

    #[test]
    fn ensure_c_numeric_locale_is_idempotent() {
        ensure_c_numeric_locale();
        ensure_c_numeric_locale();
    }
}
