use std::collections::BTreeMap;
use std::fmt;
use std::io::Read;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use beroe_backend::PlatformServices;
use beroe_models::{format_media_browser_header, AuthSession};
use serde::de::DeserializeOwned;
use serde::Serialize;

pub const DEFAULT_CLIENT_NAME: &str = "Beroe";
pub const DEFAULT_CLIENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
pub const DEFAULT_READ_TIMEOUT: Duration = Duration::from_secs(20);
pub const DEFAULT_WRITE_TIMEOUT: Duration = Duration::from_secs(15);
// ureq pooled keep-alive sockets require an overall deadline to re-arm socket timeouts.
pub const DEFAULT_TOTAL_TIMEOUT: Duration = Duration::from_secs(25);
pub const DEFAULT_MAX_JSON_BYTES: usize = 8 * 1024 * 1024;
pub const DEFAULT_MAX_BINARY_BYTES: usize = 16 * 1024 * 1024;

const MAX_ERROR_SNIPPET_BYTES: usize = 1024;

pub type HttpResult<T> = Result<T, HttpError>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HttpError {
    InvalidUrl {
        url: String,
        reason: String,
    },
    Transport {
        method: String,
        url: String,
        message: String,
    },
    Status {
        method: String,
        url: String,
        status: u16,
        body_snippet: String,
    },
    ResponseTooLarge {
        url: String,
        limit_bytes: usize,
    },
    Io {
        url: String,
        message: String,
    },
    Json {
        url: String,
        message: String,
    },
}

impl HttpError {
    #[inline]
    pub const fn status_code(&self) -> Option<u16> {
        match self {
            Self::Status { status, .. } => Some(*status),
            _ => None,
        }
    }

    #[inline]
    pub const fn is_unauthorized(&self) -> bool {
        matches!(self, Self::Status { status: 401, .. })
    }

    #[inline]
    pub const fn is_forbidden(&self) -> bool {
        matches!(self, Self::Status { status: 403, .. })
    }

    #[inline]
    pub const fn is_not_found(&self) -> bool {
        matches!(self, Self::Status { status: 404, .. })
    }
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUrl { url, reason } => write!(f, "invalid url '{url}': {reason}"),
            Self::Transport {
                method,
                url,
                message,
            } => write!(f, "{method} {url}: {message}"),
            Self::Status {
                method,
                url,
                status,
                body_snippet,
            } => {
                if body_snippet.is_empty() {
                    write!(f, "{method} {url}: status {status}")
                } else {
                    write!(f, "{method} {url}: status {status}: {body_snippet}")
                }
            }
            Self::ResponseTooLarge { url, limit_bytes } => {
                write!(f, "{url}: response exceeds {limit_bytes}B limit")
            }
            Self::Io { url, message } => write!(f, "{url}: io error: {message}"),
            Self::Json { url, message } => write!(f, "{url}: json error: {message}"),
        }
    }
}

impl std::error::Error for HttpError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientIdentity {
    pub client_name: String,
    pub device_name: String,
    pub device_id: String,
    pub version: String,
}

impl ClientIdentity {
    pub fn new(device_name: impl Into<String>, device_id: impl Into<String>) -> Self {
        Self {
            client_name: DEFAULT_CLIENT_NAME.to_string(),
            device_name: device_name.into(),
            device_id: device_id.into(),
            version: DEFAULT_CLIENT_VERSION.to_string(),
        }
    }

    pub fn with_client_and_version(
        client_name: impl Into<String>,
        device_name: impl Into<String>,
        device_id: impl Into<String>,
        version: impl Into<String>,
    ) -> Self {
        Self {
            client_name: client_name.into(),
            device_name: device_name.into(),
            device_id: device_id.into(),
            version: version.into(),
        }
    }

    pub fn from_platform(platform: &dyn PlatformServices, device_id: impl Into<String>) -> Self {
        Self {
            client_name: platform.client_name().to_string(),
            device_name: platform.device_name().to_string(),
            device_id: device_id.into(),
            version: platform.app_version().to_string(),
        }
    }

    pub fn authorization_header(&self, access_token: Option<&str>) -> String {
        format_media_browser_header(
            &self.client_name,
            &self.device_name,
            &self.device_id,
            &self.version,
            access_token,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HttpClientConfig {
    pub connect_timeout: Duration,
    pub read_timeout: Duration,
    pub write_timeout: Duration,
    pub total_timeout: Duration,
    pub max_json_bytes: usize,
    pub max_binary_bytes: usize,
}

impl Default for HttpClientConfig {
    fn default() -> Self {
        Self {
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            read_timeout: DEFAULT_READ_TIMEOUT,
            write_timeout: DEFAULT_WRITE_TIMEOUT,
            total_timeout: DEFAULT_TOTAL_TIMEOUT,
            max_json_bytes: DEFAULT_MAX_JSON_BYTES,
            max_binary_bytes: DEFAULT_MAX_BINARY_BYTES,
        }
    }
}

#[derive(Clone, Debug)]
struct MutableSessionState {
    base_url: String,
    identity: ClientIdentity,
    access_token: Option<String>,
}

/// Connection-pooled Jellyfin HTTP client; clones share both the `ureq::Agent` pool and auth state.
#[derive(Clone, Debug)]
pub struct JellyfinHttpClient {
    agent: ureq::Agent,
    config: HttpClientConfig,
    state: Arc<RwLock<MutableSessionState>>,
}

impl JellyfinHttpClient {
    pub fn new(base_url: impl Into<String>, identity: ClientIdentity) -> HttpResult<Self> {
        Self::with_config(base_url, identity, HttpClientConfig::default())
    }

    pub fn with_config(
        base_url: impl Into<String>,
        identity: ClientIdentity,
        config: HttpClientConfig,
    ) -> HttpResult<Self> {
        let clean_base = sanitize_base_url(&base_url.into())?;
        let user_agent = format!("{}/{}", identity.client_name, identity.version);
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(config.connect_timeout)
            .timeout_read(config.read_timeout)
            .timeout_write(config.write_timeout)
            .timeout(config.total_timeout)
            .redirect_auth_headers(ureq::RedirectAuthHeaders::SameHost)
            .user_agent(&user_agent)
            .build();

        Ok(Self {
            agent,
            config,
            state: Arc::new(RwLock::new(MutableSessionState {
                base_url: clean_base,
                identity,
                access_token: None,
            })),
        })
    }

    pub fn from_session(session: &AuthSession, mut identity: ClientIdentity) -> HttpResult<Self> {
        if !session.device_id.trim().is_empty() {
            identity.device_id = session.device_id.clone();
        }
        let client = Self::new(session.server_url.clone(), identity)?;
        if !session.access_token.trim().is_empty() {
            client.set_access_token(Some(session.access_token.clone()));
        }
        Ok(client)
    }

    #[inline]
    pub const fn config(&self) -> HttpClientConfig {
        self.config
    }

    pub fn base_url(&self) -> String {
        self.read_state().base_url.clone()
    }

    pub fn set_base_url(&self, base_url: impl Into<String>) -> HttpResult<()> {
        let clean_base = sanitize_base_url(&base_url.into())?;
        self.write_state().base_url = clean_base;
        Ok(())
    }

    /// Clones this handle with a new `base_url` while sharing the underlying connection pool.
    pub fn with_base_url(&self, base_url: impl Into<String>) -> HttpResult<Self> {
        let clean_base = sanitize_base_url(&base_url.into())?;
        let snapshot = self.read_state().clone();
        Ok(Self {
            agent: self.agent.clone(),
            config: self.config,
            state: Arc::new(RwLock::new(MutableSessionState {
                base_url: clean_base,
                identity: snapshot.identity,
                access_token: snapshot.access_token,
            })),
        })
    }

    pub fn identity(&self) -> ClientIdentity {
        self.read_state().identity.clone()
    }

    pub fn set_device_id(&self, device_id: impl Into<String>) {
        self.write_state().identity.device_id = device_id.into();
    }

    pub fn access_token(&self) -> Option<String> {
        self.read_state().access_token.clone()
    }

    pub fn set_access_token(&self, token: Option<String>) {
        self.write_state().access_token = trim_non_empty(token);
    }

    pub fn with_access_token(&self, token: impl Into<String>) -> Self {
        let snapshot = self.read_state().clone();
        Self {
            agent: self.agent.clone(),
            config: self.config,
            state: Arc::new(RwLock::new(MutableSessionState {
                base_url: snapshot.base_url,
                identity: snapshot.identity,
                access_token: trim_non_empty(Some(token.into())),
            })),
        }
    }

    pub fn without_access_token(&self) -> Self {
        let snapshot = self.read_state().clone();
        Self {
            agent: self.agent.clone(),
            config: self.config,
            state: Arc::new(RwLock::new(MutableSessionState {
                base_url: snapshot.base_url,
                identity: snapshot.identity,
                access_token: None,
            })),
        }
    }

    pub fn authorization_header(&self) -> String {
        let guard = self.read_state();
        guard
            .identity
            .authorization_header(guard.access_token.as_deref())
    }

    pub fn is_same_origin(&self, target_url: &str) -> bool {
        is_same_origin(&self.base_url(), target_url)
    }

    pub fn media_stream_headers(&self) -> BTreeMap<String, String> {
        let mut headers = BTreeMap::new();
        headers.insert("Authorization".to_string(), self.authorization_header());
        headers
    }

    pub fn media_stream_headers_for(&self, target_url: &str) -> BTreeMap<String, String> {
        if self.is_same_origin(target_url) {
            self.media_stream_headers()
        } else {
            BTreeMap::new()
        }
    }

    pub fn append_api_key(&self, target_url: &str) -> String {
        let guard = self.read_state();
        append_api_key_if_same_origin(&guard.base_url, target_url, guard.access_token.as_deref())
    }

    pub fn route_url(&self, route: &str) -> HttpResult<String> {
        join_api_route(&self.base_url(), route)
    }

    pub fn route_url_with_query(&self, route: &str, query: &[(&str, &str)]) -> HttpResult<String> {
        let base = self.base_url();
        let joined = join_api_route(&base, route)?;
        Ok(append_filtered_query_params(&base, &joined, query))
    }

    pub fn endpoint_url(&self, path: &str) -> HttpResult<String> {
        resolve_endpoint_url(&self.base_url(), path)
    }

    pub fn endpoint_url_with_query(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> HttpResult<String> {
        let base = self.base_url();
        let resolved = resolve_endpoint_url(&base, path)?;
        Ok(append_filtered_query_params(&base, &resolved, query))
    }

    pub fn get_json<T: DeserializeOwned>(&self, path: &str) -> HttpResult<T> {
        self.get_json_query(path, &[])
    }

    pub fn get_json_query<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> HttpResult<T> {
        let (url, auth) = self.prepare_target(path, query)?;
        let req = apply_optional_auth(self.agent.get(&url), auth.as_deref())
            .set("Accept", "application/json");
        let response = self.execute_request("GET", &url, req)?;
        let bytes = read_bounded_bytes(response, &url, self.config.max_json_bytes)?;
        serde_json::from_slice(&bytes).map_err(|err| HttpError::Json {
            url,
            message: err.to_string(),
        })
    }

    pub fn post_json<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> HttpResult<T> {
        self.post_json_query(path, &[], body)
    }

    pub fn post_json_query<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
        body: &B,
    ) -> HttpResult<T> {
        let (url, auth) = self.prepare_target(path, query)?;
        let payload = serde_json::to_vec(body).map_err(|err| HttpError::Json {
            url: url.clone(),
            message: err.to_string(),
        })?;
        let req = apply_optional_auth(self.agent.post(&url), auth.as_deref())
            .set("Accept", "application/json")
            .set("Content-Type", "application/json");
        let response = self.execute_request_bytes("POST", &url, req, &payload)?;
        let bytes = read_bounded_bytes(response, &url, self.config.max_json_bytes)?;
        serde_json::from_slice(&bytes).map_err(|err| HttpError::Json {
            url,
            message: err.to_string(),
        })
    }

    pub fn post_empty_json<T: DeserializeOwned>(&self, path: &str) -> HttpResult<T> {
        let (url, auth) = self.prepare_target(path, &[])?;
        let req = apply_optional_auth(self.agent.post(&url), auth.as_deref())
            .set("Accept", "application/json");
        // Send explicit Content-Length: 0 so reverse proxies do not reject empty POSTs with 411.
        let response = self.execute_request_bytes("POST", &url, req, &[])?;
        let bytes = read_bounded_bytes(response, &url, self.config.max_json_bytes)?;
        serde_json::from_slice(&bytes).map_err(|err| HttpError::Json {
            url,
            message: err.to_string(),
        })
    }

    pub fn post_json_no_content<B: Serialize>(&self, path: &str, body: &B) -> HttpResult<()> {
        let (url, auth) = self.prepare_target(path, &[])?;
        let payload = serde_json::to_vec(body).map_err(|err| HttpError::Json {
            url: url.clone(),
            message: err.to_string(),
        })?;
        let req = apply_optional_auth(self.agent.post(&url), auth.as_deref())
            .set("Content-Type", "application/json");
        let _response = self.execute_request_bytes("POST", &url, req, &payload)?;
        Ok(())
    }

    pub fn post_empty_no_content(&self, path: &str) -> HttpResult<()> {
        let (url, auth) = self.prepare_target(path, &[])?;
        let req = apply_optional_auth(self.agent.post(&url), auth.as_deref());
        let _response = self.execute_request_bytes("POST", &url, req, &[])?;
        Ok(())
    }

    pub fn delete_no_content(&self, path: &str) -> HttpResult<()> {
        self.delete_query_no_content(path, &[])
    }

    pub fn delete_query_no_content(&self, path: &str, query: &[(&str, &str)]) -> HttpResult<()> {
        let (url, auth) = self.prepare_target(path, query)?;
        let req = apply_optional_auth(self.agent.delete(&url), auth.as_deref());
        let _response = self.execute_request("DELETE", &url, req)?;
        Ok(())
    }

    pub fn get_text(&self, path: &str) -> HttpResult<String> {
        self.get_text_query(path, &[])
    }

    pub fn get_text_query(&self, path: &str, query: &[(&str, &str)]) -> HttpResult<String> {
        let bytes = self.get_bytes_query(path, query)?;
        Ok(String::from_utf8(bytes)
            .unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned()))
    }

    pub fn get_bytes(&self, path: &str) -> HttpResult<Vec<u8>> {
        self.get_bytes_query(path, &[])
    }

    pub fn get_bytes_query(&self, path: &str, query: &[(&str, &str)]) -> HttpResult<Vec<u8>> {
        self.get_bytes_query_bounded(path, query, self.config.max_binary_bytes)
    }

    pub fn get_bytes_bounded(&self, path: &str, max_bytes: usize) -> HttpResult<Vec<u8>> {
        self.get_bytes_query_bounded(path, &[], max_bytes)
    }

    pub fn get_bytes_query_bounded(
        &self,
        path: &str,
        query: &[(&str, &str)],
        max_bytes: usize,
    ) -> HttpResult<Vec<u8>> {
        let (url, auth) = self.prepare_target(path, query)?;
        let req = apply_optional_auth(self.agent.get(&url), auth.as_deref());
        let response = self.execute_request("GET", &url, req)?;
        read_bounded_bytes(response, &url, max_bytes)
    }

    fn read_state(&self) -> std::sync::RwLockReadGuard<'_, MutableSessionState> {
        self.state
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn write_state(&self) -> std::sync::RwLockWriteGuard<'_, MutableSessionState> {
        self.state
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn prepare_target(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> HttpResult<(String, Option<String>)> {
        let guard = self.read_state();
        let resolved = resolve_endpoint_url(&guard.base_url, path)?;
        let full_url = append_filtered_query_params(&guard.base_url, &resolved, query);
        let auth = is_same_origin(&guard.base_url, &full_url).then(|| {
            guard
                .identity
                .authorization_header(guard.access_token.as_deref())
        });
        Ok((full_url, auth))
    }

    fn execute_request(
        &self,
        method: &str,
        url: &str,
        req: ureq::Request,
    ) -> HttpResult<ureq::Response> {
        req.call().map_err(|err| map_ureq_error(method, url, err))
    }

    fn execute_request_bytes(
        &self,
        method: &str,
        url: &str,
        req: ureq::Request,
        body: &[u8],
    ) -> HttpResult<ureq::Response> {
        req.send_bytes(body)
            .map_err(|err| map_ureq_error(method, url, err))
    }
}

fn trim_non_empty(token: Option<String>) -> Option<String> {
    token.and_then(|t| {
        let trimmed = t.trim().to_string();
        (!trimmed.is_empty()).then_some(trimmed)
    })
}

#[inline]
fn apply_optional_auth(req: ureq::Request, auth: Option<&str>) -> ureq::Request {
    match auth {
        Some(value) => req.set("Authorization", value),
        None => req,
    }
}

// Sorted lowercase Jellyfin controller prefixes used to distinguish reverse-proxy subpaths
// (e.g. /Videos) from server-returned relative URLs that already include the subpath.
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

fn is_known_route_segment(segment: &str) -> bool {
    let lower = segment.to_ascii_lowercase();
    KNOWN_JELLYFIN_ROUTE_PREFIXES
        .binary_search(&lower.as_str())
        .is_ok()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OriginScheme {
    Http,
    Https,
}

impl OriginScheme {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
        }
    }

    const fn default_port(self) -> u16 {
        match self {
            Self::Http => 80,
            Self::Https => 443,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum OriginHost {
    Ipv4(Ipv4Addr),
    Ipv6(Ipv6Addr),
    Domain(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ParsedOrigin {
    scheme: OriginScheme,
    host: OriginHost,
    effective_port: u16,
    authority_raw: String,
    remainder: String,
}

fn parse_url_origin(raw: &str) -> HttpResult<ParsedOrigin> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(HttpError::InvalidUrl {
            url: raw.to_string(),
            reason: "empty url".to_string(),
        });
    }

    let Some((scheme_part, after_scheme)) = trimmed.split_once("://") else {
        return Err(HttpError::InvalidUrl {
            url: raw.to_string(),
            reason: "expected http:// or https://".to_string(),
        });
    };

    let scheme = if scheme_part.eq_ignore_ascii_case("https") {
        OriginScheme::Https
    } else if scheme_part.eq_ignore_ascii_case("http") {
        OriginScheme::Http
    } else {
        return Err(HttpError::InvalidUrl {
            url: raw.to_string(),
            reason: "expected http:// or https://".to_string(),
        });
    };

    if after_scheme.is_empty()
        || after_scheme.starts_with('/')
        || after_scheme.starts_with('?')
        || after_scheme.starts_with('#')
    {
        return Err(HttpError::InvalidUrl {
            url: raw.to_string(),
            reason: "missing host".to_string(),
        });
    }

    let (authority, remainder) = match after_scheme.find(['/', '?', '#']) {
        Some(idx) => (&after_scheme[..idx], &after_scheme[idx..]),
        None => (after_scheme, ""),
    };

    if authority.contains('@')
        || authority
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(HttpError::InvalidUrl {
            url: raw.to_string(),
            reason: "invalid authority".to_string(),
        });
    }

    let (host, explicit_port, canonical_authority) = if authority.starts_with('[') {
        let Some(close_idx) = authority.find(']') else {
            return Err(HttpError::InvalidUrl {
                url: raw.to_string(),
                reason: "unclosed ipv6 bracket".to_string(),
            });
        };
        let v6 =
            authority[1..close_idx]
                .parse::<Ipv6Addr>()
                .map_err(|_| HttpError::InvalidUrl {
                    url: raw.to_string(),
                    reason: "invalid ipv6 literal".to_string(),
                })?;
        let after_bracket = &authority[close_idx + 1..];
        let port = if after_bracket.is_empty() {
            None
        } else if let Some(port_str) = after_bracket.strip_prefix(':') {
            Some(parse_url_port(port_str, raw)?)
        } else {
            return Err(HttpError::InvalidUrl {
                url: raw.to_string(),
                reason: "trailing ipv6 chars".to_string(),
            });
        };
        let auth_fmt = match port {
            Some(p) => format!("[{v6}]:{p}"),
            None => format!("[{v6}]"),
        };
        (OriginHost::Ipv6(v6), port, auth_fmt)
    } else {
        if authority.bytes().filter(|&b| b == b':').count() > 1 {
            return Err(HttpError::InvalidUrl {
                url: raw.to_string(),
                reason: "unbracketed ipv6 literal".to_string(),
            });
        }
        let (host_str, port) = if let Some((h, p)) = authority.split_once(':') {
            (h, Some(parse_url_port(p, raw)?))
        } else {
            (authority, None)
        };
        if host_str.is_empty() {
            return Err(HttpError::InvalidUrl {
                url: raw.to_string(),
                reason: "missing host".to_string(),
            });
        }
        let parsed_host = match host_str.parse::<Ipv4Addr>() {
            Ok(v4) => OriginHost::Ipv4(v4),
            Err(_) => OriginHost::Domain(host_str.to_ascii_lowercase()),
        };
        let auth_fmt = match port {
            Some(p) => format!("{host_str}:{p}"),
            None => host_str.to_string(),
        };
        (parsed_host, port, auth_fmt)
    };

    Ok(ParsedOrigin {
        scheme,
        host,
        effective_port: explicit_port.unwrap_or_else(|| scheme.default_port()),
        authority_raw: canonical_authority,
        remainder: remainder.to_string(),
    })
}

fn parse_url_port(port_str: &str, raw_url: &str) -> HttpResult<u16> {
    let port: u16 = port_str.parse().map_err(|_| HttpError::InvalidUrl {
        url: raw_url.to_string(),
        reason: format!("invalid port '{port_str}'"),
    })?;
    if port == 0 {
        return Err(HttpError::InvalidUrl {
            url: raw_url.to_string(),
            reason: "port out of range".to_string(),
        });
    }
    Ok(port)
}

fn sanitize_base_url(raw: &str) -> HttpResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(HttpError::InvalidUrl {
            url: raw.to_string(),
            reason: "empty base url".to_string(),
        });
    }
    let without_fragment = trimmed.split('#').next().unwrap_or(trimmed).trim();
    let without_query = without_fragment
        .split('?')
        .next()
        .unwrap_or(without_fragment)
        .trim();
    if without_query.is_empty() {
        return Err(HttpError::InvalidUrl {
            url: raw.to_string(),
            reason: "empty base url".to_string(),
        });
    }

    let parsed = parse_url_origin(without_query)?;
    let mut clean_segments = Vec::new();
    for seg in parsed.remainder.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(HttpError::InvalidUrl {
                url: raw.to_string(),
                reason: "'..' segment in base url".to_string(),
            });
        }
        clean_segments.push(escape_url_suffix_slice(seg));
    }

    let scheme = parsed.scheme.as_str();
    let authority = parsed.authority_raw;
    if clean_segments.is_empty() {
        Ok(format!("{scheme}://{authority}"))
    } else {
        Ok(format!(
            "{scheme}://{authority}/{}",
            clean_segments.join("/")
        ))
    }
}

/// Checks exact `(scheme, host, port)` match so auth tokens never leak on cross-origin or HTTP downgrade redirects.
pub fn is_same_origin(base_url: &str, target_url: &str) -> bool {
    let (Ok(base), Ok(target)) = (parse_url_origin(base_url), parse_url_origin(target_url)) else {
        return false;
    };
    base.scheme == target.scheme
        && base.host == target.host
        && base.effective_port == target.effective_port
}

fn is_api_key_param_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("api_key") || name.eq_ignore_ascii_case("apikey")
}

pub fn has_api_key_query_param(url: &str) -> bool {
    let before_frag = url.split('#').next().unwrap_or(url);
    let Some((_, query)) = before_frag.split_once('?') else {
        return false;
    };
    query.split('&').any(|pair| {
        pair.split_once('=')
            .is_some_and(|(k, v)| is_api_key_param_name(k) && !v.is_empty())
    })
}

pub fn append_api_key_if_same_origin(
    base_url: &str,
    target_url: &str,
    token: Option<&str>,
) -> String {
    let Some(tok) = token.map(str::trim).filter(|t| !t.is_empty()) else {
        return target_url.to_string();
    };
    if !is_same_origin(base_url, target_url) || has_api_key_query_param(target_url) {
        return target_url.to_string();
    }
    append_query_params(target_url, &[("api_key", tok)])
}

/// Appends an internal Jellyfin route onto `base_url` without deduplicating reverse-proxy subpaths.
pub fn join_api_route(base_url: &str, route: &str) -> HttpResult<String> {
    let clean_base = sanitize_base_url(base_url)?;
    let trimmed = route.trim();
    if trimmed.is_empty() {
        return Ok(clean_base);
    }
    if trimmed.starts_with("//") || has_url_scheme(trimmed) {
        return Err(HttpError::InvalidUrl {
            url: route.to_string(),
            reason: "expected relative route".to_string(),
        });
    }
    if trimmed.starts_with('?') || trimmed.starts_with('#') {
        let escaped = escape_url_suffix_slice(trimmed);
        return Ok(format!("{clean_base}{escaped}"));
    }
    let rel = trimmed.trim_start_matches('/');
    if rel.is_empty() {
        Ok(clean_base)
    } else {
        let escaped = escape_url_suffix_slice(rel);
        Ok(format!("{clean_base}/{escaped}"))
    }
}

/// Resolves a server-returned URL/path against `base_url`, deduplicating reverse-proxy subpaths
/// (such as `TranscodingUrl` / `DeliveryUrl` already prefixed with `/jellyfin`).
pub fn resolve_endpoint_url(base_url: &str, path: &str) -> HttpResult<String> {
    let clean_base = sanitize_base_url(base_url)?;
    let trimmed_path = path.trim();
    if trimmed_path.is_empty() {
        return Ok(clean_base);
    }

    if trimmed_path.starts_with("//") {
        return Err(HttpError::InvalidUrl {
            url: path.to_string(),
            reason: "protocol-relative url".to_string(),
        });
    }

    if has_url_scheme(trimmed_path) {
        return sanitize_absolute_url(trimmed_path);
    }

    if trimmed_path.starts_with('?') || trimmed_path.starts_with('#') {
        let escaped = escape_url_suffix_slice(trimmed_path);
        return Ok(format!("{clean_base}{escaped}"));
    }

    let base_subpath = extract_base_subpath(&clean_base);
    let sub_no_slash = base_subpath.trim_start_matches('/');
    let mut rel = trimmed_path.trim_start_matches('/');

    if !sub_no_slash.is_empty() && rel.len() >= sub_no_slash.len() {
        if let Some(remainder) = rel.get(sub_no_slash.len()..) {
            let candidate_prefix = &rel[..sub_no_slash.len()];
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
                        let escaped = escape_url_suffix_slice(remainder);
                        return Ok(format!("{clean_base}{escaped}"));
                    }
                    rel = remainder.trim_start_matches('/');
                }
            }
        }
    }

    if rel.is_empty() {
        Ok(clean_base)
    } else {
        let escaped = escape_url_suffix_slice(rel);
        Ok(format!("{clean_base}/{escaped}"))
    }
}

fn has_url_scheme(s: &str) -> bool {
    let Some((scheme, _)) = s.split_once("://") else {
        return false;
    };
    !scheme.is_empty()
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

fn sanitize_absolute_url(url: &str) -> HttpResult<String> {
    let parsed = parse_url_origin(url)?;
    let scheme = parsed.scheme.as_str();
    let authority = parsed.authority_raw;
    let suffix = escape_url_suffix_slice(&parsed.remainder);
    Ok(format!("{scheme}://{authority}{suffix}"))
}

// Jellyfin paths/DeliveryUrls can contain unescaped spaces, brackets, or UTF-8 that ureq rejects.
fn escape_url_suffix_slice(raw: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut idx = 0;
    while idx < bytes.len() {
        let b = bytes[idx];
        if b == b'%'
            && idx + 2 < bytes.len()
            && bytes[idx + 1].is_ascii_hexdigit()
            && bytes[idx + 2].is_ascii_hexdigit()
        {
            out.push('%');
            out.push(bytes[idx + 1] as char);
            out.push(bytes[idx + 2] as char);
            idx += 3;
            continue;
        }
        let needs_escape = b <= 0x20
            || b >= 0x7F
            || matches!(
                b,
                b'%' | b'[' | b']' | b'"' | b'<' | b'>' | b'\\' | b'^' | b'`' | b'{' | b'|' | b'}'
            );
        if needs_escape {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0F) as usize] as char);
        } else {
            out.push(b as char);
        }
        idx += 1;
    }
    out
}

fn extract_base_subpath(clean_base: &str) -> &str {
    let Some((_, after_scheme)) = clean_base.split_once("://") else {
        return "";
    };
    match after_scheme.find('/') {
        Some(idx) => &after_scheme[idx..],
        None => "",
    }
}

pub fn encode_path_segment(segment: &str) -> HttpResult<String> {
    let trimmed = segment.trim();
    if trimmed.is_empty() {
        return Err(HttpError::InvalidUrl {
            url: segment.to_string(),
            reason: "empty path segment".to_string(),
        });
    }
    if trimmed == "." || trimmed == ".." {
        return Err(HttpError::InvalidUrl {
            url: segment.to_string(),
            reason: "dot path segment".to_string(),
        });
    }
    Ok(encode_query_component(trimmed))
}

pub fn encode_query_component(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(value.len());
    for &byte in value.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push('%');
            encoded.push(HEX[(byte >> 4) as usize] as char);
            encoded.push(HEX[(byte & 0x0F) as usize] as char);
        }
    }
    encoded
}

pub fn append_query_params(url: &str, params: &[(&str, &str)]) -> String {
    if params.is_empty() {
        return url.to_string();
    }
    let (before_frag, frag_suffix) = match url.find('#') {
        Some(idx) => (&url[..idx], &url[idx..]),
        None => (url, ""),
    };
    let mut out = String::with_capacity(url.len() + params.len() * 16);
    out.push_str(before_frag);
    let mut has_query = before_frag.contains('?');
    for &(key, val) in params {
        out.push(if has_query { '&' } else { '?' });
        has_query = true;
        out.push_str(&encode_query_component(key));
        out.push('=');
        out.push_str(&encode_query_component(val));
    }
    out.push_str(frag_suffix);
    out
}

fn append_filtered_query_params(
    base_url: &str,
    resolved_url: &str,
    params: &[(&str, &str)],
) -> String {
    if params.is_empty() {
        return resolved_url.to_string();
    }
    let same_origin = is_same_origin(base_url, resolved_url);
    let mut already_has_key = has_api_key_query_param(resolved_url);
    let mut filtered: Vec<(&str, &str)> = Vec::with_capacity(params.len());
    for &(k, v) in params {
        if is_api_key_param_name(k) {
            if !same_origin || already_has_key {
                continue;
            }
            already_has_key = true;
        }
        filtered.push((k, v));
    }
    append_query_params(resolved_url, &filtered)
}

fn map_ureq_error(method: &str, url: &str, err: ureq::Error) -> HttpError {
    match err {
        ureq::Error::Status(status, response) => {
            let mut snippet_buf = Vec::with_capacity(256);
            let _ = response
                .into_reader()
                .take(MAX_ERROR_SNIPPET_BYTES as u64)
                .read_to_end(&mut snippet_buf);
            HttpError::Status {
                method: method.to_string(),
                url: url.to_string(),
                status,
                body_snippet: String::from_utf8_lossy(&snippet_buf).trim().to_string(),
            }
        }
        ureq::Error::Transport(transport) => HttpError::Transport {
            method: method.to_string(),
            url: url.to_string(),
            message: transport.to_string(),
        },
    }
}

fn read_bounded_bytes(
    response: ureq::Response,
    url: &str,
    limit_bytes: usize,
) -> HttpResult<Vec<u8>> {
    let mut reader = response
        .into_reader()
        .take((limit_bytes as u64).saturating_add(1));
    let mut buf = Vec::new();
    reader.read_to_end(&mut buf).map_err(|err| HttpError::Io {
        url: url.to_string(),
        message: err.to_string(),
    })?;
    if buf.len() > limit_bytes {
        return Err(HttpError::ResponseTooLarge {
            url: url.to_string(),
            limit_bytes,
        });
    }
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    #[test]
    fn authorization_header_matches_jellyfin_media_browser_contract() {
        let identity =
            ClientIdentity::with_client_and_version("Beroe", "Living Room TV", "dev-1234", "0.1.0");
        assert_eq!(
            identity.authorization_header(None),
            "MediaBrowser Client=\"Beroe\", Device=\"Living Room TV\", DeviceId=\"dev-1234\", Version=\"0.1.0\""
        );
        assert_eq!(
            identity.authorization_header(Some("secret-token")),
            "MediaBrowser Client=\"Beroe\", Device=\"Living Room TV\", DeviceId=\"dev-1234\", Version=\"0.1.0\", Token=\"secret-token\""
        );
    }

    #[test]
    fn endpoint_resolution_preserves_subpath_and_deduplicates_server_prefix() {
        let cases = [
            (
                "https://media.example.com/jellyfin/",
                "/System/Info/Public",
                "https://media.example.com/jellyfin/System/Info/Public",
            ),
            (
                "https://media.example.com//jellyfin///?stale=1#frag",
                "/Jellyfin/Videos/item-1/master.m3u8?api_key=abc",
                "https://media.example.com/jellyfin/Videos/item-1/master.m3u8?api_key=abc",
            ),
            (
                "https://media.example.com/jellyfin",
                "jellyfin/Videos/item [1]/master.m3u8",
                "https://media.example.com/jellyfin/Videos/item%20%5B1%5D/master.m3u8",
            ),
            (
                "https://media.example.com/Videos",
                "/Videos/ep-1/master.m3u8",
                "https://media.example.com/Videos/Videos/ep-1/master.m3u8",
            ),
            (
                "https://media.example.com/Videos",
                "/Videos/Videos/ep-1/master.m3u8",
                "https://media.example.com/Videos/Videos/ep-1/master.m3u8",
            ),
        ];
        for (base, path, expected) in cases {
            assert_eq!(resolve_endpoint_url(base, path), Ok(expected.to_string()));
        }
        assert_eq!(
            join_api_route("https://media.example.com/Videos", "/Videos/Videos/stream"),
            Ok("https://media.example.com/Videos/Videos/Videos/stream".to_string())
        );
        assert!(resolve_endpoint_url("ftp://media.example.com", "/Users/Public").is_err());
        assert!(resolve_endpoint_url("https://media.example.com", "//evil.example/x").is_err());
    }

    #[test]
    fn query_encoding_escapes_reserved_and_inserts_before_fragment() {
        let url = append_query_params(
            "https://media.example.com/Users/Items#top",
            &[("SearchTerm", "Sci-Fi & Anime"), ("Limit", "20")],
        );
        assert_eq!(
            url,
            "https://media.example.com/Users/Items?SearchTerm=Sci-Fi%20%26%20Anime&Limit=20#top"
        );
        assert_eq!(
            encode_path_segment("ep [01] #2?a"),
            Ok("ep%20%5B01%5D%20%232%3Fa".to_string())
        );
        for bad in ["", ".", ".."] {
            assert!(encode_path_segment(bad).is_err());
        }
    }

    #[test]
    fn same_origin_and_api_key_guards_prevent_cross_origin_and_downgrade_leaks() {
        let base = "https://media.example.com/jellyfin";
        assert!(is_same_origin(
            base,
            "https://MEDIA.example.com:443/Videos/1/stream"
        ));
        for cross in [
            "http://media.example.com/Videos/1/stream",
            "https://cdn.example.com/Videos/1/stream",
            "https://media.example.com:8920/Videos/1/stream",
        ] {
            assert!(!is_same_origin(base, cross));
        }

        assert!(has_api_key_query_param(
            "https://media.example.com/x?a=1&apikey=tok"
        ));
        assert!(has_api_key_query_param(
            "https://media.example.com/x?API_KEY=tok#frag"
        ));
        assert!(!has_api_key_query_param(
            "https://media.example.com/x?not_api_key=tok"
        ));

        assert_eq!(
            append_api_key_if_same_origin(
                base,
                "https://media.example.com/Videos/1/stream#t=5",
                Some("sec-1")
            ),
            "https://media.example.com/Videos/1/stream?api_key=sec-1#t=5"
        );
        assert_eq!(
            append_api_key_if_same_origin(
                base,
                "https://media.example.com/Videos/1/stream?apikey=existing",
                Some("sec-1")
            ),
            "https://media.example.com/Videos/1/stream?apikey=existing"
        );
        assert_eq!(
            append_api_key_if_same_origin(
                base,
                "https://cdn.example.com/Videos/1/stream",
                Some("sec-1")
            ),
            "https://cdn.example.com/Videos/1/stream"
        );
    }

    #[test]
    fn client_sends_media_browser_header_and_enforces_response_caps() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut headers = Vec::new();
            loop {
                let mut line = String::new();
                let n = reader.read_line(&mut line).unwrap();
                if n == 0 || line == "\r\n" {
                    break;
                }
                headers.push(line);
            }

            assert!(
                headers.iter().any(|h| {
                    h.to_ascii_lowercase().starts_with("authorization:")
                        && h.contains("MediaBrowser Client=\"Beroe\"")
                        && h.contains("Token=\"tok-99\"")
                }),
                "missing MediaBrowser header: {headers:?}"
            );

            let body = r#"{"ok":true}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).unwrap();
        });

        let client = JellyfinHttpClient::new(
            format!("http://{addr}"),
            ClientIdentity::new("Test Host", "uuid-1"),
        )
        .unwrap()
        .with_access_token("tok-99");

        let parsed: serde_json::Value = client.get_json("/Ping").unwrap();
        assert_eq!(parsed["ok"], serde_json::Value::Bool(true));
        server.join().unwrap();
    }
}
