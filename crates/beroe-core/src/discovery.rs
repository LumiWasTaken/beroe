use std::collections::HashSet;
use std::fmt;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use beroe_models::{DiscoveredServer, PublicServerInfo, ServerEndpoint};

use crate::http::{ClientIdentity, HttpClientConfig, HttpError, JellyfinHttpClient};

pub const JELLYFIN_DISCOVERY_PORT: u16 = 7359;
pub const JELLYFIN_DISCOVERY_QUERY: &[u8] = b"Who is JellyfinServer?";
pub const DEFAULT_JELLYFIN_HTTP_PORT: u16 = 8096;
pub const DEFAULT_JELLYFIN_HTTPS_PORT: u16 = 8920;
pub const DEFAULT_DISCOVERY_TIMEOUT: Duration = Duration::from_millis(1_500);

const DISCOVERY_POLL_SLICE: Duration = Duration::from_millis(15);
const PROBE_CONNECT_TIMEOUT: Duration = Duration::from_millis(1_500);
const PROBE_READ_TIMEOUT: Duration = Duration::from_secs(3);
const PROBE_TOTAL_TIMEOUT: Duration = Duration::from_secs(4);
// Short grace window so higher-priority candidates (e.g. https://) can beat a faster http:// reply.
const PROBE_PRIORITY_GRACE: Duration = Duration::from_millis(200);

pub type DiscoveryResult<T> = Result<T, DiscoveryError>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiscoveryError {
    EmptyUrl,
    UnsupportedScheme {
        scheme: String,
    },
    InvalidAuthority {
        input: String,
        reason: String,
    },
    SocketIo {
        message: String,
    },
    Http(HttpError),
    MissingServerId {
        url: String,
    },
    ServerIdMismatch {
        url: String,
        expected: String,
        actual: String,
    },
    StartupWizardIncomplete {
        url: String,
        server_name: String,
    },
    Unreachable {
        input: String,
        attempts: Vec<String>,
    },
}

impl fmt::Display for DiscoveryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyUrl => write!(f, "empty server url"),
            Self::UnsupportedScheme { scheme } => write!(f, "unsupported url scheme '{scheme}'"),
            Self::InvalidAuthority { input, reason } => {
                write!(f, "invalid server url '{input}': {reason}")
            }
            Self::SocketIo { message } => write!(f, "udp discovery socket: {message}"),
            Self::Http(err) => write!(f, "{err}"),
            Self::MissingServerId { url } => write!(f, "missing server Id from {url}"),
            Self::ServerIdMismatch {
                url,
                expected,
                actual,
            } => write!(
                f,
                "server Id mismatch at {url}: expected '{expected}', got '{actual}'"
            ),
            Self::StartupWizardIncomplete { url, server_name } => {
                if server_name.is_empty() {
                    write!(f, "startup wizard incomplete at {url}")
                } else {
                    write!(f, "startup wizard incomplete on '{server_name}' ({url})")
                }
            }
            Self::Unreachable { input, attempts } => {
                if attempts.is_empty() {
                    write!(f, "unreachable server '{input}'")
                } else {
                    write!(f, "unreachable server '{input}': {}", attempts.join("; "))
                }
            }
        }
    }
}

impl std::error::Error for DiscoveryError {}

impl From<HttpError> for DiscoveryError {
    fn from(value: HttpError) -> Self {
        Self::Http(value)
    }
}

#[derive(Debug)]
pub struct UdpDiscoveryProbe {
    socket: UdpSocket,
    deadline: Instant,
    seen_keys: HashSet<String>,
    discovered: Vec<DiscoveredServer>,
}

impl UdpDiscoveryProbe {
    pub fn broadcast(timeout: Duration) -> DiscoveryResult<Self> {
        let target = SocketAddr::V4(SocketAddrV4::new(
            Ipv4Addr::BROADCAST,
            JELLYFIN_DISCOVERY_PORT,
        ));
        Self::with_targets(&[target], true, timeout)
    }

    pub fn with_targets(
        targets: &[SocketAddr],
        enable_broadcast: bool,
        timeout: Duration,
    ) -> DiscoveryResult<Self> {
        let bind_addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0));
        let socket = UdpSocket::bind(bind_addr).map_err(|err| DiscoveryError::SocketIo {
            message: format!("bind {bind_addr}: {err}"),
        })?;
        socket
            .set_nonblocking(true)
            .map_err(|err| DiscoveryError::SocketIo {
                message: format!("set_nonblocking: {err}"),
            })?;
        if enable_broadcast {
            socket
                .set_broadcast(true)
                .map_err(|err| DiscoveryError::SocketIo {
                    message: format!("set_broadcast: {err}"),
                })?;
        }

        let mut sent_any = false;
        let mut last_err: Option<io::Error> = None;
        for target in targets {
            match socket.send_to(JELLYFIN_DISCOVERY_QUERY, target) {
                Ok(_) => sent_any = true,
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => sent_any = true,
                Err(err) => last_err = Some(err),
            }
        }

        if !sent_any {
            if let Some(err) = last_err {
                return Err(DiscoveryError::SocketIo {
                    message: format!("send_to: {err}"),
                });
            }
        }

        Ok(Self {
            socket,
            deadline: Instant::now() + timeout,
            seen_keys: HashSet::new(),
            discovered: Vec::new(),
        })
    }

    /// Drains queued UDP discovery replies without blocking and returns newly seen servers.
    pub fn poll(&mut self) -> Vec<DiscoveredServer> {
        let mut newly_found = Vec::new();
        let mut buf = [0u8; 4096];

        loop {
            match self.socket.recv_from(&mut buf) {
                Ok((len, peer)) => {
                    if let Some(server) = parse_discovery_packet(&buf[..len], peer) {
                        let dedup_key = if !server.id.is_empty() {
                            format!("id:{}", server.id)
                        } else {
                            format!("addr:{}", server.address)
                        };
                        if self.seen_keys.insert(dedup_key) {
                            self.discovered.push(server.clone());
                            newly_found.push(server);
                        }
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => break,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }

        newly_found
    }

    #[inline]
    pub fn is_expired(&self) -> bool {
        Instant::now() >= self.deadline
    }

    #[inline]
    pub fn servers(&self) -> &[DiscoveredServer] {
        &self.discovered
    }

    #[inline]
    pub fn into_servers(self) -> Vec<DiscoveredServer> {
        self.discovered
    }
}

pub fn discover_lan_servers(timeout: Duration) -> DiscoveryResult<Vec<DiscoveredServer>> {
    let mut probe = UdpDiscoveryProbe::broadcast(timeout)?;
    collect_probe(&mut probe);
    Ok(probe.into_servers())
}

pub fn discover_servers_at(
    targets: &[SocketAddr],
    timeout: Duration,
) -> DiscoveryResult<Vec<DiscoveredServer>> {
    let is_broadcast = targets.iter().any(|addr| match addr {
        SocketAddr::V4(v4) => v4.ip().is_broadcast(),
        SocketAddr::V6(_) => false,
    });
    let mut probe = UdpDiscoveryProbe::with_targets(targets, is_broadcast, timeout)?;
    collect_probe(&mut probe);
    Ok(probe.into_servers())
}

fn collect_probe(probe: &mut UdpDiscoveryProbe) {
    loop {
        let _ = probe.poll();
        if probe.is_expired() {
            let _ = probe.poll();
            break;
        }
        let remaining = probe.deadline.saturating_duration_since(Instant::now());
        thread::sleep(remaining.min(DISCOVERY_POLL_SLICE));
    }
}

fn parse_discovery_packet(payload: &[u8], peer: SocketAddr) -> Option<DiscoveredServer> {
    let mut parsed: DiscoveredServer = serde_json::from_slice(payload).ok()?;
    parsed.id = parsed.id.trim().to_string();
    parsed.name = parsed.name.trim().to_string();
    if parsed.id.is_empty() {
        return None;
    }

    let raw_addr = parsed.address.trim();
    parsed.address = if raw_addr.is_empty() {
        match peer.ip() {
            IpAddr::V4(v4) => format!("http://{v4}:{DEFAULT_JELLYFIN_HTTP_PORT}"),
            IpAddr::V6(v6) => format!("http://[{v6}]:{DEFAULT_JELLYFIN_HTTP_PORT}"),
        }
    } else {
        normalize_server_url(raw_addr).ok()?
    };

    if parsed.name.is_empty() {
        parsed.name = extract_host_display(&parsed.address);
    }
    if parsed
        .endpoint_address
        .as_deref()
        .map(|s| s.trim().is_empty())
        .unwrap_or(true)
    {
        parsed.endpoint_address = Some(peer.to_string());
    }

    Some(parsed)
}

#[derive(Clone, Debug)]
struct ParsedUrlParts {
    explicit_scheme: Option<String>,
    host: String,
    port: Option<u16>,
    subpath: String,
}

/// Normalizes a server address into `http(s)://host[:port][/subpath]`, inferring scheme/port when omitted.
pub fn normalize_server_url(raw: &str) -> DiscoveryResult<String> {
    let parts = parse_server_url_parts(raw)?;
    let (scheme, effective_port) = match parts.explicit_scheme.as_deref() {
        Some(explicit) => (explicit, parts.port),
        None => infer_default_scheme_and_port(&parts.host, parts.port),
    };
    Ok(format_canonical_url(
        scheme,
        &parts.host,
        effective_port,
        &parts.subpath,
    ))
}

/// Returns ordered candidate URLs to probe; explicit `https://` is never downgraded to `http://`.
pub fn candidate_server_urls(raw: &str) -> DiscoveryResult<Vec<String>> {
    let parts = parse_server_url_parts(raw)?;
    if let Some(scheme) = parts.explicit_scheme.as_deref() {
        return Ok(vec![format_canonical_url(
            scheme,
            &parts.host,
            parts.port,
            &parts.subpath,
        )]);
    }

    let mut candidates = Vec::new();
    let mut push_unique = |scheme: &str, port: Option<u16>| {
        let url = format_canonical_url(scheme, &parts.host, port, &parts.subpath);
        if !candidates.contains(&url) {
            candidates.push(url);
        }
    };

    if let Some(port) = parts.port {
        if port == 443 || port == DEFAULT_JELLYFIN_HTTPS_PORT {
            push_unique("https", Some(port));
            push_unique("http", Some(port));
        } else {
            push_unique("http", Some(port));
            push_unique("https", Some(port));
        }
    } else if is_likely_local_host(&parts.host) {
        push_unique("http", Some(DEFAULT_JELLYFIN_HTTP_PORT));
        push_unique("https", Some(DEFAULT_JELLYFIN_HTTPS_PORT));
        push_unique("http", None);
        push_unique("https", None);
    } else {
        push_unique("https", None);
        push_unique("http", Some(DEFAULT_JELLYFIN_HTTP_PORT));
        push_unique("http", None);
    }

    Ok(candidates)
}

fn parse_server_url_parts(raw: &str) -> DiscoveryResult<ParsedUrlParts> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(DiscoveryError::EmptyUrl);
    }

    let without_fragment = trimmed.split('#').next().unwrap_or(trimmed).trim();
    let without_query = without_fragment
        .split('?')
        .next()
        .unwrap_or(without_fragment)
        .trim();
    if without_query.is_empty() {
        return Err(DiscoveryError::EmptyUrl);
    }

    let (explicit_scheme, remainder) =
        if let Some((scheme_part, after)) = without_query.split_once("://") {
            let lower_scheme = scheme_part.trim().to_ascii_lowercase();
            if lower_scheme != "http" && lower_scheme != "https" {
                return Err(DiscoveryError::UnsupportedScheme {
                    scheme: lower_scheme,
                });
            }
            (Some(lower_scheme), after)
        } else {
            (None, without_query)
        };

    if remainder.is_empty() || remainder.starts_with('/') {
        return Err(DiscoveryError::InvalidAuthority {
            input: raw.to_string(),
            reason: "missing host".to_string(),
        });
    }

    let (authority, raw_path) = match remainder.find('/') {
        Some(idx) => (&remainder[..idx], &remainder[idx..]),
        None => (remainder, ""),
    };

    if authority.contains('@') {
        return Err(DiscoveryError::InvalidAuthority {
            input: raw.to_string(),
            reason: "userinfo not allowed".to_string(),
        });
    }

    let (host, port) = parse_authority(authority, raw)?;
    Ok(ParsedUrlParts {
        explicit_scheme,
        host,
        port,
        subpath: normalize_subpath(raw_path),
    })
}

fn parse_authority(
    authority: &str,
    original_input: &str,
) -> DiscoveryResult<(String, Option<u16>)> {
    if authority.is_empty()
        || authority
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(DiscoveryError::InvalidAuthority {
            input: original_input.to_string(),
            reason: "invalid authority".to_string(),
        });
    }

    if authority.starts_with('[') {
        let Some(close_idx) = authority.find(']') else {
            return Err(DiscoveryError::InvalidAuthority {
                input: original_input.to_string(),
                reason: "unclosed ipv6 bracket".to_string(),
            });
        };
        let parsed_v6 = authority[1..close_idx].parse::<Ipv6Addr>().map_err(|_| {
            DiscoveryError::InvalidAuthority {
                input: original_input.to_string(),
                reason: "invalid ipv6 literal".to_string(),
            }
        })?;
        let trailing = &authority[close_idx + 1..];
        let port = if trailing.is_empty() {
            None
        } else if let Some(port_str) = trailing.strip_prefix(':') {
            Some(parse_port(port_str, original_input)?)
        } else {
            return Err(DiscoveryError::InvalidAuthority {
                input: original_input.to_string(),
                reason: "trailing ipv6 chars".to_string(),
            });
        };
        return Ok((format!("[{parsed_v6}]"), port));
    }

    if authority.bytes().filter(|&b| b == b':').count() > 1 {
        return Err(DiscoveryError::InvalidAuthority {
            input: original_input.to_string(),
            reason: "unbracketed ipv6 literal".to_string(),
        });
    }

    let (host_raw, port) = if let Some((h, p)) = authority.split_once(':') {
        (h, Some(parse_port(p, original_input)?))
    } else {
        (authority, None)
    };

    if host_raw.is_empty() {
        return Err(DiscoveryError::InvalidAuthority {
            input: original_input.to_string(),
            reason: "missing host".to_string(),
        });
    }

    Ok((host_raw.to_ascii_lowercase(), port))
}

fn parse_port(port_str: &str, original_input: &str) -> DiscoveryResult<u16> {
    let port: u16 = port_str
        .parse()
        .map_err(|_| DiscoveryError::InvalidAuthority {
            input: original_input.to_string(),
            reason: format!("invalid port '{port_str}'"),
        })?;
    if port == 0 {
        return Err(DiscoveryError::InvalidAuthority {
            input: original_input.to_string(),
            reason: "port out of range".to_string(),
        });
    }
    Ok(port)
}

fn normalize_subpath(raw_path: &str) -> String {
    if raw_path.is_empty() {
        return String::new();
    }

    let mut clean: Vec<&str> = raw_path
        .split('/')
        .filter(|seg| !seg.is_empty() && *seg != ".")
        .collect();
    if clean.is_empty() {
        return String::new();
    }

    // Strip trailing /web or /web/index.html copied from a Jellyfin Web browser bar.
    if clean.len() >= 2
        && clean[clean.len() - 2].eq_ignore_ascii_case("web")
        && (clean[clean.len() - 1].eq_ignore_ascii_case("index.html")
            || clean[clean.len() - 1].eq_ignore_ascii_case("index.htm"))
    {
        clean.truncate(clean.len() - 2);
    } else if clean
        .last()
        .is_some_and(|last| last.eq_ignore_ascii_case("web"))
    {
        clean.pop();
    }

    if clean.is_empty() {
        String::new()
    } else {
        format!("/{}", clean.join("/"))
    }
}

fn infer_default_scheme_and_port(
    host: &str,
    explicit_port: Option<u16>,
) -> (&'static str, Option<u16>) {
    if let Some(port) = explicit_port {
        if port == 443 || port == DEFAULT_JELLYFIN_HTTPS_PORT {
            ("https", Some(port))
        } else {
            ("http", Some(port))
        }
    } else if is_likely_local_host(host) {
        ("http", Some(DEFAULT_JELLYFIN_HTTP_PORT))
    } else {
        ("https", None)
    }
}

fn is_likely_local_host(host: &str) -> bool {
    if host.starts_with('[')
        || host == "localhost"
        || host.parse::<Ipv4Addr>().is_ok()
        || !host.contains('.')
    {
        return true;
    }
    let lower = host.to_ascii_lowercase();
    [".local", ".lan", ".home", ".internal", ".home.arpa"]
        .iter()
        .any(|sfx| lower.ends_with(sfx))
}

fn format_canonical_url(scheme: &str, host: &str, port: Option<u16>, subpath: &str) -> String {
    let omit_port = matches!(
        (scheme, port),
        ("http", Some(80)) | ("https", Some(443)) | (_, None)
    );
    match (omit_port, port) {
        (false, Some(p)) => format!("{scheme}://{host}:{p}{subpath}"),
        _ => format!("{scheme}://{host}{subpath}"),
    }
}

fn extract_host_display(url: &str) -> String {
    let after_scheme = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    after_scheme
        .split('/')
        .next()
        .unwrap_or(after_scheme)
        .to_string()
}

pub fn probe_public_server_info(client: &JellyfinHttpClient) -> DiscoveryResult<PublicServerInfo> {
    let mut info: PublicServerInfo = client.get_json("/System/Info/Public")?;
    info.id = info.id.trim().to_string();
    info.server_name = info.server_name.trim().to_string();
    info.version = info.version.trim().to_string();
    if info.id.is_empty() {
        return Err(DiscoveryError::MissingServerId {
            url: client.base_url(),
        });
    }
    Ok(info)
}

pub fn verify_server_with_client(
    client: &JellyfinHttpClient,
    expected_server_id: Option<&str>,
) -> DiscoveryResult<(ServerEndpoint, PublicServerInfo)> {
    let base_url = client.base_url();
    let info = probe_public_server_info(client)?;

    if let Some(expected) = expected_server_id.map(str::trim).filter(|s| !s.is_empty()) {
        if info.id != expected {
            return Err(DiscoveryError::ServerIdMismatch {
                url: base_url,
                expected: expected.to_string(),
                actual: info.id,
            });
        }
    }

    if info.startup_wizard_completed == Some(false) {
        return Err(DiscoveryError::StartupWizardIncomplete {
            url: base_url,
            server_name: info.server_name,
        });
    }

    let display_name = if info.server_name.is_empty() {
        extract_host_display(&base_url)
    } else {
        info.server_name.clone()
    };

    let endpoint = ServerEndpoint {
        id: Some(info.id.clone()),
        name: display_name,
        base_url,
        local_address: info
            .local_address
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        version: (!info.version.is_empty()).then(|| info.version.clone()),
        startup_wizard_completed: info.startup_wizard_completed,
        last_connected_unix_ms: Some(now_unix_ms()),
    };

    Ok((endpoint, info))
}

fn build_probe_http_config() -> HttpClientConfig {
    HttpClientConfig {
        connect_timeout: PROBE_CONNECT_TIMEOUT,
        read_timeout: PROBE_READ_TIMEOUT,
        write_timeout: PROBE_TOTAL_TIMEOUT,
        total_timeout: PROBE_TOTAL_TIMEOUT,
        ..HttpClientConfig::default()
    }
}

fn probe_single_candidate(
    candidate: &str,
    identity: &ClientIdentity,
    expected_server_id: Option<&str>,
    probe_config: HttpClientConfig,
) -> DiscoveryResult<(ServerEndpoint, PublicServerInfo)> {
    let client =
        JellyfinHttpClient::with_config(candidate.to_string(), identity.clone(), probe_config)?;
    verify_server_with_client(&client, expected_server_id)
}

pub fn verify_server_url(
    base_url: &str,
    identity: &ClientIdentity,
    expected_server_id: Option<&str>,
) -> DiscoveryResult<(ServerEndpoint, PublicServerInfo)> {
    let normalized = normalize_server_url(base_url)?;
    probe_single_candidate(
        &normalized,
        identity,
        expected_server_id,
        build_probe_http_config(),
    )
}

/// Races candidate normalized URLs concurrently and returns the highest-priority valid server.
pub fn connect_and_verify_server(
    raw_url: &str,
    identity: &ClientIdentity,
    expected_server_id: Option<&str>,
) -> DiscoveryResult<(ServerEndpoint, PublicServerInfo)> {
    let candidates = candidate_server_urls(raw_url)?;
    let probe_config = build_probe_http_config();

    if candidates.len() <= 1 {
        let Some(only) = candidates.first() else {
            return Err(DiscoveryError::EmptyUrl);
        };
        return probe_single_candidate(only, identity, expected_server_id, probe_config);
    }

    type CandidateProbeOutcome = DiscoveryResult<(ServerEndpoint, PublicServerInfo)>;

    let total = candidates.len();
    let expected_owned = expected_server_id.map(ToOwned::to_owned);
    let (tx, rx) = mpsc::channel::<(usize, String, CandidateProbeOutcome)>();

    for (idx, candidate) in candidates.iter().cloned().enumerate() {
        let tx_worker = tx.clone();
        let id_worker = identity.clone();
        let exp_worker = expected_owned.clone();
        thread::spawn(move || {
            let res =
                probe_single_candidate(&candidate, &id_worker, exp_worker.as_deref(), probe_config);
            let _ = tx_worker.send((idx, candidate, res));
        });
    }
    drop(tx);

    let mut slots: Vec<Option<(String, CandidateProbeOutcome)>> =
        (0..total).map(|_| None).collect();
    let mut received = 0usize;
    let mut grace_deadline: Option<Instant> = None;

    while received < total {
        let msg = if let Some(deadline) = grace_deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            match rx.recv_timeout(remaining) {
                Ok(m) => m,
                Err(_) => break,
            }
        } else {
            match rx.recv() {
                Ok(m) => m,
                Err(_) => break,
            }
        };

        received += 1;
        slots[msg.0] = Some((msg.1, msg.2));

        // Return early once every higher-priority slot ahead of a terminal result has settled,
        // avoiding stalls on lower-priority tarpitted ports.
        let mut all_prior_failed = true;
        let mut saw_ready_terminal = false;
        for slot in &slots {
            match slot {
                None => all_prior_failed = false,
                Some((_, Ok(_)))
                | Some((
                    _,
                    Err(
                        DiscoveryError::ServerIdMismatch { .. }
                        | DiscoveryError::StartupWizardIncomplete { .. },
                    ),
                )) => {
                    saw_ready_terminal = true;
                    if all_prior_failed {
                        break;
                    }
                }
                Some((_, Err(_))) => {}
            }
        }

        if all_prior_failed && saw_ready_terminal {
            break;
        }
        if saw_ready_terminal && grace_deadline.is_none() {
            grace_deadline = Some(Instant::now() + PROBE_PRIORITY_GRACE);
        }
    }

    let mut attempts = Vec::with_capacity(total);
    let mut fatal_err: Option<DiscoveryError> = None;

    for (idx, slot) in slots.into_iter().enumerate() {
        match slot {
            Some((_, Ok(verified))) => return Ok(verified),
            Some((
                _,
                Err(
                    err @ (DiscoveryError::ServerIdMismatch { .. }
                    | DiscoveryError::StartupWizardIncomplete { .. }),
                ),
            )) => {
                if fatal_err.is_none() {
                    fatal_err = Some(err);
                }
            }
            Some((cand, Err(err))) => attempts.push(format!("{cand}: {err}")),
            None => attempts.push(format!("{}: timed out", candidates[idx])),
        }
    }

    if let Some(err) = fatal_err {
        return Err(err);
    }

    Err(DiscoveryError::Unreachable {
        input: raw_url.trim().to_string(),
        attempts,
    })
}

pub fn verify_discovered_server(
    discovered: &DiscoveredServer,
    identity: &ClientIdentity,
) -> DiscoveryResult<(ServerEndpoint, PublicServerInfo)> {
    verify_server_url(&discovered.address, identity, Some(&discovered.id))
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    use super::*;

    #[test]
    fn normalizer_handles_schemes_ports_subpaths_and_web_suffixes() {
        let cases = [
            (
                "  https://Media.Example.COM/jellyfin/  ",
                "https://media.example.com/jellyfin",
            ),
            (
                "https://media.example.com:443/jellyfin/web/index.html#!/home",
                "https://media.example.com/jellyfin",
            ),
            (
                "media.example.com/subpath/",
                "https://media.example.com/subpath",
            ),
            ("192.0.2.42", "http://192.0.2.42:8096"),
            ("192.0.2.42:8096/jf/", "http://192.0.2.42:8096/jf"),
            (
                "[2001:db8::5]:8096/media",
                "http://[2001:db8::5]:8096/media",
            ),
        ];
        for (raw, expected) in cases {
            assert_eq!(normalize_server_url(raw), Ok(expected.to_string()));
        }

        for bad in ["[2001:db8:::bad]:8096", "[not-an-ipv6]:8096"] {
            assert!(matches!(
                normalize_server_url(bad),
                Err(DiscoveryError::InvalidAuthority { .. })
            ));
        }

        let v6_peer: SocketAddr = "[fe80::1]:7359".parse().unwrap();
        let parsed_v6 = parse_discovery_packet(
            br#"{"Id":"srv-v6","Name":"IPv6 Box","Address":null}"#,
            v6_peer,
        )
        .unwrap();
        assert_eq!(parsed_v6.address, "http://[fe80::1]:8096");
        assert!(matches!(
            normalize_server_url("ftp://media.example.com"),
            Err(DiscoveryError::UnsupportedScheme { .. })
        ));
    }

    #[test]
    fn candidate_urls_never_downgrade_explicit_https() {
        let explicit = candidate_server_urls("https://media.example.com/jellyfin/").unwrap();
        assert_eq!(explicit, vec!["https://media.example.com/jellyfin"]);

        let domain = candidate_server_urls("media.example.com/jellyfin").unwrap();
        assert_eq!(domain[0], "https://media.example.com/jellyfin");
        assert!(domain.contains(&"http://media.example.com:8096/jellyfin".to_string()));
    }

    #[test]
    fn nonblocking_udp_discovery_parses_and_deduplicates_jellyfin_responses() {
        let responder = UdpSocket::bind("127.0.0.1:0").unwrap();
        let responder_addr = responder.local_addr().unwrap();

        let server_thread = thread::spawn(move || {
            let mut buf = [0u8; 256];
            let (len, client_addr) = responder.recv_from(&mut buf).unwrap();
            assert_eq!(&buf[..len], JELLYFIN_DISCOVERY_QUERY);

            let _ = responder.send_to(b"not-json", client_addr);
            let reply = r#"{"Id":"srv-alpha-01","Name":"Theater Server","Address":"http://192.0.2.15:8096/"}"#;
            responder.send_to(reply.as_bytes(), client_addr).unwrap();
            responder.send_to(reply.as_bytes(), client_addr).unwrap();
        });

        let found = discover_servers_at(&[responder_addr], Duration::from_millis(200)).unwrap();
        server_thread.join().unwrap();

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "srv-alpha-01");
        assert_eq!(found[0].name, "Theater Server");
        assert_eq!(found[0].address, "http://192.0.2.15:8096");
    }

    #[test]
    fn verify_server_checks_subpath_health_and_expected_id() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server_thread = thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut req_line = String::new();
                reader.read_line(&mut req_line).unwrap();
                loop {
                    let mut line = String::new();
                    let n = reader.read_line(&mut line).unwrap();
                    if n == 0 || line == "\r\n" {
                        break;
                    }
                }
                assert!(req_line.starts_with("GET /jellyfin/System/Info/Public "));
                let body = r#"{"Id":"server-uuid-777","ServerName":"Living Room Media","Version":"10.9.11","ProductName":"Jellyfin Server","StartupWizardCompleted":true}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(resp.as_bytes()).unwrap();
            }
        });

        let identity = ClientIdentity::new("Test TV", "dev-01");
        let raw = format!("http://{addr}/jellyfin/");

        let (endpoint, info) = verify_server_url(&raw, &identity, Some("server-uuid-777")).unwrap();
        assert_eq!(endpoint.id.as_deref(), Some("server-uuid-777"));
        assert_eq!(endpoint.name, "Living Room Media");
        assert_eq!(endpoint.base_url, format!("http://{addr}/jellyfin"));
        assert_eq!(info.version, "10.9.11");

        let mismatch = verify_server_url(&raw, &identity, Some("different-id"));
        assert!(matches!(
            mismatch,
            Err(DiscoveryError::ServerIdMismatch { .. })
        ));

        server_thread.join().unwrap();
    }
}
