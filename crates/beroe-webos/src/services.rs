use std::path::{Path, PathBuf};
use std::sync::RwLock;

use beroe_backend::{
    AudioCapabilities, BackendResult, CodecCapabilities, LogLevel, PlatformServices,
};

use crate::app_id::{resolve_webos_app_id_or, DEFAULT_WEBOS_APP_ID};
use crate::luna::LunaArcProbe;
use crate::pmlog::{PmLogLogger, DEFAULT_PMLOG_CONTEXT_NAME};

#[derive(Debug)]
pub struct WebOsPlatformServices {
    app_id: String,
    device_name: String,
    config_dir: PathBuf,
    cache_dir: PathBuf,
    logger: PmLogLogger,
    arc_probe: LunaArcProbe,
    audio_caps: RwLock<AudioCapabilities>,
    codec_caps: RwLock<CodecCapabilities>,
}

impl Default for WebOsPlatformServices {
    fn default() -> Self {
        Self::new(DEFAULT_WEBOS_APP_ID)
    }
}

impl WebOsPlatformServices {
    pub fn new(preferred_app_id: &str) -> Self {
        let app_id = resolve_webos_app_id_or(preferred_app_id);
        let logger = PmLogLogger::new(DEFAULT_PMLOG_CONTEXT_NAME);
        let arc_probe = LunaArcProbe::new(&app_id);
        let initial_audio = arc_probe.probe_audio_capabilities();
        let (config_dir, cache_dir) = resolve_storage_dirs(&app_id);
        let device_name = detect_webos_device_name();

        logger.log(
            LogLevel::Info,
            "platform",
            &format!(
                "webos services ready (app_id={}, output={:?}, max_channels={}, earc={})",
                app_id,
                initial_audio.output_kind,
                initial_audio.max_channels,
                initial_audio.earc_active
            ),
        );

        Self {
            app_id,
            device_name,
            config_dir,
            cache_dir,
            logger,
            arc_probe,
            audio_caps: RwLock::new(initial_audio),
            codec_caps: RwLock::new(CodecCapabilities::webos_tv()),
        }
    }

    pub fn app_id(&self) -> &str {
        &self.app_id
    }

    pub const fn logger(&self) -> &PmLogLogger {
        &self.logger
    }

    pub fn refresh_audio_capabilities(&self) -> AudioCapabilities {
        let updated = self.arc_probe.probe_audio_capabilities();
        if let Ok(mut guard) = self.audio_caps.write() {
            *guard = updated.clone();
        }
        updated
    }

    pub fn disable_av1_direct_play(&self) {
        if let Ok(mut guard) = self.codec_caps.write() {
            *guard = guard.without_av1();
        }
        self.logger.log(
            LogLevel::Warn,
            "codec",
            "av1 direct play disabled for session; falling back to server transcode",
        );
    }
}

impl PlatformServices for WebOsPlatformServices {
    fn config_dir(&self) -> PathBuf {
        let _ = std::fs::create_dir_all(&self.config_dir);
        self.config_dir.clone()
    }

    fn cache_dir(&self) -> PathBuf {
        let _ = std::fs::create_dir_all(&self.cache_dir);
        self.cache_dir.clone()
    }

    fn device_name(&self) -> &str {
        &self.device_name
    }

    fn is_low_memory_device(&self) -> bool {
        true
    }

    fn audio_capabilities(&self) -> AudioCapabilities {
        self.audio_caps
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| AudioCapabilities::webos_tv_speaker())
    }

    fn codec_capabilities(&self) -> CodecCapabilities {
        self.codec_caps
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| CodecCapabilities::webos_tv())
    }

    fn log(&self, level: LogLevel, target: &str, message: &str) {
        self.logger.log(level, target, message);
    }

    fn request_native_osk(
        &self,
        _initial_text: &str,
        _hint: &str,
        _secret: bool,
    ) -> BackendResult<bool> {
        Ok(false)
    }

    fn dismiss_native_osk(&self) -> BackendResult<()> {
        Ok(())
    }
}

fn is_writable_or_creatable(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(".beroe-write-probe");
    match std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn resolve_storage_dirs(app_id: &str) -> (PathBuf, PathBuf) {
    if let Ok(explicit_cfg) = std::env::var("BEROE_CONFIG_DIR") {
        let cfg = PathBuf::from(explicit_cfg);
        let cache = std::env::var("BEROE_CACHE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| cfg.join("cache"));
        return (cfg, cache);
    }

    let mut candidates = Vec::with_capacity(4);
    if let Ok(home) = std::env::var("HOME") {
        let home_path = PathBuf::from(&home);
        if home.contains("/usr/palm/applications/") {
            candidates.push((home_path.join("config"), home_path.join("cache")));
        }
    }
    for root in [
        "/media/developer/apps/usr/palm/applications",
        "/media/cryptofs/apps/usr/palm/applications",
    ] {
        let app_dir = Path::new(root).join(app_id);
        if app_dir.is_dir() {
            candidates.push((app_dir.join("config"), app_dir.join("cache")));
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let home_path = PathBuf::from(home);
        let cfg_base = std::env::var("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| home_path.join(".config"));
        let cache_base = std::env::var("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| home_path.join(".cache"));
        candidates.push((cfg_base.join("beroe"), cache_base.join("beroe")));
    }

    for (cfg, cache) in candidates {
        if is_writable_or_creatable(&cfg) && is_writable_or_creatable(&cache) {
            return (cfg, cache);
        }
    }

    let fallback = std::env::temp_dir().join(format!("beroe-{app_id}"));
    (fallback.join("config"), fallback.join("cache"))
}

fn detect_webos_device_name() -> String {
    if let Ok(override_name) = std::env::var("BEROE_DEVICE_NAME") {
        let trimmed = override_name.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }

    for path in ["/etc/nyx/os_info.json", "/var/run/nyx/os_info.json"] {
        if let Ok(raw) = std::fs::read_to_string(path) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(ver) = val
                    .get("webos_release")
                    .or_else(|| val.get("webos_manufacturing_version"))
                    .and_then(|v| v.as_str())
                {
                    let trimmed = ver.trim();
                    if !trimmed.is_empty() {
                        return format!("LG webOS TV ({trimmed})");
                    }
                }
            }
        }
    }

    "LG webOS TV".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webos_platform_services_enforces_low_memory_and_av1_fallback() {
        let services = WebOsPlatformServices::new("org.beroe.app");
        assert_eq!(services.app_id(), "org.beroe.app");
        assert!(services.is_low_memory_device());

        let initial = services.codec_capabilities();
        assert!(initial.supports_av1);
        assert!(!initial.supports_native_complex_subtitles);

        services.disable_av1_direct_play();
        assert!(!services.codec_capabilities().supports_av1);

        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<WebOsPlatformServices>();
    }
}
