use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use beroe_backend::PlatformServices;
use beroe_models::{
    AuthSession, SavedAccountsState, ServerEndpoint, UserSettings, DEFAULT_IMAGE_CACHE_MAX_BYTES,
    DEFAULT_TEXTURE_CACHE_MAX_BYTES,
};
use serde::de::DeserializeOwned;
use serde::Serialize;

pub const SERVERS_FILE_NAME: &str = "servers.json";
pub const SETTINGS_FILE_NAME: &str = "settings.json";

const MIN_ALLOWED_BITRATE_BPS: u64 = 256_000;
const MIN_IMAGE_CACHE_MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_IMAGE_CACHE_MAX_BYTES: usize = 256 * 1024 * 1024;
const MIN_TEXTURE_CACHE_MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_TEXTURE_CACHE_MAX_BYTES: usize = 512 * 1024 * 1024;

static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(1);

pub type StoreResult<T> = Result<T, StoreError>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreError {
    Io {
        path: PathBuf,
        operation: &'static str,
        message: String,
    },
    Json {
        path: PathBuf,
        operation: &'static str,
        message: String,
    },
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io {
                path,
                operation,
                message,
            } => write!(f, "{operation} '{}': {message}", path.display()),
            Self::Json {
                path,
                operation,
                message,
            } => write!(f, "{operation} json '{}': {message}", path.display()),
        }
    }
}

impl std::error::Error for StoreError {}

pub fn generate_device_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[derive(Clone, Debug)]
pub struct ConfigStore {
    config_dir: PathBuf,
    default_settings: UserSettings,
}

impl ConfigStore {
    pub fn new(config_dir: impl Into<PathBuf>) -> Self {
        Self {
            config_dir: config_dir.into(),
            default_settings: UserSettings::default_tv(),
        }
    }

    pub fn with_default_settings(
        config_dir: impl Into<PathBuf>,
        default_settings: UserSettings,
    ) -> Self {
        Self {
            config_dir: config_dir.into(),
            default_settings: sanitize_settings(default_settings),
        }
    }

    pub fn from_platform(platform: &dyn PlatformServices) -> Self {
        let defaults = if platform.is_low_memory_device() {
            UserSettings::default_tv()
        } else {
            UserSettings::default_desktop()
        };
        Self::with_default_settings(platform.config_dir(), defaults)
    }

    #[inline]
    pub fn config_dir(&self) -> &Path {
        &self.config_dir
    }

    #[inline]
    pub fn servers_path(&self) -> PathBuf {
        self.config_dir.join(SERVERS_FILE_NAME)
    }

    #[inline]
    pub fn settings_path(&self) -> PathBuf {
        self.config_dir.join(SETTINGS_FILE_NAME)
    }

    /// Loads `servers.json`, generating and persisting a stable `device_id` on first run.
    pub fn load_accounts(&self) -> StoreResult<SavedAccountsState> {
        let path = self.servers_path();
        match read_optional_json::<SavedAccountsState>(&path)? {
            Some(mut state) => {
                if state.device_id.trim().is_empty() {
                    state.device_id = generate_device_id();
                    self.save_accounts(&state)?;
                }
                Ok(state)
            }
            None => {
                let initial = SavedAccountsState {
                    device_id: generate_device_id(),
                    ..SavedAccountsState::default()
                };
                self.save_accounts(&initial)?;
                Ok(initial)
            }
        }
    }

    pub fn save_accounts(&self, state: &SavedAccountsState) -> StoreResult<()> {
        let path = self.servers_path();
        if state.device_id.trim().is_empty() {
            let mut patched = state.clone();
            patched.device_id = generate_device_id();
            atomic_write_json(&path, &patched, true)
        } else {
            atomic_write_json(&path, state, true)
        }
    }

    pub fn device_id(&self) -> StoreResult<String> {
        Ok(self.load_accounts()?.device_id)
    }

    pub fn upsert_server(&self, server: ServerEndpoint) -> StoreResult<SavedAccountsState> {
        let mut state = self.load_accounts()?;
        let preferred_id = server
            .id
            .clone()
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| server.base_url.clone());
        state.upsert_server(server);
        if state.active_server_id.is_none() {
            state.active_server_id = Some(preferred_id);
        }
        self.save_accounts(&state)?;
        Ok(state)
    }

    pub fn remove_server(&self, server_id_or_url: &str) -> StoreResult<SavedAccountsState> {
        let mut state = self.load_accounts()?;
        let target = server_id_or_url.trim();
        let target_url = target.trim_end_matches('/');

        let mut removed_urls = Vec::new();
        let mut removed_ids = Vec::new();
        state.servers.retain(|srv| {
            let matches = srv.id.as_deref() == Some(target)
                || srv
                    .base_url
                    .trim_end_matches('/')
                    .eq_ignore_ascii_case(target_url);
            if matches {
                removed_urls.push(srv.base_url.clone());
                if let Some(id) = srv.id.clone() {
                    removed_ids.push(id);
                }
            }
            !matches
        });

        state.sessions.retain(|sess| {
            let matches_direct = sess.server_id == target || sess.server_url == target;
            let matches_removed = removed_ids.iter().any(|id| id == &sess.server_id)
                || removed_urls.iter().any(|url| url == &sess.server_url);
            !(matches_direct || matches_removed)
        });

        let active_was_removed = state.active_server_id.as_deref().is_some_and(|active| {
            active == target
                || removed_ids.iter().any(|id| id == active)
                || removed_urls.iter().any(|url| url == active)
        });

        if active_was_removed {
            state.active_server_id = state.servers.first().map(|s| {
                s.id.clone()
                    .filter(|id| !id.is_empty())
                    .unwrap_or_else(|| s.base_url.clone())
            });
            state.active_user_id = state.active_server_id.as_deref().and_then(|srv_key| {
                state
                    .sessions_for_server(srv_key)
                    .first()
                    .map(|sess| sess.user_id.clone())
            });
        }

        self.save_accounts(&state)?;
        Ok(state)
    }

    pub fn save_session(&self, mut session: AuthSession) -> StoreResult<SavedAccountsState> {
        let mut state = self.load_accounts()?;
        if session.device_id.trim().is_empty() {
            session.device_id = state.device_id.clone();
        }
        if session.last_used_unix_ms.is_none() {
            session.last_used_unix_ms = Some(now_unix_ms());
        }
        state.upsert_session(session);
        self.save_accounts(&state)?;
        Ok(state)
    }

    pub fn remove_session(
        &self,
        server_id_or_url: &str,
        user_id: &str,
    ) -> StoreResult<SavedAccountsState> {
        let mut state = self.load_accounts()?;
        state.remove_session(server_id_or_url, user_id);
        self.save_accounts(&state)?;
        Ok(state)
    }

    pub fn set_active_server(&self, server_id_or_url: &str) -> StoreResult<SavedAccountsState> {
        let mut state = self.load_accounts()?;
        let target = server_id_or_url.trim();
        state.active_server_id = Some(target.to_string());
        state.active_user_id = state
            .sessions_for_server(target)
            .first()
            .map(|s| s.user_id.clone());
        self.save_accounts(&state)?;
        Ok(state)
    }

    pub fn set_active_session(
        &self,
        server_id_or_url: &str,
        user_id: &str,
    ) -> StoreResult<SavedAccountsState> {
        let mut state = self.load_accounts()?;
        state.active_server_id = Some(server_id_or_url.trim().to_string());
        state.active_user_id = Some(user_id.trim().to_string());
        self.save_accounts(&state)?;
        Ok(state)
    }

    pub fn load_settings(&self) -> StoreResult<UserSettings> {
        match read_optional_json::<UserSettings>(&self.settings_path())? {
            Some(loaded) => Ok(sanitize_settings(loaded)),
            None => Ok(self.default_settings.clone()),
        }
    }

    pub fn save_settings(&self, settings: &UserSettings) -> StoreResult<()> {
        let sanitized = sanitize_settings(settings.clone());
        atomic_write_json(&self.settings_path(), &sanitized, false)
    }

    pub fn update_settings<F>(&self, mutate: F) -> StoreResult<UserSettings>
    where
        F: FnOnce(&mut UserSettings),
    {
        let mut current = self.load_settings()?;
        mutate(&mut current);
        let sanitized = sanitize_settings(current);
        atomic_write_json(&self.settings_path(), &sanitized, false)?;
        Ok(sanitized)
    }
}

fn sanitize_settings(mut settings: UserSettings) -> UserSettings {
    if settings.max_bitrate_bps > 0 && settings.max_bitrate_bps < MIN_ALLOWED_BITRATE_BPS {
        settings.max_bitrate_bps = MIN_ALLOWED_BITRATE_BPS;
    }
    if settings.skip_forward_seconds == 0 {
        settings.skip_forward_seconds = 30;
    }
    if settings.skip_back_seconds == 0 {
        settings.skip_back_seconds = 10;
    }
    if !settings.subtitle_appearance.font_scale.is_finite()
        || settings.subtitle_appearance.font_scale <= 0.2
    {
        settings.subtitle_appearance.font_scale = 1.0;
    } else {
        settings.subtitle_appearance.font_scale =
            settings.subtitle_appearance.font_scale.clamp(0.5, 3.0);
    }
    if !settings.subtitle_appearance.background_opacity.is_finite() {
        settings.subtitle_appearance.background_opacity = 0.0;
    } else {
        settings.subtitle_appearance.background_opacity = settings
            .subtitle_appearance
            .background_opacity
            .clamp(0.0, 1.0);
    }
    if settings.image_cache_max_bytes == 0 {
        settings.image_cache_max_bytes = DEFAULT_IMAGE_CACHE_MAX_BYTES;
    } else {
        settings.image_cache_max_bytes = settings
            .image_cache_max_bytes
            .clamp(MIN_IMAGE_CACHE_MAX_BYTES, MAX_IMAGE_CACHE_MAX_BYTES);
    }
    if settings.texture_cache_max_bytes == 0 {
        settings.texture_cache_max_bytes = DEFAULT_TEXTURE_CACHE_MAX_BYTES;
    } else {
        settings.texture_cache_max_bytes = settings
            .texture_cache_max_bytes
            .clamp(MIN_TEXTURE_CACHE_MAX_BYTES, MAX_TEXTURE_CACHE_MAX_BYTES);
    }
    settings
}

pub fn read_optional_json<T: DeserializeOwned>(path: &Path) -> StoreResult<Option<T>> {
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(StoreError::Io {
                path: path.to_path_buf(),
                operation: "read",
                message: err.to_string(),
            })
        }
    };

    let parsed = serde_json::from_slice(&bytes).map_err(|err| StoreError::Json {
        path: path.to_path_buf(),
        operation: "deserialize",
        message: err.to_string(),
    })?;
    Ok(Some(parsed))
}

/// Atomically writes pretty-printed JSON (`0600` on Unix when `restrict_permissions` is true).
pub fn atomic_write_json<T: Serialize>(
    path: &Path,
    value: &T,
    restrict_permissions: bool,
) -> StoreResult<()> {
    let mut payload = serde_json::to_vec_pretty(value).map_err(|err| StoreError::Json {
        path: path.to_path_buf(),
        operation: "serialize",
        message: err.to_string(),
    })?;
    payload.push(b'\n');

    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    fs::create_dir_all(parent).map_err(|err| StoreError::Io {
        path: parent.to_path_buf(),
        operation: "mkdir",
        message: err.to_string(),
    })?;

    let base_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config.json");
    let pid = std::process::id();
    let seq = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{base_name}.tmp.{pid}.{seq}"));

    if let Err(err) = write_and_sync_temp_file(&tmp_path, &payload, restrict_permissions) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(StoreError::Io {
            path: path.to_path_buf(),
            operation: "rename",
            message: err.to_string(),
        });
    }

    sync_parent_dir_best_effort(parent);
    Ok(())
}

fn write_and_sync_temp_file(
    tmp_path: &Path,
    payload: &[u8],
    restrict_permissions: bool,
) -> StoreResult<()> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);

    // Apply 0600 at open(2) before writing session tokens to disk.
    #[cfg(unix)]
    if restrict_permissions {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }

    let mut file = opts.open(tmp_path).map_err(|err| StoreError::Io {
        path: tmp_path.to_path_buf(),
        operation: "open_temp",
        message: err.to_string(),
    })?;

    #[cfg(unix)]
    if restrict_permissions {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|err| StoreError::Io {
                path: tmp_path.to_path_buf(),
                operation: "chmod",
                message: err.to_string(),
            })?;
    }

    #[cfg(not(unix))]
    let _ = restrict_permissions;

    file.write_all(payload).map_err(|err| StoreError::Io {
        path: tmp_path.to_path_buf(),
        operation: "write",
        message: err.to_string(),
    })?;

    file.sync_all().map_err(|err| StoreError::Io {
        path: tmp_path.to_path_buf(),
        operation: "sync",
        message: err.to_string(),
    })?;

    Ok(())
}

fn sync_parent_dir_best_effort(parent: &Path) {
    #[cfg(unix)]
    if let Ok(dir_file) = File::open(parent) {
        let _ = dir_file.sync_all();
    }
    #[cfg(not(unix))]
    let _ = parent;
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use beroe_models::{BurnSubtitlesMode, DEFAULT_TV_MAX_BITRATE_BPS};

    use super::*;

    fn unique_test_dir(label: &str) -> PathBuf {
        let seq = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "beroe-core-store-test-{label}-{}-{seq}",
            std::process::id()
        ))
    }

    #[test]
    fn accounts_roundtrip_persists_servers_tokens_and_stable_device_id() {
        let dir = unique_test_dir("accounts");
        let store = ConfigStore::new(&dir);

        let initial = store.load_accounts().unwrap();
        assert_eq!(initial.device_id.len(), 36);
        let first_device_id = initial.device_id.clone();

        let mut ep = ServerEndpoint::new("Theater", "https://media.example.com/jellyfin/");
        ep.id = Some("srv-101".to_string());
        store.upsert_server(ep).unwrap();

        let session = AuthSession {
            server_id: "srv-101".to_string(),
            server_url: "https://media.example.com/jellyfin".to_string(),
            server_name: "Theater".to_string(),
            user_id: "usr-42".to_string(),
            username: "alice".to_string(),
            access_token: "token-secret-xyz".to_string(),
            device_id: String::new(),
            primary_image_tag: Some("avatar-1".to_string()),
            last_used_unix_ms: None,
        };
        let saved = store.save_session(session).unwrap();
        assert_eq!(saved.device_id, first_device_id);
        assert_eq!(
            saved.active_session().map(|s| s.access_token.as_str()),
            Some("token-secret-xyz")
        );
        assert_eq!(
            saved.active_session().map(|s| s.device_id.as_str()),
            Some(first_device_id.as_str())
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let meta = fs::metadata(store.servers_path()).unwrap();
            assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        }

        let reloaded = ConfigStore::new(&dir).load_accounts().unwrap();
        assert_eq!(reloaded.device_id, first_device_id);
        assert_eq!(reloaded.servers.len(), 1);
        assert_eq!(reloaded.sessions.len(), 1);

        let after_remove = store.remove_server("srv-101").unwrap();
        assert!(after_remove.servers.is_empty());
        assert!(after_remove.sessions.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn user_settings_roundtrip_preserves_burn_mode_bitrate_fmp4_and_backdrops() {
        let dir = unique_test_dir("settings");
        let store = ConfigStore::new(&dir);

        let defaults = store.load_settings().unwrap();
        assert_eq!(
            defaults.burn_subtitles,
            BurnSubtitlesMode::AllComplexFormats
        );
        assert_eq!(defaults.max_bitrate_bps, DEFAULT_TV_MAX_BITRATE_BPS);
        assert!(defaults.prefer_fmp4_hls);
        assert!(!defaults.enable_backdrops);

        let updated = store
            .update_settings(|s| {
                s.burn_subtitles = BurnSubtitlesMode::OnlyImageFormats;
                s.max_bitrate_bps = 45_000_000;
                s.prefer_fmp4_hls = false;
                s.enable_backdrops = true;
            })
            .unwrap();

        assert_eq!(updated.burn_subtitles, BurnSubtitlesMode::OnlyImageFormats);
        assert_eq!(updated.max_bitrate_bps, 45_000_000);
        assert!(!updated.prefer_fmp4_hls);
        assert!(updated.enable_backdrops);

        let reloaded = ConfigStore::new(&dir).load_settings().unwrap();
        assert_eq!(reloaded, updated);

        let clamped = store
            .update_settings(|s| {
                s.image_cache_max_bytes = 512;
                s.texture_cache_max_bytes = usize::MAX;
            })
            .unwrap();
        assert_eq!(clamped.image_cache_max_bytes, MIN_IMAGE_CACHE_MAX_BYTES);
        assert_eq!(clamped.texture_cache_max_bytes, MAX_TEXTURE_CACHE_MAX_BYTES);

        let zeroed = store
            .update_settings(|s| {
                s.image_cache_max_bytes = 0;
                s.texture_cache_max_bytes = 0;
            })
            .unwrap();
        assert_eq!(zeroed.image_cache_max_bytes, DEFAULT_IMAGE_CACHE_MAX_BYTES);
        assert_eq!(
            zeroed.texture_cache_max_bytes,
            DEFAULT_TEXTURE_CACHE_MAX_BYTES
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
