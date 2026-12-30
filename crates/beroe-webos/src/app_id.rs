// libNDL_media.so.1 resolves the app ID via HApp_GetCurrentAppID() -> getenv("APPID").
// SAM sets APPID on tile launch, whereas manual SSH launches omit it.

use std::path::Path;
use std::sync::{Mutex, OnceLock};

pub const DEFAULT_WEBOS_APP_ID: &str = "org.beroe.app";
pub const SDL_HINT_WEBOS_ACCESS_POLICY_KEYS_BACK: &str = "SDL_WEBOS_ACCESS_POLICY_KEYS_BACK";

fn env_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

pub fn resolve_webos_app_id() -> String {
    resolve_webos_app_id_or(DEFAULT_WEBOS_APP_ID)
}

pub fn resolve_webos_app_id_or(preferred_app_id: &str) -> String {
    let trimmed_pref = preferred_app_id.trim();
    if !trimmed_pref.is_empty() && trimmed_pref != DEFAULT_WEBOS_APP_ID {
        return trimmed_pref.to_string();
    }

    {
        let _guard = env_lock().lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(existing) = std::env::var("APPID") {
            let trimmed = existing.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }

    if let Some(from_manifest) = read_app_id_from_adjacent_appinfo() {
        return from_manifest;
    }

    if !trimmed_pref.is_empty() {
        trimmed_pref.to_string()
    } else {
        DEFAULT_WEBOS_APP_ID.to_string()
    }
}

/// Must be called while single-threaded before native libraries initialize.
pub fn ensure_webos_app_id_env(preferred_app_id: &str) -> String {
    let fallback = if preferred_app_id.trim().is_empty() {
        DEFAULT_WEBOS_APP_ID
    } else {
        preferred_app_id.trim()
    };

    let _guard = env_lock().lock().unwrap_or_else(|e| e.into_inner());
    if let Ok(existing) = std::env::var("APPID") {
        let trimmed = existing.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }

    std::env::set_var("APPID", fallback);
    fallback.to_string()
}

/// Must be called while single-threaded before native libraries initialize.
pub fn set_webos_app_id_env(app_id: &str) {
    let value = if app_id.trim().is_empty() {
        DEFAULT_WEBOS_APP_ID
    } else {
        app_id.trim()
    };
    let _guard = env_lock().lock().unwrap_or_else(|e| e.into_inner());
    std::env::set_var("APPID", value);
}

fn read_app_id_from_adjacent_appinfo() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let exe_dir = exe.parent()?;

    let candidates = [
        exe_dir.join("appinfo.json"),
        exe_dir
            .parent()
            .map(|p| p.join("appinfo.json"))
            .unwrap_or_default(),
    ];

    for candidate in candidates {
        if candidate.as_os_str().is_empty() || !Path::new(&candidate).is_file() {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&candidate) else {
            continue;
        };
        let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        if let Some(id) = parsed.get("id").and_then(|v| v.as_str()) {
            let trimmed = id.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_app_id_from_env_or_fallback() {
        {
            let _guard = env_lock().lock().unwrap_or_else(|e| e.into_inner());
            std::env::remove_var("APPID");
        }
        assert_eq!(
            resolve_webos_app_id_or("org.beroe.override"),
            "org.beroe.override"
        );

        let resolved = ensure_webos_app_id_env(DEFAULT_WEBOS_APP_ID);
        assert_eq!(resolved, "org.beroe.app");
        assert_eq!(resolve_webos_app_id(), "org.beroe.app");

        set_webos_app_id_env("org.beroe.custom");
        assert_eq!(
            ensure_webos_app_id_env(DEFAULT_WEBOS_APP_ID),
            "org.beroe.custom"
        );
        assert_eq!(resolve_webos_app_id(), "org.beroe.custom");

        set_webos_app_id_env(DEFAULT_WEBOS_APP_ID);
    }
}
