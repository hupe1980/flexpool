//! Request authentication (portfolio/SR-001…SR-003).
//!
//! - A peer inside `auth.trusted_networks` (default: loopback) is trusted — the desk on the host, or
//!   an authenticating proxy on the host.
//! - A request that was forwarded (`Forwarded`, `X-Forwarded-For`, `X-Real-IP`) is treated as remote
//!   even from loopback, unless it carries the identity header of the configured authenticating
//!   proxy (`auth.proxy_user_header`) and comes from a trusted peer.
//! - Every other request needs `Authorization: Bearer <token>` whose SHA-256 is configured in
//!   `auth.token_hashes`; comparison is constant-time. Only hashes are ever configured.
//!
//! `/healthz`, `/livez` and `/readyz` stay open for container health checks.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use http::{HeaderName, HeaderValue, StatusCode, header};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

/// The peer address of the connection a request arrived on (set by the server).
#[derive(Debug, Clone, Copy)]
pub struct PeerAddr(pub SocketAddr);

/// An IPv4 or IPv6 network in CIDR notation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cidr {
    net: IpAddr,
    prefix: u8,
}

impl std::fmt::Display for Cidr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.net, self.prefix)
    }
}

impl Cidr {
    /// Parses `10.0.0.0/8` or `::1/128` (a bare address is a host route).
    ///
    /// # Errors
    /// A sentence naming the problem.
    pub fn parse(s: &str) -> Result<Self, String> {
        let (addr, prefix) = s.trim().split_once('/').unwrap_or((s.trim(), ""));
        let net: IpAddr = addr
            .parse()
            .map_err(|_| format!("{s:?} is not an IP network like 10.0.0.0/8"))?;
        let max = if net.is_ipv4() { 32 } else { 128 };
        let prefix = if prefix.is_empty() {
            max
        } else {
            prefix
                .parse()
                .map_err(|_| format!("{s:?} has an invalid prefix"))?
        };
        if prefix > max {
            return Err(format!("{s:?}: prefix /{prefix} exceeds /{max}"));
        }
        Ok(Self { net, prefix })
    }

    /// Whether `ip` lies in this network (IPv4-mapped IPv6 addresses count as IPv4).
    #[must_use]
    pub fn contains(&self, ip: IpAddr) -> bool {
        let ip = match ip {
            IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
            v4 @ IpAddr::V4(_) => v4,
        };
        match (self.net, ip) {
            (IpAddr::V4(n), IpAddr::V4(a)) => {
                let mask = u32::MAX
                    .checked_shl(32 - u32::from(self.prefix))
                    .unwrap_or(0);
                u32::from(n) & mask == u32::from(a) & mask
            }
            (IpAddr::V6(n), IpAddr::V6(a)) => {
                let mask = u128::MAX
                    .checked_shl(128 - u32::from(self.prefix))
                    .unwrap_or(0);
                u128::from(n) & mask == u128::from(a) & mask
            }
            _ => false,
        }
    }
}

/// The default trusted networks: loopback only.
pub const LOOPBACK: &str = "127.0.0.0/8,::1/128";

/// Parses a comma-separated CIDR list.
///
/// # Errors
/// The first invalid entry.
pub fn parse_networks(s: &str) -> Result<Vec<Cidr>, String> {
    s.split(',')
        .filter(|p| !p.trim().is_empty())
        .map(Cidr::parse)
        .collect()
}

/// Parses a comma-separated list of SHA-256 hashes in hex.
///
/// # Errors
/// The first entry that is not 64 hex characters.
pub fn parse_hashes(s: &str) -> Result<Vec<[u8; 32]>, String> {
    s.split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|h| {
            let bytes: Option<Vec<u8>> = (0..h.len())
                .step_by(2)
                .map(|i| h.get(i..i + 2).and_then(|b| u8::from_str_radix(b, 16).ok()))
                .collect();
            bytes
                .and_then(|b| <[u8; 32]>::try_from(b).ok())
                .filter(|_| h.len() == 64)
                .ok_or_else(|| {
                    "a token hash must be 64 hex characters (SHA-256); use `flexpool token new`"
                        .to_owned()
                })
        })
        .collect()
}

/// SHA-256 of a token, in hex — what `auth.token_hashes` holds.
#[must_use]
pub fn hash_hex(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Authentication settings.
#[derive(Debug, Clone, Default)]
pub struct AuthConfig {
    /// SHA-256 hashes of accepted bearer tokens.
    pub token_hashes: Vec<[u8; 32]>,
    /// Peers trusted without a token (unless the request was forwarded).
    pub trusted: Vec<Cidr>,
    /// Identity header set by an authenticating proxy on a trusted peer.
    pub proxy_user_header: Option<HeaderName>,
    /// Host names answered to; `None` checks nothing (tests that build the config by hand).
    pub allowed_hosts: Option<Vec<String>>,
}

/// The default `http.allowed_hosts`: the names a browser uses for this machine.
pub const LOCAL_HOSTS: &str = "localhost,127.0.0.1,::1";

/// Parses `http.allowed_hosts`: lower-case names, ports and IPv6 brackets dropped.
#[must_use]
pub fn parse_hosts(s: &str) -> Vec<String> {
    s.split(',')
        .map(host_name)
        .filter(|h| !h.is_empty())
        .collect()
}

/// The host part of a `Host` value or a name: lower case, without port and IPv6 brackets.
fn host_name(h: &str) -> String {
    let h = h.trim().to_ascii_lowercase();
    if let Some(rest) = h.strip_prefix('[') {
        return rest.split(']').next().unwrap_or_default().to_owned();
    }
    // A bare IPv6 address has several colons and no port.
    if h.matches(':').count() > 1 {
        return h;
    }
    h.split(':').next().unwrap_or_default().to_owned()
}

const FORWARDING: [&str; 3] = ["forwarded", "x-forwarded-for", "x-real-ip"];

impl AuthConfig {
    /// Why a request must not be answered regardless of who sends it: a Host this daemon does not
    /// serve (DNS rebinding turns a foreign site into "loopback"), or a state-changing request a
    /// browser marks as cross-site.
    #[must_use]
    pub fn refuse_origin(&self, request: &Request) -> Option<String> {
        let allowed = self.allowed_hosts.as_ref();
        let host = request
            .headers()
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
            .or_else(|| request.uri().authority().map(|a| a.as_str().to_owned()))
            .map(|h| host_name(&h))
            .unwrap_or_default();
        if let Some(allowed) = allowed
            && !allowed.iter().any(|a| a == "*" || *a == host)
        {
            return Some(format!(
                "host {host:?} is not served here; add it to http.allowed_hosts if it should be"
            ));
        }
        let safe = matches!(
            *request.method(),
            http::Method::GET | http::Method::HEAD | http::Method::OPTIONS
        );
        if !safe {
            let site = request
                .headers()
                .get("sec-fetch-site")
                .and_then(|v| v.to_str().ok());
            if site == Some("cross-site") {
                return Some("a cross-site request may not change anything".into());
            }
            if let Some(origin) = request
                .headers()
                .get(header::ORIGIN)
                .and_then(|v| v.to_str().ok())
            {
                let origin_host = origin
                    .split("://")
                    .nth(1)
                    .map(host_name)
                    .unwrap_or_default();
                // Without an allow-list the request's own host is the only allowed origin: the
                // cross-site refusal never depends on configuration (review: book/SR-001).
                let ok = allowed.map_or(origin_host == host, |allowed| {
                    allowed.iter().any(|a| a == "*" || *a == origin_host)
                });
                if !ok {
                    return Some(format!("origin {origin:?} may not change anything here"));
                }
            }
        }
        None
    }

    fn trusted_peer(&self, peer: Option<SocketAddr>) -> bool {
        peer.is_some_and(|p| self.trusted.iter().any(|n| n.contains(p.ip())))
    }

    /// The fingerprint (first 8 hex digits) of the configured hash the request's token matches.
    fn token(&self, request: &Request) -> Option<String> {
        let token = request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))?;
        let digest = Sha256::digest(token.trim().as_bytes());
        // Check every hash so the time does not depend on which one matches.
        let matched = self.token_hashes.iter().fold(None, |found, h| {
            if bool::from(h.ct_eq(digest.as_slice())) {
                Some(h)
            } else {
                found
            }
        })?;
        Some(matched.iter().take(4).map(|b| format!("{b:02x}")).collect())
    }

    /// Who is calling, or `None` when the request may not proceed: the authenticating proxy's user,
    /// else `token:<fingerprint>`, else `local@<address>` for a trusted, unforwarded peer.
    #[must_use]
    pub fn identify(&self, peer: Option<SocketAddr>, request: &Request) -> Option<Identity> {
        let trusted = self.trusted_peer(peer);
        if trusted
            && let Some(h) = &self.proxy_user_header
            && let Some(user) = request
                .headers()
                .get(h)
                .and_then(|u| u.to_str().ok())
                .filter(|u| {
                    // Only printable text names a person in the journal; anything else is ignored.
                    !u.is_empty() && u.len() <= 128 && u.chars().all(|c| !c.is_control())
                })
        {
            return Some(Identity(user.to_owned()));
        }
        if let Some(fingerprint) = self.token(request) {
            return Some(Identity(format!("token:{fingerprint}")));
        }
        let forwarded = FORWARDING
            .iter()
            .any(|h| request.headers().contains_key(*h));
        match peer {
            Some(p) if trusted && !forwarded => Some(Identity(format!("local@{}", p.ip()))),
            _ => None,
        }
    }

    /// Whether `request` from `peer` may proceed.
    #[must_use]
    pub fn allows(&self, peer: Option<SocketAddr>, request: &Request) -> bool {
        self.identify(peer, request).is_some()
    }
}

/// Who made a request, as recorded in the alarm journal (set by [`authenticate`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity(pub String);

/// Middleware: refuses unauthenticated requests with `401` and `WWW-Authenticate: Bearer`.
pub async fn authenticate(
    State(auth): State<Arc<AuthConfig>>,
    request: Request,
    next: Next,
) -> Response {
    // Probes stay open for the orchestrator (OPS-1); /metrics is authenticated like the API.
    if matches!(request.uri().path(), "/healthz" | "/livez" | "/readyz") {
        return next.run(request).await;
    }
    if let Some(why) = auth.refuse_origin(&request) {
        return crate::problem::ClientError::new(crate::problem::ErrorCode::InvalidRequest, why)
            .into_response();
    }
    let peer = request.extensions().get::<PeerAddr>().map(|p| p.0);
    if let Some(identity) = auth.identify(peer, &request) {
        let mut request = request;
        request.extensions_mut().insert(identity);
        next.run(request).await
    } else {
        let mut response = StatusCode::UNAUTHORIZED.into_response();
        response.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            HeaderValue::from_static("Bearer realm=\"flexpool\""),
        );
        response
    }
}
