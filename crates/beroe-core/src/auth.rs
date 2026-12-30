use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use beroe_models::{
    null_to_default, AuthSession, PublicUser, QuickConnectResult, QuickConnectStage,
};
use serde::{Deserialize, Serialize};

use crate::http::{HttpError, JellyfinHttpClient};

pub const DEFAULT_QUICK_CONNECT_POLL_INTERVAL_MS: u64 = 3_000;

pub type AuthResult<T> = Result<T, AuthError>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthError {
    InvalidCredentials { message: String },
    Unauthorized { message: String },
    QuickConnectDisabled,
    QuickConnectExpired,
    QuickConnectNotApprovedYet,
    QuickConnectNotInitiated,
    InvalidResponse { reason: String },
    Http(HttpError),
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidCredentials { message } | Self::Unauthorized { message } => {
                write!(f, "{message}")
            }
            Self::QuickConnectDisabled => write!(f, "quick connect disabled"),
            Self::QuickConnectExpired => write!(f, "quick connect code expired"),
            Self::QuickConnectNotApprovedYet => write!(f, "quick connect not approved"),
            Self::QuickConnectNotInitiated => write!(f, "quick connect not initiated"),
            Self::InvalidResponse { reason } => write!(f, "invalid auth response: {reason}"),
            Self::Http(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for AuthError {}

impl From<HttpError> for AuthError {
    fn from(value: HttpError) -> Self {
        Self::Http(value)
    }
}

#[derive(Serialize)]
struct AuthenticateByNameRequest<'a> {
    #[serde(rename = "Username")]
    username: &'a str,
    #[serde(rename = "Pw")]
    password: &'a str,
}

#[derive(Serialize)]
struct QuickConnectExchangeRequest<'a> {
    #[serde(rename = "Secret")]
    secret: &'a str,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct UserDto {
    #[serde(default, deserialize_with = "null_to_default", alias = "Id")]
    id: String,
    #[serde(default, deserialize_with = "null_to_default", alias = "Name")]
    name: String,
    #[serde(default, alias = "ServerId")]
    server_id: Option<String>,
    #[serde(default, alias = "PrimaryImageTag")]
    primary_image_tag: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct AuthenticationResultDto {
    #[serde(default, deserialize_with = "null_to_default", alias = "User")]
    user: UserDto,
    #[serde(default, deserialize_with = "null_to_default", alias = "AccessToken")]
    access_token: String,
    #[serde(default, alias = "ServerId")]
    server_id: Option<String>,
}

pub fn fetch_public_users(client: &JellyfinHttpClient) -> AuthResult<Vec<PublicUser>> {
    Ok(client.without_access_token().get_json("/Users/Public")?)
}

pub fn authenticate_by_name(
    client: &JellyfinHttpClient,
    username: &str,
    password: &str,
    server_name: Option<&str>,
) -> AuthResult<AuthSession> {
    let trimmed_user = username.trim();
    if trimmed_user.is_empty() {
        return Err(AuthError::InvalidCredentials {
            message: "empty username".to_string(),
        });
    }

    let unauth = client.without_access_token();
    let body = AuthenticateByNameRequest {
        username: trimmed_user,
        password,
    };

    let dto: AuthenticationResultDto = match unauth.post_json("/Users/AuthenticateByName", &body) {
        Ok(res) => res,
        Err(err) if err.is_unauthorized() || err.is_forbidden() => {
            return Err(AuthError::InvalidCredentials {
                message: "invalid username or password".to_string(),
            });
        }
        Err(err) => return Err(AuthError::Http(err)),
    };

    let session = build_auth_session(client, dto, server_name)?;
    client.set_access_token(Some(session.access_token.clone()));
    Ok(session)
}

pub fn validate_session(
    client: &JellyfinHttpClient,
    session: &AuthSession,
) -> AuthResult<AuthSession> {
    if session.access_token.trim().is_empty() {
        return Err(AuthError::Unauthorized {
            message: "empty access token".to_string(),
        });
    }

    let scoped = client
        .with_base_url(&session.server_url)?
        .with_access_token(&session.access_token);
    let clean_device_id = session.device_id.trim();
    if !clean_device_id.is_empty() {
        scoped.set_device_id(clean_device_id);
    }

    let me: UserDto = match scoped.get_json("/Users/Me") {
        Ok(user) => user,
        Err(err) if err.is_unauthorized() || err.is_forbidden() => {
            return Err(AuthError::Unauthorized {
                message: "session expired or revoked".to_string(),
            });
        }
        Err(err) => return Err(AuthError::Http(err)),
    };

    let user_id = me.id.trim();
    if user_id.is_empty() {
        return Err(AuthError::InvalidResponse {
            reason: "missing User.Id".to_string(),
        });
    }

    client.set_base_url(&session.server_url)?;
    if !clean_device_id.is_empty() {
        client.set_device_id(clean_device_id);
    }
    client.set_access_token(Some(session.access_token.clone()));

    Ok(AuthSession {
        server_id: me
            .server_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| session.server_id.clone()),
        server_url: scoped.base_url(),
        server_name: session.server_name.clone(),
        user_id: user_id.to_string(),
        username: if me.name.trim().is_empty() {
            session.username.clone()
        } else {
            me.name
        },
        access_token: session.access_token.clone(),
        device_id: if clean_device_id.is_empty() {
            client.identity().device_id
        } else {
            clean_device_id.to_string()
        },
        primary_image_tag: me
            .primary_image_tag
            .or_else(|| session.primary_image_tag.clone()),
        last_used_unix_ms: Some(now_unix_ms()),
    })
}

/// Revokes the server session (`POST /Sessions/Logout`) and always clears the local token.
pub fn logout_session(client: &JellyfinHttpClient) -> AuthResult<()> {
    let result = client.post_empty_no_content("/Sessions/Logout");
    client.set_access_token(None);
    match result {
        Ok(()) => Ok(()),
        Err(err) if err.is_unauthorized() => Ok(()),
        Err(err) => Err(AuthError::Http(err)),
    }
}

pub fn quick_connect_enabled(client: &JellyfinHttpClient) -> AuthResult<bool> {
    match client
        .without_access_token()
        .get_json::<bool>("/QuickConnect/Enabled")
    {
        Ok(enabled) => Ok(enabled),
        Err(err) if err.is_not_found() || err.is_unauthorized() => Ok(false),
        Err(err) => Err(AuthError::Http(err)),
    }
}

pub fn quick_connect_initiate(client: &JellyfinHttpClient) -> AuthResult<QuickConnectResult> {
    let unauth = client.without_access_token();
    let mut res: QuickConnectResult = match unauth.post_empty_json("/QuickConnect/Initiate") {
        Ok(r) => r,
        Err(err) if err.is_unauthorized() || err.is_not_found() => {
            return Err(AuthError::QuickConnectDisabled);
        }
        Err(err) => return Err(AuthError::Http(err)),
    };

    res.secret = res.secret.trim().to_string();
    res.code = res.code.trim().to_string();
    if res.secret.is_empty() || res.code.is_empty() {
        return Err(AuthError::InvalidResponse {
            reason: "missing Code or Secret".to_string(),
        });
    }
    Ok(res)
}

pub fn quick_connect_connect(
    client: &JellyfinHttpClient,
    secret: &str,
) -> AuthResult<QuickConnectResult> {
    let clean_secret = secret.trim();
    if clean_secret.is_empty() {
        return Err(AuthError::InvalidResponse {
            reason: "empty secret".to_string(),
        });
    }

    let unauth = client.without_access_token();
    match unauth.get_json_query("/QuickConnect/Connect", &[("secret", clean_secret)]) {
        Ok(res) => Ok(res),
        Err(err) if err.is_not_found() => Err(AuthError::QuickConnectExpired),
        Err(err) if err.is_unauthorized() => Err(AuthError::QuickConnectDisabled),
        Err(err) => Err(AuthError::Http(err)),
    }
}

pub fn authenticate_with_quick_connect(
    client: &JellyfinHttpClient,
    secret: &str,
    server_name: Option<&str>,
) -> AuthResult<AuthSession> {
    let clean_secret = secret.trim();
    if clean_secret.is_empty() {
        return Err(AuthError::InvalidResponse {
            reason: "empty secret".to_string(),
        });
    }

    let unauth = client.without_access_token();
    let body = QuickConnectExchangeRequest {
        secret: clean_secret,
    };

    let dto: AuthenticationResultDto =
        match unauth.post_json("/Users/AuthenticateWithQuickConnect", &body) {
            Ok(res) => res,
            Err(err) if err.is_not_found() => return Err(AuthError::QuickConnectExpired),
            Err(err) if err.is_unauthorized() || err.is_forbidden() => {
                return Err(AuthError::Unauthorized {
                    message: "quick connect secret unauthorized".to_string(),
                });
            }
            Err(err) => return Err(AuthError::Http(err)),
        };

    let session = build_auth_session(client, dto, server_name)?;
    client.set_access_token(Some(session.access_token.clone()));
    Ok(session)
}

fn build_auth_session(
    client: &JellyfinHttpClient,
    dto: AuthenticationResultDto,
    server_name: Option<&str>,
) -> AuthResult<AuthSession> {
    let token = dto.access_token.trim().to_string();
    if token.is_empty() {
        return Err(AuthError::InvalidResponse {
            reason: "missing AccessToken".to_string(),
        });
    }
    let user_id = dto.user.id.trim().to_string();
    if user_id.is_empty() {
        return Err(AuthError::InvalidResponse {
            reason: "missing User.Id".to_string(),
        });
    }

    let server_id = dto
        .server_id
        .or(dto.user.server_id)
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    Ok(AuthSession {
        server_id,
        server_url: client.base_url(),
        server_name: server_name.unwrap_or_default().trim().to_string(),
        user_id,
        username: dto.user.name.trim().to_string(),
        access_token: token,
        device_id: client.identity().device_id,
        primary_image_tag: dto.user.primary_image_tag,
        last_used_unix_ms: Some(now_unix_ms()),
    })
}

#[derive(Clone, Debug)]
pub struct QuickConnectStateMachine {
    stage: QuickConnectStage,
    server_name: Option<String>,
    poll_interval_ms: u64,
}

impl Default for QuickConnectStateMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl QuickConnectStateMachine {
    pub fn new() -> Self {
        Self {
            stage: QuickConnectStage::Idle,
            server_name: None,
            poll_interval_ms: DEFAULT_QUICK_CONNECT_POLL_INTERVAL_MS,
        }
    }

    pub fn with_server_name(mut self, server_name: impl Into<String>) -> Self {
        let name = server_name.into();
        if !name.trim().is_empty() {
            self.server_name = Some(name);
        }
        self
    }

    pub fn with_poll_interval_ms(mut self, poll_interval_ms: u64) -> Self {
        self.poll_interval_ms = poll_interval_ms.max(500);
        self
    }

    #[inline]
    pub fn stage(&self) -> &QuickConnectStage {
        &self.stage
    }

    #[inline]
    pub const fn poll_interval_ms(&self) -> u64 {
        self.poll_interval_ms
    }

    pub fn cancel(&mut self) -> QuickConnectStage {
        self.stage = QuickConnectStage::Idle;
        self.stage.clone()
    }

    pub fn start(&mut self, client: &JellyfinHttpClient) -> AuthResult<QuickConnectStage> {
        self.start_with_observer(client, |_| {})
    }

    pub fn start_with_observer<F>(
        &mut self,
        client: &JellyfinHttpClient,
        mut on_stage: F,
    ) -> AuthResult<QuickConnectStage>
    where
        F: FnMut(&QuickConnectStage),
    {
        self.transition(QuickConnectStage::Initiating, &mut on_stage);

        let enabled = match quick_connect_enabled(client) {
            Ok(flag) => flag,
            Err(err) => {
                self.transition(
                    QuickConnectStage::Failed {
                        message: err.to_string(),
                    },
                    &mut on_stage,
                );
                return Err(err);
            }
        };

        if !enabled {
            self.transition(QuickConnectStage::Disabled, &mut on_stage);
            return Ok(self.stage.clone());
        }

        let initiated = match quick_connect_initiate(client) {
            Ok(res) => res,
            Err(AuthError::QuickConnectDisabled) => {
                self.transition(QuickConnectStage::Disabled, &mut on_stage);
                return Ok(self.stage.clone());
            }
            Err(err) => {
                self.transition(
                    QuickConnectStage::Failed {
                        message: err.to_string(),
                    },
                    &mut on_stage,
                );
                return Err(err);
            }
        };

        if initiated.authenticated {
            return self.exchange_approved_secret(client, initiated.secret, &mut on_stage);
        }

        self.transition(
            QuickConnectStage::WaitingForApproval {
                code: initiated.code,
                secret: initiated.secret,
                poll_interval_ms: self.poll_interval_ms,
            },
            &mut on_stage,
        );
        Ok(self.stage.clone())
    }

    pub fn poll(&mut self, client: &JellyfinHttpClient) -> AuthResult<QuickConnectStage> {
        self.poll_with_observer(client, |_| {})
    }

    pub fn poll_secret(
        &mut self,
        client: &JellyfinHttpClient,
        secret: &str,
    ) -> AuthResult<QuickConnectStage> {
        if !matches!(
            self.stage,
            QuickConnectStage::WaitingForApproval { .. }
                | QuickConnectStage::ExchangingSecret { .. }
        ) {
            self.stage = QuickConnectStage::WaitingForApproval {
                code: String::new(),
                secret: secret.trim().to_string(),
                poll_interval_ms: self.poll_interval_ms,
            };
        }
        self.poll_with_observer(client, |_| {})
    }

    pub fn poll_with_observer<F>(
        &mut self,
        client: &JellyfinHttpClient,
        mut on_stage: F,
    ) -> AuthResult<QuickConnectStage>
    where
        F: FnMut(&QuickConnectStage),
    {
        match self.stage.clone() {
            QuickConnectStage::WaitingForApproval {
                code,
                secret,
                poll_interval_ms,
            } => {
                let status = match quick_connect_connect(client, &secret) {
                    Ok(res) => res,
                    Err(err) => {
                        self.transition(
                            QuickConnectStage::Failed {
                                message: err.to_string(),
                            },
                            &mut on_stage,
                        );
                        return Err(err);
                    }
                };

                let resolved_secret = if status.secret.trim().is_empty() {
                    secret
                } else {
                    status.secret.trim().to_string()
                };
                let resolved_code = if status.code.trim().is_empty() {
                    code
                } else {
                    status.code.trim().to_string()
                };

                if status.authenticated {
                    self.exchange_approved_secret(client, resolved_secret, &mut on_stage)
                } else {
                    self.stage = QuickConnectStage::WaitingForApproval {
                        code: resolved_code,
                        secret: resolved_secret,
                        poll_interval_ms,
                    };
                    Ok(self.stage.clone())
                }
            }
            QuickConnectStage::ExchangingSecret { secret } => {
                self.exchange_approved_secret(client, secret, &mut on_stage)
            }
            QuickConnectStage::Authenticated(_) | QuickConnectStage::Disabled => {
                Ok(self.stage.clone())
            }
            QuickConnectStage::Idle
            | QuickConnectStage::Initiating
            | QuickConnectStage::Failed { .. } => Err(AuthError::QuickConnectNotInitiated),
        }
    }

    pub fn step(&mut self, client: &JellyfinHttpClient) -> AuthResult<QuickConnectStage> {
        match self.stage.clone() {
            QuickConnectStage::Idle => {
                self.stage = QuickConnectStage::Initiating;
                Ok(self.stage.clone())
            }
            QuickConnectStage::Initiating => {
                match quick_connect_enabled(client) {
                    Ok(false) => {
                        self.stage = QuickConnectStage::Disabled;
                        return Ok(self.stage.clone());
                    }
                    Ok(true) => {}
                    Err(err) => {
                        self.stage = QuickConnectStage::Failed {
                            message: err.to_string(),
                        };
                        return Err(err);
                    }
                }
                match quick_connect_initiate(client) {
                    Ok(res) if res.authenticated => {
                        self.stage = QuickConnectStage::ExchangingSecret { secret: res.secret };
                        Ok(self.stage.clone())
                    }
                    Ok(res) => {
                        self.stage = QuickConnectStage::WaitingForApproval {
                            code: res.code,
                            secret: res.secret,
                            poll_interval_ms: self.poll_interval_ms,
                        };
                        Ok(self.stage.clone())
                    }
                    Err(AuthError::QuickConnectDisabled) => {
                        self.stage = QuickConnectStage::Disabled;
                        Ok(self.stage.clone())
                    }
                    Err(err) => {
                        self.stage = QuickConnectStage::Failed {
                            message: err.to_string(),
                        };
                        Err(err)
                    }
                }
            }
            QuickConnectStage::WaitingForApproval {
                code,
                secret,
                poll_interval_ms,
            } => match quick_connect_connect(client, &secret) {
                Ok(res) if res.authenticated => {
                    let next_secret = if res.secret.trim().is_empty() {
                        secret
                    } else {
                        res.secret.trim().to_string()
                    };
                    self.stage = QuickConnectStage::ExchangingSecret {
                        secret: next_secret,
                    };
                    Ok(self.stage.clone())
                }
                Ok(res) => {
                    let next_code = if res.code.trim().is_empty() {
                        code
                    } else {
                        res.code.trim().to_string()
                    };
                    self.stage = QuickConnectStage::WaitingForApproval {
                        code: next_code,
                        secret,
                        poll_interval_ms,
                    };
                    Ok(self.stage.clone())
                }
                Err(err) => {
                    self.stage = QuickConnectStage::Failed {
                        message: err.to_string(),
                    };
                    Err(err)
                }
            },
            QuickConnectStage::ExchangingSecret { secret } => {
                let mut noop = |_: &QuickConnectStage| {};
                self.exchange_approved_secret(client, secret, &mut noop)
            }
            QuickConnectStage::Disabled
            | QuickConnectStage::Authenticated(_)
            | QuickConnectStage::Failed { .. } => Ok(self.stage.clone()),
        }
    }

    fn exchange_approved_secret<F>(
        &mut self,
        client: &JellyfinHttpClient,
        secret: String,
        on_stage: &mut F,
    ) -> AuthResult<QuickConnectStage>
    where
        F: FnMut(&QuickConnectStage),
    {
        self.transition(
            QuickConnectStage::ExchangingSecret {
                secret: secret.clone(),
            },
            on_stage,
        );

        match authenticate_with_quick_connect(client, &secret, self.server_name.as_deref()) {
            Ok(session) => {
                self.transition(QuickConnectStage::Authenticated(session), on_stage);
                Ok(self.stage.clone())
            }
            Err(err) => {
                self.transition(
                    QuickConnectStage::Failed {
                        message: err.to_string(),
                    },
                    on_stage,
                );
                Err(err)
            }
        }
    }

    fn transition<F>(&mut self, next: QuickConnectStage, on_stage: &mut F)
    where
        F: FnMut(&QuickConnectStage),
    {
        self.stage = next;
        on_stage(&self.stage);
    }
}

#[derive(Clone, Debug)]
pub struct JellyfinAuthClient {
    http: JellyfinHttpClient,
    server_name: Option<String>,
}

impl JellyfinAuthClient {
    pub fn new(http: JellyfinHttpClient) -> Self {
        Self {
            http,
            server_name: None,
        }
    }

    pub fn with_server_name(mut self, server_name: impl Into<String>) -> Self {
        let name = server_name.into();
        if !name.trim().is_empty() {
            self.server_name = Some(name);
        }
        self
    }

    #[inline]
    pub fn http(&self) -> &JellyfinHttpClient {
        &self.http
    }

    pub fn public_users(&self) -> AuthResult<Vec<PublicUser>> {
        fetch_public_users(&self.http)
    }

    pub fn authenticate_by_name(&self, username: &str, password: &str) -> AuthResult<AuthSession> {
        authenticate_by_name(&self.http, username, password, self.server_name.as_deref())
    }

    pub fn validate_session(&self, session: &AuthSession) -> AuthResult<AuthSession> {
        validate_session(&self.http, session)
    }

    pub fn logout(&self) -> AuthResult<()> {
        logout_session(&self.http)
    }

    pub fn quick_connect_enabled(&self) -> AuthResult<bool> {
        quick_connect_enabled(&self.http)
    }

    pub fn quick_connect_initiate(&self) -> AuthResult<QuickConnectResult> {
        quick_connect_initiate(&self.http)
    }

    pub fn quick_connect_connect(&self, secret: &str) -> AuthResult<QuickConnectResult> {
        quick_connect_connect(&self.http, secret)
    }

    pub fn authenticate_with_quick_connect(&self, secret: &str) -> AuthResult<AuthSession> {
        authenticate_with_quick_connect(&self.http, secret, self.server_name.as_deref())
    }

    pub fn new_quick_connect(&self) -> QuickConnectStateMachine {
        let mut sm = QuickConnectStateMachine::new();
        if let Some(name) = self.server_name.as_deref() {
            sm = sm.with_server_name(name);
        }
        sm
    }
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read as _, Write};
    use std::net::TcpListener;
    use std::thread;

    use crate::http::ClientIdentity;

    use super::*;

    fn handle_json(
        listener: &TcpListener,
        status: &str,
        reply_body: &str,
        check: impl FnOnce(&str, &[String], &str),
    ) {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut req_line = String::new();
        reader.read_line(&mut req_line).unwrap();

        let mut content_length = 0usize;
        let mut headers = Vec::new();
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line).unwrap();
            if n == 0 || line == "\r\n" {
                break;
            }
            if let Some((k, v)) = line.split_once(':') {
                if k.trim().eq_ignore_ascii_case("content-length") {
                    content_length = v.trim().parse().unwrap_or(0);
                }
            }
            headers.push(line);
        }

        let mut body = vec![0u8; content_length];
        if content_length > 0 {
            reader.read_exact(&mut body).unwrap();
        }
        check(&req_line, &headers, &String::from_utf8_lossy(&body));

        let resp = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            reply_body.len(),
            reply_body
        );
        stream.write_all(resp.as_bytes()).unwrap();
    }

    #[test]
    fn public_users_and_authenticate_by_name_flow() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            handle_json(
                &listener,
                "200 OK",
                r#"[{"Id":"u-1","Name":"CinemaUser","HasPassword":true}]"#,
                |req, hdrs, _| {
                    assert!(req.starts_with("GET /Users/Public "));
                    assert!(hdrs
                        .iter()
                        .any(|h| h.contains("MediaBrowser Client=\"Beroe\"")));
                },
            );

            handle_json(
                &listener,
                "200 OK",
                r#"{"User":{"Id":"u-1","Name":"CinemaUser","PrimaryImageTag":"img-9"},"AccessToken":"tok-live-abc","ServerId":"srv-cinema"}"#,
                |req, _, body| {
                    assert!(req.starts_with("POST /Users/AuthenticateByName "));
                    let parsed: serde_json::Value = serde_json::from_str(body).unwrap();
                    assert_eq!(parsed["Username"], "CinemaUser");
                    assert_eq!(parsed["Pw"], "correct-horse");
                },
            );
        });

        let client = JellyfinHttpClient::new(
            format!("http://{addr}"),
            ClientIdentity::new("Smart TV", "device-abc"),
        )
        .unwrap();
        let auth = JellyfinAuthClient::new(client.clone()).with_server_name("Cinema Box");

        let public = auth.public_users().unwrap();
        assert_eq!(public.len(), 1);
        assert_eq!(public[0].name, "CinemaUser");
        assert!(public[0].has_password);

        let session = auth
            .authenticate_by_name("CinemaUser", "correct-horse")
            .unwrap();
        assert_eq!(session.user_id, "u-1");
        assert_eq!(session.server_id, "srv-cinema");
        assert_eq!(session.server_name, "Cinema Box");
        assert_eq!(session.access_token, "tok-live-abc");
        assert_eq!(client.access_token().as_deref(), Some("tok-live-abc"));

        server.join().unwrap();
    }

    #[test]
    fn quick_connect_state_machine_completes_full_lifecycle() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            handle_json(&listener, "200 OK", "true", |req, _, _| {
                assert!(req.starts_with("GET /QuickConnect/Enabled "));
            });
            handle_json(
                &listener,
                "200 OK",
                r#"{"Secret":"sec-777","Code":"482910","Authenticated":false}"#,
                |req, hdrs, _| {
                    assert!(req.starts_with("POST /QuickConnect/Initiate "));
                    assert!(hdrs
                        .iter()
                        .any(|h| h.to_ascii_lowercase().starts_with("content-length: 0")));
                },
            );
            handle_json(
                &listener,
                "200 OK",
                r#"{"Secret":"sec-777","Code":"482910","Authenticated":false}"#,
                |req, _, _| {
                    assert!(req.starts_with("GET /QuickConnect/Connect?secret=sec-777 "));
                },
            );
            handle_json(
                &listener,
                "200 OK",
                r#"{"Secret":"sec-777","Code":"482910","Authenticated":true}"#,
                |req, _, _| {
                    assert!(req.starts_with("GET /QuickConnect/Connect?secret=sec-777 "));
                },
            );
            handle_json(
                &listener,
                "200 OK",
                r#"{"User":{"Id":"tv-user-9","Name":"LivingRoom"},"AccessToken":"qc-token-888","ServerId":"srv-tv-1"}"#,
                |req, _, body| {
                    assert!(req.starts_with("POST /Users/AuthenticateWithQuickConnect "));
                    let parsed: serde_json::Value = serde_json::from_str(body).unwrap();
                    assert_eq!(parsed["Secret"], "sec-777");
                },
            );
        });

        let client = JellyfinHttpClient::new(
            format!("http://{addr}"),
            ClientIdentity::new("TV Client", "dev-qc-1"),
        )
        .unwrap();

        let mut observed_stages = Vec::new();
        let mut qc = QuickConnectStateMachine::new().with_server_name("Home Theater");

        let stage1 = qc
            .start_with_observer(&client, |st| observed_stages.push(st.clone()))
            .unwrap();
        assert_eq!(
            stage1,
            QuickConnectStage::WaitingForApproval {
                code: "482910".to_string(),
                secret: "sec-777".to_string(),
                poll_interval_ms: DEFAULT_QUICK_CONNECT_POLL_INTERVAL_MS,
            }
        );

        let stage2 = qc.poll(&client).unwrap();
        assert!(matches!(
            stage2,
            QuickConnectStage::WaitingForApproval { .. }
        ));

        let stage3 = qc
            .poll_with_observer(&client, |st| observed_stages.push(st.clone()))
            .unwrap();
        match stage3 {
            QuickConnectStage::Authenticated(session) => {
                assert_eq!(session.user_id, "tv-user-9");
                assert_eq!(session.username, "LivingRoom");
                assert_eq!(session.access_token, "qc-token-888");
                assert_eq!(session.server_name, "Home Theater");
            }
            other => panic!("expected Authenticated stage, got {other:?}"),
        }
        assert!(observed_stages
            .iter()
            .any(|s| matches!(s, QuickConnectStage::Initiating)));
        assert!(observed_stages
            .iter()
            .any(|s| matches!(s, QuickConnectStage::ExchangingSecret { .. })));
        assert_eq!(client.access_token().as_deref(), Some("qc-token-888"));

        server.join().unwrap();
    }

    #[test]
    fn validate_session_applies_saved_device_id_to_probe_and_client() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            handle_json(
                &listener,
                "200 OK",
                r#"{"Id":"u-42","Name":"ResumedUser","ServerId":"srv-99"}"#,
                |req, hdrs, _| {
                    assert!(req.starts_with("GET /Users/Me "));
                    assert!(hdrs.iter().any(|h| {
                        h.contains("DeviceId=\"saved-dev-999\"")
                            && h.contains("Token=\"tok-saved\"")
                    }));
                },
            );
        });

        let client = JellyfinHttpClient::new(
            "http://127.0.0.1:9",
            ClientIdentity::new("TV Client", "ephemeral-dev"),
        )
        .unwrap();

        let saved = AuthSession {
            server_id: "srv-99".to_string(),
            server_url: format!("http://{addr}"),
            server_name: "Home".to_string(),
            user_id: "u-42".to_string(),
            username: "OldName".to_string(),
            access_token: "tok-saved".to_string(),
            device_id: "saved-dev-999".to_string(),
            primary_image_tag: None,
            last_used_unix_ms: None,
        };

        let verified = validate_session(&client, &saved).unwrap();
        assert_eq!(verified.device_id, "saved-dev-999");
        assert_eq!(client.identity().device_id, "saved-dev-999");
        assert_eq!(client.access_token().as_deref(), Some("tok-saved"));

        server.join().unwrap();
    }
}
