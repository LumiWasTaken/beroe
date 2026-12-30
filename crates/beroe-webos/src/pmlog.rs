use beroe_backend::LogLevel;

pub const DEFAULT_PMLOG_CONTEXT_NAME: &str = "beroe";

pub const PMLOG_LIBRARY_CANDIDATES: &[&str] = &[
    "libPmLogLib.so.3",
    "libPmLogLib.so",
    "/usr/lib/libPmLogLib.so.3",
];

pub const PMLOG_LEVEL_ERROR: i32 = 3;
pub const PMLOG_LEVEL_WARNING: i32 = 4;
pub const PMLOG_LEVEL_INFO: i32 = 6;
pub const PMLOG_LEVEL_DEBUG: i32 = 7;

pub const fn to_pmlog_level(level: LogLevel) -> i32 {
    match level {
        LogLevel::Error => PMLOG_LEVEL_ERROR,
        LogLevel::Warn => PMLOG_LEVEL_WARNING,
        LogLevel::Info => PMLOG_LEVEL_INFO,
        LogLevel::Debug => PMLOG_LEVEL_DEBUG,
    }
}

pub const fn pmlog_msgid(level: LogLevel) -> Option<&'static str> {
    match level {
        LogLevel::Error => Some("BEROE_ERR"),
        LogLevel::Warn => Some("BEROE_WARN"),
        LogLevel::Info => Some("BEROE_INFO"),
        LogLevel::Debug => None,
    }
}

pub fn format_pmlog_kv_json(target: &str) -> String {
    let clean_target = sanitize_c_string_text(if target.trim().is_empty() {
        "app"
    } else {
        target.trim()
    });
    serde_json::json!({ "target": clean_target }).to_string()
}

pub fn sanitize_c_string_text(input: &str) -> String {
    if input.as_bytes().contains(&0) {
        input.replace('\0', " ")
    } else {
        input.to_string()
    }
}

// libPmLogLib.so.3 rejects NUL, whitespace, and control characters in context names.
pub fn sanitize_pmlog_context_name(input: &str) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return DEFAULT_PMLOG_CONTEXT_NAME.to_string();
    }
    let cleaned: String = trimmed
        .chars()
        .map(|ch| {
            if ch == '\0' || ch.is_whitespace() || ch.is_control() {
                '_'
            } else {
                ch
            }
        })
        .collect();
    if cleaned.is_empty() {
        DEFAULT_PMLOG_CONTEXT_NAME.to_string()
    } else {
        cleaned
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::ffi::{c_void, CString};
    use std::os::raw::{c_char, c_int};
    use std::ptr;

    use beroe_backend::LogLevel;
    use libloading::Library;

    use super::{
        format_pmlog_kv_json, pmlog_msgid, sanitize_c_string_text, sanitize_pmlog_context_name,
        to_pmlog_level, PMLOG_LIBRARY_CANDIDATES,
    };

    type PmLogGetContextFn = unsafe extern "C" fn(*const c_char, *mut *mut c_void) -> c_int;
    type PmLogStringFn = unsafe extern "C" fn(
        *mut c_void,
        c_int,
        *const c_char,
        *const c_char,
        *const c_char,
    ) -> c_int;

    pub struct NativePmLog {
        _lib: Library,
        context: *mut c_void,
        pm_log_string: PmLogStringFn,
    }

    // SAFETY: libPmLogLib.so.3 serializes context lookup and PmLogString_ via PmLogPrvLock.
    unsafe impl Send for NativePmLog {}
    unsafe impl Sync for NativePmLog {}

    impl NativePmLog {
        pub fn try_load(context_name: &str, candidates: &[&str]) -> Option<Self> {
            let clean_ctx = CString::new(sanitize_pmlog_context_name(context_name)).ok()?;

            for path in candidates {
                let Ok(lib) = (unsafe { Library::new(path) }) else {
                    continue;
                };

                let get_ctx = unsafe {
                    lib.get::<PmLogGetContextFn>(b"PmLogGetContext\0")
                        .ok()
                        .map(|sym| *sym)
                };
                let log_str = unsafe {
                    lib.get::<PmLogStringFn>(b"PmLogString_\0")
                        .ok()
                        .map(|sym| *sym)
                };

                let (Some(get_ctx_fn), Some(pm_log_string)) = (get_ctx, log_str) else {
                    continue;
                };

                let mut context: *mut c_void = ptr::null_mut();
                let rc = unsafe { get_ctx_fn(clean_ctx.as_ptr(), &mut context) };
                if rc == 0 && !context.is_null() {
                    return Some(Self {
                        _lib: lib,
                        context,
                        pm_log_string,
                    });
                }
            }

            None
        }

        pub fn emit(&self, level: LogLevel, target: &str, message: &str) -> bool {
            let native_level = to_pmlog_level(level);
            match pmlog_msgid(level) {
                None => {
                    // kPmLogLevel_Debug (7) requires msgid == NULL and kvpairs == NULL.
                    let formatted = if target.trim().is_empty() {
                        sanitize_c_string_text(message)
                    } else {
                        format!(
                            "[{}] {}",
                            sanitize_c_string_text(target.trim()),
                            sanitize_c_string_text(message)
                        )
                    };
                    let Ok(msg_c) = CString::new(formatted) else {
                        return false;
                    };
                    let rc = unsafe {
                        (self.pm_log_string)(
                            self.context,
                            native_level,
                            ptr::null(),
                            ptr::null(),
                            msg_c.as_ptr(),
                        )
                    };
                    rc == 0
                }
                Some(msgid_str) => {
                    let Ok(msgid_c) = CString::new(msgid_str) else {
                        return false;
                    };
                    let Ok(kv_c) = CString::new(format_pmlog_kv_json(target)) else {
                        return false;
                    };
                    let Ok(msg_c) = CString::new(sanitize_c_string_text(message)) else {
                        return false;
                    };
                    let rc = unsafe {
                        (self.pm_log_string)(
                            self.context,
                            native_level,
                            msgid_c.as_ptr(),
                            kv_c.as_ptr(),
                            msg_c.as_ptr(),
                        )
                    };
                    rc == 0
                }
            }
        }
    }

    pub fn try_open_default(context_name: &str) -> Option<NativePmLog> {
        NativePmLog::try_load(context_name, PMLOG_LIBRARY_CANDIDATES)
    }
}

pub struct PmLogLogger {
    context_name: String,
    mirror_stderr: bool,
    #[cfg(target_os = "linux")]
    native: Option<imp::NativePmLog>,
}

impl Default for PmLogLogger {
    fn default() -> Self {
        Self::new(DEFAULT_PMLOG_CONTEXT_NAME)
    }
}

impl std::fmt::Debug for PmLogLogger {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PmLogLogger")
            .field("context_name", &self.context_name)
            .field("is_native_pmlog", &self.is_native_active())
            .field("mirror_stderr", &self.mirror_stderr)
            .finish()
    }
}

impl PmLogLogger {
    pub fn new(context_name: &str) -> Self {
        let name = sanitize_pmlog_context_name(context_name);

        #[cfg(target_os = "linux")]
        let native = imp::try_open_default(&name);

        let mirror_stderr = std::env::var("BEROE_LOG_STDERR")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);

        Self {
            context_name: name,
            mirror_stderr,
            #[cfg(target_os = "linux")]
            native,
        }
    }

    #[cfg(target_os = "linux")]
    pub fn with_candidates(context_name: &str, candidates: &[&str]) -> Self {
        let name = sanitize_pmlog_context_name(context_name);
        let native = imp::NativePmLog::try_load(&name, candidates);
        Self {
            context_name: name,
            mirror_stderr: false,
            native,
        }
    }

    pub fn context_name(&self) -> &str {
        &self.context_name
    }

    pub const fn is_native_active(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.native.is_some()
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    pub fn log(&self, level: LogLevel, target: &str, message: &str) {
        let mut emitted_native = false;
        #[cfg(target_os = "linux")]
        if let Some(ref native) = self.native {
            emitted_native = native.emit(level, target, message);
        }

        if !emitted_native || self.mirror_stderr {
            let level_tag = match level {
                LogLevel::Debug => "DEBUG",
                LogLevel::Info => "INFO",
                LogLevel::Warn => "WARN",
                LogLevel::Error => "ERROR",
            };
            eprintln!(
                "[{}][{}][{}] {}",
                self.context_name, level_tag, target, message
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pmlog_levels_and_msgids_match_webos_abi_rules() {
        assert_eq!(to_pmlog_level(LogLevel::Error), 3);
        assert_eq!(to_pmlog_level(LogLevel::Warn), 4);
        assert_eq!(to_pmlog_level(LogLevel::Info), 6);
        assert_eq!(to_pmlog_level(LogLevel::Debug), 7);

        assert_eq!(pmlog_msgid(LogLevel::Debug), None);
        assert_eq!(pmlog_msgid(LogLevel::Info), Some("BEROE_INFO"));
        assert_eq!(pmlog_msgid(LogLevel::Warn), Some("BEROE_WARN"));
        assert_eq!(pmlog_msgid(LogLevel::Error), Some("BEROE_ERR"));
    }

    #[test]
    fn kv_json_escapes_quotes_and_strips_nul_bytes() {
        let kv = format_pmlog_kv_json("ndl\"player\0core");
        let parsed: serde_json::Value = serde_json::from_str(&kv).expect("valid kv json");
        assert_eq!(parsed["target"], "ndl\"player core");
        assert_eq!(sanitize_pmlog_context_name("beroe\0 ctx"), "beroe__ctx");
        assert_eq!(sanitize_pmlog_context_name("   "), "beroe");
    }

    #[test]
    fn fallback_logger_handles_missing_pmloglib() {
        let logger = PmLogLogger::new("beroe-test");
        logger.log(LogLevel::Info, "unit_test", "structured fallback check");
        logger.log(LogLevel::Debug, "unit_test", "debug fallback check");
    }
}
