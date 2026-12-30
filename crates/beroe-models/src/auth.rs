use std::fmt;

use serde::{Deserialize, Serialize};

use crate::serde_helpers::{deserialize_non_negative_opt_u64, null_to_default};
use crate::server::ServerEndpoint;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PublicUser {
    #[serde(default, deserialize_with = "null_to_default", alias = "Id")]
    pub id: String,
    #[serde(default, deserialize_with = "null_to_default", alias = "Name")]
    pub name: String,
    #[serde(default, alias = "ServerId")]
    pub server_id: Option<String>,
    #[serde(default, deserialize_with = "null_to_default", alias = "HasPassword")]
    pub has_password: bool,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        alias = "HasConfiguredPassword"
    )]
    pub has_configured_password: bool,
    #[serde(default, alias = "PrimaryImageTag")]
    pub primary_image_tag: Option<String>,
    #[serde(default, alias = "PrimaryImageAspectRatio")]
    pub primary_image_aspect_ratio: Option<f32>,
    #[serde(default, alias = "LastLoginDate")]
    pub last_login_date: Option<String>,
    #[serde(default, alias = "LastActivityDate")]
    pub last_activity_date: Option<String>,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthSession {
    #[serde(default, deserialize_with = "null_to_default", alias = "ServerId")]
    pub server_id: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub server_url: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub server_name: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub user_id: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub username: String,
    #[serde(default, deserialize_with = "null_to_default", alias = "AccessToken")]
    pub access_token: String,
    #[serde(default, deserialize_with = "null_to_default", alias = "DeviceId")]
    pub device_id: String,
    #[serde(default)]
    pub primary_image_tag: Option<String>,
    #[serde(default, deserialize_with = "deserialize_non_negative_opt_u64")]
    pub last_used_unix_ms: Option<u64>,
}

impl fmt::Debug for AuthSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthSession")
            .field("server_id", &self.server_id)
            .field("server_url", &self.server_url)
            .field("server_name", &self.server_name)
            .field("user_id", &self.user_id)
            .field("username", &self.username)
            .field("access_token", &"[REDACTED]")
            .field("device_id", &self.device_id)
            .field("primary_image_tag", &self.primary_image_tag)
            .field("last_used_unix_ms", &self.last_used_unix_ms)
            .finish()
    }
}

impl AuthSession {
    pub fn media_browser_header(
        &self,
        client_name: &str,
        device_name: &str,
        version: &str,
    ) -> String {
        format_media_browser_header(
            client_name,
            device_name,
            &self.device_id,
            version,
            Some(&self.access_token),
        )
    }
}

// Kestrel rejects non-ASCII or unescaped quotes/backslashes in Authorization headers with HTTP 400.
fn sanitize_header_param(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '"' | '\\' | '\u{201C}' | '\u{201D}' => out.push('_'),
            '\u{2018}' | '\u{2019}' | '\u{02BC}' => out.push('\''),
            c if c as u32 == 0x2013 || c as u32 == 0x2014 => out.push('-'),
            '\u{00A0}' => out.push(' '),
            c if c.is_ascii() => {
                let b = c as u8;
                if (0x20..=0x7E).contains(&b) {
                    out.push(c);
                }
            }
            c => {
                let mut utf8 = [0u8; 4];
                for &b in c.encode_utf8(&mut utf8).as_bytes() {
                    out.push('%');
                    out.push(HEX[(b >> 4) as usize] as char);
                    out.push(HEX[(b & 0x0F) as usize] as char);
                }
            }
        }
    }
    out
}

fn is_valid_header_token(token: &str) -> bool {
    !token.is_empty()
        && token
            .bytes()
            .all(|b| (0x20..=0x7E).contains(&b) && b != b'"' && b != b'\\')
}

pub fn format_media_browser_header(
    client_name: &str,
    device_name: &str,
    device_id: &str,
    version: &str,
    access_token: Option<&str>,
) -> String {
    let client = sanitize_header_param(client_name);
    let device = sanitize_header_param(device_name);
    let dev_id = sanitize_header_param(device_id);
    let ver = sanitize_header_param(version);

    match access_token.map(str::trim).filter(|t| is_valid_header_token(t)) {
        Some(token) => format!(
            "MediaBrowser Client=\"{client}\", Device=\"{device}\", DeviceId=\"{dev_id}\", Version=\"{ver}\", Token=\"{token}\""
        ),
        None => format!(
            "MediaBrowser Client=\"{client}\", Device=\"{device}\", DeviceId=\"{dev_id}\", Version=\"{ver}\""
        ),
    }
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickConnectResult {
    #[serde(default, deserialize_with = "null_to_default", alias = "Secret")]
    pub secret: String,
    #[serde(default, deserialize_with = "null_to_default", alias = "Code")]
    pub code: String,
    #[serde(default, deserialize_with = "null_to_default", alias = "Authenticated")]
    pub authenticated: bool,
    #[serde(default, alias = "DateAdded")]
    pub date_added: Option<String>,
}

impl fmt::Debug for QuickConnectResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QuickConnectResult")
            .field("secret", &"[REDACTED]")
            .field("code", &self.code)
            .field("authenticated", &self.authenticated)
            .field("date_added", &self.date_added)
            .finish()
    }
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuickConnectStage {
    #[default]
    Idle,
    Disabled,
    Initiating,
    WaitingForApproval {
        code: String,
        secret: String,
        poll_interval_ms: u64,
    },
    ExchangingSecret {
        secret: String,
    },
    Authenticated(AuthSession),
    Failed {
        message: String,
    },
}

impl fmt::Debug for QuickConnectStage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Idle => f.write_str("Idle"),
            Self::Disabled => f.write_str("Disabled"),
            Self::Initiating => f.write_str("Initiating"),
            Self::WaitingForApproval {
                code,
                secret: _,
                poll_interval_ms,
            } => f
                .debug_struct("WaitingForApproval")
                .field("code", code)
                .field("secret", &"[REDACTED]")
                .field("poll_interval_ms", poll_interval_ms)
                .finish(),
            Self::ExchangingSecret { secret: _ } => f
                .debug_struct("ExchangingSecret")
                .field("secret", &"[REDACTED]")
                .finish(),
            Self::Authenticated(session) => f.debug_tuple("Authenticated").field(session).finish(),
            Self::Failed { message } => f.debug_struct("Failed").field("message", message).finish(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedAccountsState {
    #[serde(default, deserialize_with = "null_to_default")]
    pub device_id: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub servers: Vec<ServerEndpoint>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub sessions: Vec<AuthSession>,
    #[serde(default)]
    pub active_server_id: Option<String>,
    #[serde(default)]
    pub active_user_id: Option<String>,
}

fn session_matches_key(session: &AuthSession, server_id_or_url: &str) -> bool {
    let key = server_id_or_url.trim();
    if key.is_empty() {
        return false;
    }
    (!session.server_id.is_empty() && session.server_id == key)
        || (!session.server_url.is_empty() && session.server_url == key)
}

fn sessions_share_server(a: &AuthSession, b: &AuthSession) -> bool {
    if !a.server_id.is_empty() && !b.server_id.is_empty() {
        return a.server_id == b.server_id;
    }
    !a.server_url.is_empty() && !b.server_url.is_empty() && a.server_url == b.server_url
}

impl SavedAccountsState {
    fn find_server_by_ref(&self, server_id_or_url: &str) -> Option<&ServerEndpoint> {
        let key = server_id_or_url.trim();
        if key.is_empty() {
            return None;
        }
        self.servers.iter().find(|s| {
            s.id.as_deref().filter(|id| !id.is_empty()) == Some(key)
                || (!s.base_url.is_empty() && s.base_url == key)
        })
    }

    fn session_belongs_to_server_ref(&self, session: &AuthSession, server_id_or_url: &str) -> bool {
        if session_matches_key(session, server_id_or_url) {
            return true;
        }
        let Some(srv) = self.find_server_by_ref(server_id_or_url) else {
            return false;
        };
        if let Some(id) = srv.id.as_deref().filter(|id| !id.is_empty()) {
            if !session.server_id.is_empty() {
                return session.server_id == id;
            }
        }
        !srv.base_url.is_empty()
            && !session.server_url.is_empty()
            && session.server_url == srv.base_url
    }

    fn server_refs_equivalent(&self, a: &str, b: &str) -> bool {
        let ta = a.trim();
        let tb = b.trim();
        if ta.is_empty() || tb.is_empty() {
            return false;
        }
        if ta == tb {
            return true;
        }
        match (self.find_server_by_ref(ta), self.find_server_by_ref(tb)) {
            (Some(sa), Some(sb)) => {
                (sa.id.as_deref().filter(|id| !id.is_empty()).is_some() && sa.id == sb.id)
                    || (!sa.base_url.is_empty() && sa.base_url == sb.base_url)
            }
            _ => false,
        }
    }

    pub fn active_server(&self) -> Option<&ServerEndpoint> {
        if let Some(active_id) = self.active_server_id.as_deref().filter(|s| !s.is_empty()) {
            if let Some(found) = self.find_server_by_ref(active_id) {
                return Some(found);
            }
        }
        self.servers.first()
    }

    pub fn active_session(&self) -> Option<&AuthSession> {
        match (
            self.active_server_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
            self.active_user_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
        ) {
            (Some(srv_id), Some(usr_id)) => self
                .sessions
                .iter()
                .find(|s| self.session_belongs_to_server_ref(s, srv_id) && s.user_id == usr_id),
            (Some(srv_id), None) => self.sessions_for_server(srv_id).into_iter().next(),
            (None, Some(usr_id)) => self.sessions.iter().find(|s| s.user_id == usr_id),
            (None, None) => self.sessions.first(),
        }
    }

    pub fn sessions_for_server<'a>(&'a self, server_id_or_url: &str) -> Vec<&'a AuthSession> {
        self.sessions
            .iter()
            .filter(|s| self.session_belongs_to_server_ref(s, server_id_or_url))
            .collect()
    }

    pub fn upsert_server(&mut self, endpoint: ServerEndpoint) {
        let ep_id = endpoint.id.as_deref().filter(|id| !id.is_empty());
        if let Some(existing) = self.servers.iter_mut().find(|s| {
            (ep_id.is_some() && s.id.as_deref().filter(|id| !id.is_empty()) == ep_id)
                || (!s.base_url.is_empty() && s.base_url == endpoint.base_url)
        }) {
            *existing = endpoint;
        } else {
            self.servers.push(endpoint);
        }
    }

    pub fn upsert_session(&mut self, session: AuthSession) {
        if !session.server_id.is_empty() {
            self.active_server_id = Some(session.server_id.clone());
        } else if !session.server_url.is_empty() {
            self.active_server_id = Some(session.server_url.clone());
        }
        self.active_user_id = Some(session.user_id.clone());

        if let Some(existing) = self
            .sessions
            .iter_mut()
            .find(|s| s.user_id == session.user_id && sessions_share_server(s, &session))
        {
            *existing = session;
        } else {
            self.sessions.push(session);
        }
    }

    pub fn remove_session(&mut self, server_id_or_url: &str, user_id: &str) {
        let srv_id_opt = self
            .find_server_by_ref(server_id_or_url)
            .and_then(|s| s.id.clone().filter(|id| !id.is_empty()));
        let srv_url_opt = self
            .find_server_by_ref(server_id_or_url)
            .map(|s| s.base_url.clone())
            .filter(|u| !u.is_empty());

        self.sessions.retain(|s| {
            if s.user_id != user_id {
                return true;
            }
            let direct = session_matches_key(s, server_id_or_url);
            let via_id = srv_id_opt
                .as_deref()
                .is_some_and(|id| !s.server_id.is_empty() && s.server_id == id);
            let via_url = srv_url_opt.as_deref().is_some_and(|url| {
                s.server_id.is_empty() && !s.server_url.is_empty() && s.server_url == url
            });
            !(direct || via_id || via_url)
        });

        let affects_active_server = match self
            .active_server_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(active_srv) => self.server_refs_equivalent(active_srv, server_id_or_url),
            None => true,
        };

        if affects_active_server && self.active_user_id.as_deref() == Some(user_id) {
            if self
                .active_server_id
                .as_deref()
                .is_none_or(|s| s.trim().is_empty())
            {
                let trimmed = server_id_or_url.trim();
                if !trimmed.is_empty() {
                    self.active_server_id = Some(trimmed.to_string());
                }
            }
            let next_user = self.active_server_id.as_deref().and_then(|srv| {
                self.sessions_for_server(srv)
                    .into_iter()
                    .next()
                    .map(|s| s.user_id.clone())
            });
            self.active_user_id = next_user;
        }
    }
}
