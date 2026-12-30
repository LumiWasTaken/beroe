use serde::{Deserialize, Serialize};

use crate::serde_helpers::{deserialize_non_negative_opt_u64, null_to_default};

// Sorted lowercase Jellyfin controller prefixes; keep sorted for binary_search.
const KNOWN_JELLYFIN_ROUTE_PREFIXES: &[&str] = &[
    "artists",
    "audio",
    "auth",
    "branding",
    "channels",
    "collections",
    "devices",
    "displaypreferences",
    "genres",
    "items",
    "library",
    "livetv",
    "localization",
    "lyrics",
    "mediasegments",
    "movies",
    "persons",
    "playback",
    "playlists",
    "providers",
    "quickconnect",
    "scheduledtasks",
    "search",
    "sessions",
    "shows",
    "socket",
    "studios",
    "system",
    "trickplay",
    "users",
    "userviews",
    "videos",
    "web",
];

fn normalize_base_url_str(raw: &str) -> String {
    let trimmed = raw.trim();
    let without_fragment = trimmed.split('#').next().unwrap_or("");
    let without_query = without_fragment.split('?').next().unwrap_or("");
    without_query.trim_end_matches('/').to_string()
}

fn extract_base_subpath(clean_base: &str) -> &str {
    let after_scheme = match clean_base.find("://") {
        Some(idx) => &clean_base[idx + 3..],
        None => clean_base,
    };
    match after_scheme.find('/') {
        Some(slash_idx) => &after_scheme[slash_idx..],
        None => "",
    }
}

fn is_known_route_segment(segment: &str) -> bool {
    let lower = segment.to_ascii_lowercase();
    KNOWN_JELLYFIN_ROUTE_PREFIXES
        .binary_search(&lower.as_str())
        .is_ok()
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerEndpoint {
    #[serde(default, alias = "Id")]
    pub id: Option<String>,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        alias = "Name",
        alias = "ServerName"
    )]
    pub name: String,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        alias = "Address",
        alias = "Url"
    )]
    pub base_url: String,
    #[serde(default, alias = "LocalAddress")]
    pub local_address: Option<String>,
    #[serde(default, alias = "Version")]
    pub version: Option<String>,
    #[serde(default, alias = "StartupWizardCompleted")]
    pub startup_wizard_completed: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_non_negative_opt_u64")]
    pub last_connected_unix_ms: Option<u64>,
}

impl ServerEndpoint {
    pub fn new(name: impl Into<String>, base_url: impl Into<String>) -> Self {
        let raw_url = base_url.into();
        Self {
            id: None,
            name: name.into(),
            base_url: normalize_base_url_str(&raw_url),
            local_address: None,
            version: None,
            startup_wizard_completed: None,
            last_connected_unix_ms: None,
        }
    }

    pub fn endpoint_url(&self, path: &str) -> String {
        let base = normalize_base_url_str(&self.base_url);
        let trimmed = path.trim();
        if trimmed.is_empty() {
            return base;
        }

        if (trimmed.len() >= 7 && trimmed[..7].eq_ignore_ascii_case("http://"))
            || (trimmed.len() >= 8 && trimmed[..8].eq_ignore_ascii_case("https://"))
        {
            return trimmed.to_string();
        }

        if trimmed.starts_with('?') || trimmed.starts_with('#') {
            return format!("{base}{trimmed}");
        }

        let base_subpath = extract_base_subpath(&base);
        let sub_no_slash = base_subpath.trim_start_matches('/');
        let mut rel = trimmed.trim_start_matches('/');

        if !sub_no_slash.is_empty() && rel.len() >= sub_no_slash.len() {
            let candidate_prefix = &rel[..sub_no_slash.len()];
            let remainder = &rel[sub_no_slash.len()..];
            let boundary_ok = remainder.is_empty()
                || remainder.starts_with('/')
                || remainder.starts_with('?')
                || remainder.starts_with('#');

            if boundary_ok && candidate_prefix.eq_ignore_ascii_case(sub_no_slash) {
                let sub_collides_with_api =
                    !sub_no_slash.contains('/') && is_known_route_segment(sub_no_slash);
                let next_segment = remainder
                    .trim_start_matches('/')
                    .split(['/', '?', '#'])
                    .next()
                    .unwrap_or("");
                let should_strip = if sub_collides_with_api {
                    remainder.is_empty() || is_known_route_segment(next_segment)
                } else {
                    true
                };

                if should_strip {
                    if remainder.starts_with('?') || remainder.starts_with('#') {
                        return format!("{base}{remainder}");
                    }
                    rel = remainder.trim_start_matches('/');
                }
            }
        }

        if rel.is_empty() {
            base
        } else {
            format!("{base}/{rel}")
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredServer {
    #[serde(default, deserialize_with = "null_to_default", alias = "Id")]
    pub id: String,
    #[serde(default, deserialize_with = "null_to_default", alias = "Name")]
    pub name: String,
    #[serde(default, deserialize_with = "null_to_default", alias = "Address")]
    pub address: String,
    #[serde(default, alias = "EndpointAddress")]
    pub endpoint_address: Option<String>,
    #[serde(default, alias = "Version")]
    pub version: Option<String>,
}

impl DiscoveredServer {
    pub fn to_endpoint(&self) -> ServerEndpoint {
        let mut endpoint = ServerEndpoint::new(self.name.clone(), self.address.clone());
        endpoint.id = (!self.id.trim().is_empty()).then(|| self.id.clone());
        endpoint.version = self.version.clone();
        endpoint
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicServerInfo {
    #[serde(default, deserialize_with = "null_to_default", alias = "Id")]
    pub id: String,
    #[serde(default, deserialize_with = "null_to_default", alias = "ServerName")]
    pub server_name: String,
    #[serde(default, deserialize_with = "null_to_default", alias = "Version")]
    pub version: String,
    #[serde(default, alias = "ProductName")]
    pub product_name: Option<String>,
    #[serde(default, alias = "LocalAddress")]
    pub local_address: Option<String>,
    #[serde(default, alias = "StartupWizardCompleted")]
    pub startup_wizard_completed: Option<bool>,
}
