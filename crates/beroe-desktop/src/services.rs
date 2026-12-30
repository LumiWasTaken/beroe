use std::env;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use beroe_backend::{
    AudioCapabilities, BackendError, BackendResult, CodecCapabilities, LogLevel, PlatformServices,
};

const APP_DIR_NAME: &str = "beroe";

#[derive(Debug)]
pub struct DesktopPlatformServices {
    config_dir: PathBuf,
    cache_dir: PathBuf,
    device_name: String,
    min_log_level: LogLevel,
    av1_disabled: AtomicBool,
}

impl Default for DesktopPlatformServices {
    fn default() -> Self {
        Self::new()
    }
}

impl DesktopPlatformServices {
    pub fn new() -> Self {
        let config_dir = dirs::config_dir()
            .unwrap_or_else(|| fallback_base_dir(".config"))
            .join(APP_DIR_NAME);
        let cache_dir = dirs::cache_dir()
            .unwrap_or_else(|| fallback_base_dir(".cache"))
            .join(APP_DIR_NAME);

        Self {
            config_dir,
            cache_dir,
            device_name: detect_desktop_device_name(),
            min_log_level: detect_min_log_level(),
            av1_disabled: AtomicBool::new(false),
        }
    }

    pub fn with_paths(
        config_dir: PathBuf,
        cache_dir: PathBuf,
        device_name: impl Into<String>,
    ) -> Self {
        Self {
            config_dir,
            cache_dir,
            device_name: sanitize_device_label(&device_name.into()),
            min_log_level: detect_min_log_level(),
            av1_disabled: AtomicBool::new(false),
        }
    }

    pub fn ensure_directories(&self) -> BackendResult<()> {
        fs::create_dir_all(&self.config_dir).map_err(|err| BackendError::Io {
            message: format!("create config dir '{}': {err}", self.config_dir.display()),
        })?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.config_dir, fs::Permissions::from_mode(0o700));
        }

        fs::create_dir_all(&self.cache_dir).map_err(|err| BackendError::Io {
            message: format!("create cache dir '{}': {err}", self.cache_dir.display()),
        })?;

        Ok(())
    }

    pub fn set_av1_disabled(&self, disabled: bool) {
        self.av1_disabled.store(disabled, Ordering::Release);
    }

    pub fn set_min_log_level(&mut self, level: LogLevel) {
        self.min_log_level = level;
    }
}

impl PlatformServices for DesktopPlatformServices {
    fn config_dir(&self) -> PathBuf {
        self.config_dir.clone()
    }

    fn cache_dir(&self) -> PathBuf {
        self.cache_dir.clone()
    }

    fn device_name(&self) -> &str {
        &self.device_name
    }

    fn is_low_memory_device(&self) -> bool {
        false
    }

    fn audio_capabilities(&self) -> AudioCapabilities {
        AudioCapabilities::desktop_default()
    }

    fn codec_capabilities(&self) -> CodecCapabilities {
        let caps = CodecCapabilities::desktop_mpv();
        if self.av1_disabled.load(Ordering::Acquire) {
            caps.without_av1()
        } else {
            caps
        }
    }

    fn log(&self, level: LogLevel, target: &str, message: &str) {
        if level < self.min_log_level {
            return;
        }
        let tag = match level {
            LogLevel::Debug => "DEBUG",
            LogLevel::Info => "INFO",
            LogLevel::Warn => "WARN",
            LogLevel::Error => "ERROR",
        };
        let mut stderr = std::io::stderr().lock();
        let _ = writeln!(stderr, "[{tag}] [{target}] {message}");
    }
}

fn fallback_base_dir(subdir: &str) -> PathBuf {
    dirs::home_dir()
        .or_else(|| env::current_dir().ok())
        .unwrap_or_else(env::temp_dir)
        .join(subdir)
}

fn detect_desktop_device_name() -> String {
    let os_label = match env::consts::OS {
        "linux" => "Linux",
        "windows" => "Windows",
        "macos" => "macOS",
        other => other,
    };

    let raw_host = ["BEROE_DEVICE_NAME", "HOSTNAME", "COMPUTERNAME"]
        .into_iter()
        .find_map(|var| env::var(var).ok().filter(|s| !s.trim().is_empty()))
        .or_else(|| {
            fs::read_to_string("/etc/hostname")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });

    match raw_host {
        Some(host) => sanitize_device_label(&format!("{host} ({os_label})")),
        None => format!("Beroe Desktop ({os_label})"),
    }
}

fn sanitize_device_label(input: &str) -> String {
    let cleaned: String = input
        .chars()
        .filter(|c| !c.is_control() && *c != '"' && *c != '\\')
        .take(64)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "Beroe Desktop".to_string()
    } else {
        trimmed.to_string()
    }
}

fn detect_min_log_level() -> LogLevel {
    let raw = env::var("BEROE_LOG")
        .or_else(|_| env::var("RUST_LOG"))
        .unwrap_or_default()
        .to_ascii_lowercase();
    if raw.contains("debug") || raw.contains("trace") {
        LogLevel::Debug
    } else if raw.contains("warn") {
        LogLevel::Warn
    } else if raw.contains("error") {
        LogLevel::Error
    } else {
        LogLevel::Info
    }
}

#[cfg(test)]
mod tests {
    use beroe_backend::PlatformServices;

    use super::DesktopPlatformServices;

    #[test]
    fn desktop_services_resolve_non_empty_dirs_and_capabilities() {
        let services = DesktopPlatformServices::new();
        assert!(services.config_dir().ends_with("beroe"));
        assert!(services.cache_dir().ends_with("beroe"));
        assert!(!services.device_name().is_empty());
        assert!(!services.is_low_memory_device());
        assert!(
            services
                .codec_capabilities()
                .supports_native_complex_subtitles
        );
        assert!(services.codec_capabilities().supports_av1);
        assert!(!services.codec_capabilities().hdr.dolby_vision_profile5);

        services.set_av1_disabled(true);
        assert!(!services.codec_capabilities().supports_av1);
    }

    #[test]
    fn custom_paths_sanitize_control_and_quote_characters() {
        let tmp = std::env::temp_dir().join(format!(
            "beroe-desktop-services-test-{}",
            std::process::id()
        ));
        let services = DesktopPlatformServices::with_paths(
            tmp.join("cfg"),
            tmp.join("cache"),
            "Living \"HTPC\"\nBox",
        );
        assert_eq!(services.device_name(), "Living HTPCBox");
        services.ensure_directories().unwrap();
        assert!(services.config_dir().is_dir());
        assert!(services.cache_dir().is_dir());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
