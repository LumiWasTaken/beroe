use std::path::PathBuf;

use crate::capabilities::{AudioCapabilities, CodecCapabilities};
use crate::error::BackendResult;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

pub trait PlatformServices: Send + Sync {
    fn config_dir(&self) -> PathBuf;
    fn cache_dir(&self) -> PathBuf;
    fn device_name(&self) -> &str;

    fn client_name(&self) -> &str {
        "Beroe"
    }

    fn app_version(&self) -> &str {
        env!("CARGO_PKG_VERSION")
    }

    fn is_low_memory_device(&self) -> bool {
        false
    }

    fn audio_capabilities(&self) -> AudioCapabilities;
    fn codec_capabilities(&self) -> CodecCapabilities;
    fn log(&self, level: LogLevel, target: &str, message: &str);

    /// Returns `true` if the host opened a native OSK; `false` if the UI must render its own.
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
