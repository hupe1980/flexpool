//! The group: its voters, the signed envelope between them, the HTTP transport and the cluster
//! listener.
//!
//! factlog's Raft backend moves opaque bytes and authenticates nothing, so every message travels
//! in an envelope signed with the group key (the core's key, which already signs the journal)
//! under a context of its own, naming its sender, its recipient and the time it was sent. A node
//! passes a message to Raft only when the envelope verifies, is meant for it, comes from a voter
//! and is no more than 10 s off its own clock (034-rt-failover/SR-001). Peers are `https://`, or
//! `http://` to loopback (034-rt-failover/SR-004).

use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use factlog::raft::{RaftJournal, Transport};
use factlog::{PublicKey, Signature, SigningKey};
use flexpool_rt::{SIGNATURE_HEADER, from_hex};

/// The context every cluster message is signed under.
pub const CLUSTER_CONTEXT: &str = "flexpool.rt.cluster.v1";

/// How far a message's time may lie from the receiver's clock.
pub const SKEW: Duration = Duration::from_secs(10);

/// The default cluster listener: loopback, beside the status page's 8390.
pub const DEFAULT_LISTEN: &str = "127.0.0.1:8490";

const FROM: &str = "x-flexpool-from";
const TO: &str = "x-flexpool-to";
const AT: &str = "x-flexpool-at";

/// The largest message a node takes: a snapshot carries the whole journal.
const MAX_MESSAGE: usize = 64 * 1024 * 1024;

/// How long one message may take.
const MESSAGE_TIMEOUT: Duration = Duration::from_secs(5);

/// This node and its group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cluster {
    /// This node's id.
    pub node: u64,
    /// Every voter, this node included: id and the base URL of its cluster listener.
    pub voters: Vec<(u64, String)>,
    /// Where this node's cluster listener binds.
    pub listen: SocketAddr,
}

impl Cluster {
    /// The voter that forms the group on its first start: the lowest id.
    #[must_use]
    pub fn founder(&self) -> u64 {
        self.voters
            .iter()
            .map(|(id, _)| *id)
            .min()
            .unwrap_or(self.node)
    }

    /// Whether `id` is a voter.
    #[must_use]
    pub fn knows(&self, id: u64) -> bool {
        self.voters.iter().any(|(v, _)| *v == id)
    }
}

/// Whether `url` may carry what crosses a zone: https, or http to loopback.
#[must_use]
pub fn zone_url(url: &str) -> bool {
    if url.starts_with("https://") {
        return true;
    }
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let host = rest.split('/').next().unwrap_or_default();
    let host = host.rsplit_once(':').map_or(host, |(h, _)| h);
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

/// The voters from `cluster.peers` (`1=https://a:8490,2=…`); without peers, a group of one.
///
/// # Errors
/// Every problem, as sentences.
pub fn voters(peers: &str, node: u64, listen: SocketAddr) -> Result<Vec<(u64, String)>, String> {
    if peers.trim().is_empty() {
        return Ok(vec![(node, format!("http://{listen}"))]);
    }
    let mut out: Vec<(u64, String)> = Vec::new();
    for entry in peers.split(',').map(str::trim).filter(|e| !e.is_empty()) {
        let Some((id, url)) = entry.split_once('=') else {
            return Err(format!("{entry:?} is not id=url"));
        };
        let id: u64 = id
            .trim()
            .parse()
            .ok()
            .filter(|id| *id > 0)
            .ok_or_else(|| format!("{id:?} is not a node id (1, 2, 3 …)"))?;
        let url = url.trim().trim_end_matches('/');
        if !zone_url(url) {
            return Err(format!(
                "node {id} at {url}: https://, or http:// to loopback: the group's journal crosses the site network"
            ));
        }
        if out.iter().any(|(v, _)| *v == id) {
            return Err(format!("node {id} is named twice"));
        }
        out.push((id, url.to_owned()));
    }
    if !out.iter().any(|(v, _)| *v == node) {
        return Err(format!(
            "this node ({node}, cluster.node) is not among the peers"
        ));
    }
    out.sort_unstable_by_key(|(id, _)| *id);
    Ok(out)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The bytes an envelope's signature covers.
#[must_use]
pub fn signed_bytes(from: u64, to: u64, at_ms: u64, message: &[u8]) -> Vec<u8> {
    let mut out = format!("{from}\n{to}\n{at_ms}\n").into_bytes();
    out.extend_from_slice(message);
    out
}

/// Sends Raft messages to the other voters over HTTP, each in a signed envelope.
#[derive(Clone)]
pub struct HttpTransport {
    client: reqwest::Client,
    key: SigningKey,
    from: u64,
}

impl HttpTransport {
    /// A transport for node `from`, signing with the group key.
    ///
    /// # Errors
    /// The HTTP client cannot be built.
    pub fn new(from: u64, key: SigningKey) -> Result<Self, String> {
        let client = reqwest::Client::builder()
            .timeout(MESSAGE_TIMEOUT)
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self { client, key, from })
    }
}

impl Transport for HttpTransport {
    fn send(
        &self,
        to: u64,
        address: &str,
        message: Vec<u8>,
    ) -> impl Future<Output = io::Result<Vec<u8>>> + Send {
        let at = now_ms();
        let signature = self
            .key
            .sign(CLUSTER_CONTEXT, &signed_bytes(self.from, to, at, &message))
            .to_string();
        let request = self
            .client
            .post(format!("{}/raft", address.trim_end_matches('/')))
            .header(FROM, self.from)
            .header(TO, to)
            .header(AT, at)
            .header(SIGNATURE_HEADER, signature)
            .body(message);
        async move {
            let response = request.send().await.map_err(io::Error::other)?;
            if !response.status().is_success() {
                return Err(io::Error::other(format!(
                    "node {to} answered HTTP {}",
                    response.status().as_u16()
                )));
            }
            Ok(response.bytes().await.map_err(io::Error::other)?.to_vec())
        }
    }
}

/// Why a message is not passed to Raft.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// Its signature does not verify against the group key.
    Signature,
    /// It is meant for another node, or comes from a node outside the group.
    Address,
    /// Its time is more than [`SKEW`] off.
    Stale,
}

impl Refused {
    const fn status(self) -> StatusCode {
        match self {
            Self::Signature => StatusCode::UNAUTHORIZED,
            Self::Address | Self::Stale => StatusCode::BAD_REQUEST,
        }
    }
}

/// Checks an envelope: the sender, if it may pass (034-rt-failover/SR-001).
///
/// # Errors
/// Why it is refused.
pub fn admit(
    headers: &HeaderMap,
    message: &[u8],
    cluster: &Cluster,
    key: &PublicKey,
    now_ms: u64,
) -> Result<u64, Refused> {
    let number = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
    };
    let (Some(from), Some(to), Some(at)) = (number(FROM), number(TO), number(AT)) else {
        return Err(Refused::Signature);
    };
    let signature = headers
        .get(SIGNATURE_HEADER)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| from_hex::<64>(s).ok())
        .map(Signature::from_bytes)
        .ok_or(Refused::Signature)?;
    key.verify(
        CLUSTER_CONTEXT,
        &signed_bytes(from, to, at, message),
        &signature,
    )
    .map_err(|_| Refused::Signature)?;
    if to != cluster.node || !cluster.knows(from) || from == cluster.node {
        return Err(Refused::Address);
    }
    if now_ms.abs_diff(at) > u64::try_from(SKEW.as_millis()).unwrap_or(u64::MAX) {
        return Err(Refused::Stale);
    }
    Ok(from)
}

#[derive(Clone)]
struct Listener {
    journal: Arc<RaftJournal>,
    cluster: Arc<Cluster>,
    key: PublicKey,
}

async fn raft(State(l): State<Listener>, headers: HeaderMap, body: Bytes) -> Response {
    match admit(&headers, &body, &l.cluster, &l.key, now_ms()) {
        Ok(_) => l.journal.handle(&body[..]).await.into_response(),
        Err(why) => {
            tracing::warn!(?why, "a cluster message was refused");
            why.status().into_response()
        }
    }
}

/// The cluster listener's routes: `POST /raft`, nothing else, no operator sign-in (the envelope is
/// the authentication).
pub fn routes(journal: Arc<RaftJournal>, cluster: Cluster, key: PublicKey) -> Router {
    Router::new()
        .route("/raft", post(raft))
        .with_state(Listener {
            journal,
            cluster: Arc::new(cluster),
            key,
        })
        .layer(DefaultBodyLimit::max(MAX_MESSAGE))
}
