//! Paging: alarm transitions as CloudEvents 1.0, signed per Standard Webhooks, to
//! the configured webhooks: retried, logged, resendable, and never from the sandbox. Envelopes
//! come from the event catalogue ([`crate::events`]), so every page carries its `dataschema`,
//! classification and the deployment's `source`.
//!
//! - URLs come only from configuration and must be HTTPS (loopback may be HTTP); redirects are
//!   not followed (alarms/SR-005).
//! - Every request carries `webhook-id`, `webhook-timestamp` and a `v1` signature over
//!   `id.timestamp.body` with the configured secret (alarms/SR-006).
//! - At most 1,000 deliveries wait. For pages the oldest is dropped and logged (alarms/SR-007);
//!   a durable pager (the market's outbox, 027) refuses a new event instead and reports every
//!   final outcome to [`crate::outbox`], which records it in the journal.
//! - Each alarm starts a trace; the request carries a span of it in `traceparent` (CE-8).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use flexpool_alarms::Record;
use flexpool_rules::AlarmDef;
use flexpool_service::trace::{TRACEPARENT, Trace};
use serde::Serialize;
use sha2::{Digest as _, Sha256};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use utoipa::ToSchema;

/// Seconds after each failure before the next attempt; then the delivery has failed.
pub const RETRIES: [u64; 8] = [5, 30, 120, 600, 1_800, 3_600, 7_200, 14_400];
/// Deliveries waiting at most.
pub const MAX_PENDING: usize = 1_000;
/// Finished deliveries kept for the log.
pub const MAX_LOG: usize = 200;
/// Per request.
pub const TIMEOUT: Duration = Duration::from_secs(10);
/// Deliveries in flight at once.
pub const PARALLEL: usize = 8;

/// Whom an event is for (028-umbrella-train/SR-001). An event is owed only to the receivers of its audience.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Audience {
    /// Alarm pages.
    Alarms,
    /// The market of the grid operator with this UFTP domain (lower case): its offers and
    /// D-Prognoses.
    Market(String),
    /// Erasure confirmations.
    Erasure,
}

impl Audience {
    /// The market of `domain`, compared without case.
    #[must_use]
    pub fn market(domain: &str) -> Self {
        Self::Market(domain.trim().to_ascii_lowercase())
    }
}

impl std::fmt::Display for Audience {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Alarms => f.write_str("alarm pages"),
            Self::Market(d) => write!(f, "the market of {d}"),
            Self::Erasure => f.write_str("erasure confirmations"),
        }
    }
}

/// One webhook receiver: where, signed with which secret, for whom.
#[derive(Clone)]
pub struct Receiver {
    /// The URL (it may carry a credential: never logged or journaled).
    pub url: String,
    /// Its Standard Webhooks secret (`whsec_…`).
    pub secret: String,
    /// Whom it receives events for.
    pub audience: Audience,
}

impl Receiver {
    /// One receiver per URL, all with `secret`, for `audience`.
    #[must_use]
    pub fn each(urls: &[String], secret: &str, audience: &Audience) -> Vec<Self> {
        urls.iter()
            .map(|url| Self {
                url: url.clone(),
                secret: secret.to_owned(),
                audience: audience.clone(),
            })
            .collect()
    }
}

impl std::fmt::Debug for Receiver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Receiver")
            .field("url", &redact(&self.url))
            .field("secret", &"‹redacted›")
            .field("audience", &self.audience)
            .finish()
    }
}

/// What the pager needs from the configuration.
#[derive(Clone)]
pub struct PagerConfig {
    /// The receivers, each with its own secret.
    pub receivers: Vec<Receiver>,
    /// Highest priority number sent (1 = only P1).
    pub max_priority: u8,
    /// Base URL of the desk for links in events.
    pub desk_url: Option<String>,
    /// Scenario mode: nothing is sent.
    pub sandbox: bool,
    /// The CloudEvents `source`: a URI naming this deployment (`events.source`, CE-1).
    pub source: String,
    /// The market's outbox (027): a full queue refuses instead of dropping, outcomes are
    /// reported to the hook.
    pub durable: bool,
}

impl std::fmt::Debug for PagerConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Neither the secret nor the URLs (they often carry a credential) reach a log.
        f.debug_struct("PagerConfig")
            .field("receivers", &self.receivers)
            .field("max_priority", &self.max_priority)
            .field("sandbox", &self.sandbox)
            .field("durable", &self.durable)
            .finish_non_exhaustive()
    }
}

/// A webhook URL as it may be shown: scheme and host only — paging services put their credential
/// in the path or the query.
#[must_use]
pub fn redact(url: &str) -> String {
    reqwest::Url::parse(url).map_or_else(
        |_| "‹invalid URL›".to_owned(),
        |u| format!("{}://{}/…", u.scheme(), u.host_str().unwrap_or_default()),
    )
}

/// A receiver's key: 16 hex characters of the SHA-256 of its URL — stable while the URL is,
/// and never revealing the credential a URL may carry (027-durable-outbox/SR-003).
#[must_use]
pub fn receiver_key(url: &str) -> String {
    Sha256::digest(url.as_bytes())
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The alarm id for a URL query (it may contain `+`, `&`, `#` …).
fn query_value(s: &str) -> String {
    s.bytes().fold(String::new(), |mut out, b| {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
        out
    })
}

/// A webhook URL that never shows its credential, not even in `Debug` output.
#[derive(Clone)]
struct Target(String);

impl std::fmt::Debug for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&redact(&self.0))
    }
}

/// Where a delivery stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    /// Waiting for its next attempt.
    Pending,
    /// Accepted by the receiver (2xx).
    Delivered,
    /// Out of retries.
    Failed,
    /// Not sent: scenario mode.
    NotSent,
    /// Dropped: too many deliveries waiting.
    Dropped,
}

/// Whom a delivery is for, as the desk shows it (028).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum AudienceKind {
    /// Alarm pages.
    Alarms,
    /// A grid operator's market (`operator` names it).
    Market,
    /// Erasure confirmations.
    Erasure,
}

impl Audience {
    fn view(&self) -> (AudienceKind, Option<String>) {
        match self {
            Self::Alarms => (AudienceKind::Alarms, None),
            Self::Market(d) => (AudienceKind::Market, Some(d.clone())),
            Self::Erasure => (AudienceKind::Erasure, None),
        }
    }
}

/// One event to one webhook.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Delivery {
    /// Delivery id.
    pub id: u64,
    /// The event's id (`webhook-id`; receivers deduplicate on it).
    pub event_id: String,
    /// `de.flexpool.alarm.raised` or `.cleared`.
    pub event_type: String,
    /// The alarm, or for another event its subject.
    pub alarm: String,
    /// Its priority; 0 for an event that is not an alarm.
    pub priority: u8,
    /// The webhook, as it may be shown (scheme and host).
    pub url: String,
    /// The receiver's key, as the journal names it.
    pub receiver: String,
    /// Whom the receiver takes events for; absent when it is no longer configured.
    pub audience: Option<AudienceKind>,
    /// For a market: the grid operator's UFTP domain.
    pub operator: Option<String>,
    /// Recorded in the journal (the market's outbox) rather than only held in memory.
    pub durable: bool,
    #[serde(skip)]
    target: Target,
    /// Status.
    pub status: Status,
    /// Attempts so far.
    pub attempts: u32,
    /// The receiver's last HTTP status.
    pub last_status: Option<u16>,
    /// The last error, in plain language.
    pub last_error: Option<String>,
    /// Next attempt, Unix seconds.
    pub next_at: Option<i64>,
    /// Created, Unix seconds.
    pub created_at: i64,
    #[serde(skip)]
    body: String,
    /// The trace the event started; each attempt sends a new span of it.
    #[serde(skip)]
    trace: Trace,
}

/// Called with a durable delivery once it is delivered or has failed.
pub type OutcomeHook = Box<dyn Fn(&Delivery) + Send + Sync>;

struct Hook(OnceLock<OutcomeHook>);

impl std::fmt::Debug for Hook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.get().is_some() {
            "Hook(set)"
        } else {
            "Hook(none)"
        })
    }
}

/// The durable queue is full: the event is refused, nothing waiting is dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Full;

#[derive(Debug, Default)]
struct State {
    pending: VecDeque<Delivery>,
    log: VecDeque<Delivery>,
    next_id: u64,
}

/// The pager: a queue of deliveries and the task that works it.
#[derive(Debug)]
pub struct Pager {
    cfg: PagerConfig,
    /// One signer per receiver, in `cfg.receivers`' order.
    signers: Vec<standardwebhooks::Webhook>,
    client: reqwest::Client,
    state: Mutex<State>,
    wake: tokio::sync::Notify,
    hook: Hook,
}

fn lock(m: &Mutex<State>) -> MutexGuard<'_, State> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn rfc3339(t: i64) -> String {
    OffsetDateTime::from_unix_timestamp(t)
        .ok()
        .and_then(|t| t.format(&Rfc3339).ok())
        .unwrap_or_default()
}

fn now() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}

/// Whether a webhook URL is acceptable: HTTPS, or HTTP to a loopback host (alarms/SR-005).
#[must_use]
pub fn url_problem(url: &str) -> Option<String> {
    let Ok(u) = reqwest::Url::parse(url) else {
        return Some(format!("{url:?} is not a URL"));
    };
    let Some(host) = u.host_str() else {
        return Some(format!("{url} has no host"));
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let loopback = host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    match u.scheme() {
        "https" => None,
        "http" if loopback => None,
        _ => Some(format!("{url} must be https:// (http:// only to loopback)")),
    }
}

impl Pager {
    /// A pager for `cfg`.
    ///
    /// # Errors
    /// An invalid secret or URL, or no TLS.
    pub fn new(cfg: PagerConfig) -> Result<Arc<Self>, String> {
        if let Some(p) = cfg.receivers.iter().find_map(|r| url_problem(&r.url)) {
            return Err(p);
        }
        let signers = cfg
            .receivers
            .iter()
            .map(|r| {
                standardwebhooks::Webhook::new(&r.secret)
                    .map_err(|e| format!("the secret for {} ({}): {e}", redact(&r.url), r.audience))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(TIMEOUT)
            .user_agent(concat!("flexpoold/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| format!("cannot build the webhook client: {e}"))?;
        Ok(Arc::new(Self {
            cfg,
            signers,
            client,
            state: Mutex::new(State::default()),
            wake: tokio::sync::Notify::new(),
            hook: Hook(OnceLock::new()),
        }))
    }

    /// Queues the event for a journal record (raised or cleared) of an alarm of type `def`;
    /// `in_home` when the alarm is about one unit in a home (personal data, CE-6).
    #[expect(clippy::too_many_arguments, reason = "one page is these facts")]
    pub fn page(
        &self,
        record: &Record,
        def: &AlarmDef,
        subject: &str,
        priority: u8,
        raised_at: i64,
        affected: u32,
        in_home: bool,
    ) {
        let Some(kind) = record.kind() else { return };
        let event_type = match kind {
            flexpool_alarms::Kind::Raised => crate::events::ALARM_RAISED,
            flexpool_alarms::Kind::Cleared => crate::events::ALARM_CLEARED,
            _ => return,
        };
        if priority > self.cfg.max_priority || self.cfg.receivers.is_empty() {
            return;
        }
        let alarm = record.body.alarm.clone().unwrap_or_default();
        let event_id = format!("{}-{}", &record.hash[..16], record.seq);
        let text = |t: &flexpool_rules::Texts| {
            serde_json::json!({
                "de": t.de.replace("{subject}", subject),
                "en": t.en.replace("{subject}", subject),
            })
        };
        let link = self.cfg.desk_url.as_deref().map(|base| {
            format!(
                "{}/?view=alarms&alarm={}",
                base.trim_end_matches('/'),
                query_value(&alarm)
            )
        });
        let mut data = serde_json::json!({
            "alarm": alarm,
            "priority": priority,
            "title": text(&def.title),
            "action": text(&def.action),
            "respond_minutes": def.respond_minutes,
            "since": rfc3339(raised_at),
            "affected": affected,
        });
        if let (Some(link), Some(d)) = (link, data.as_object_mut()) {
            d.insert("link".into(), link.into());
        }
        let trace = Trace::new();
        let built = crate::events::envelope(crate::events::Event {
            name: event_type,
            id: &event_id,
            source: &self.cfg.source,
            subject: &alarm,
            time: &rfc3339(record.body.at),
            data,
            cause: None,
            actor: None,
            trace: Some(trace),
            in_home,
        });
        let body = match built {
            Ok(e) => e.to_string(),
            Err(e) => {
                tracing::error!(alarm, error = %e, "alarm not paged: the event does not build");
                return;
            }
        };
        self.queue(&event_id, event_type, &alarm, priority, &body, trace);
    }

    /// Queues a built CloudEvent (from [`crate::events::envelope`]) for every configured
    /// webhook: the flexibility market's offers, erasure confirmations. `subject` is shown in
    /// the delivery log; priority filtering is for alarms only.
    pub fn enqueue(&self, event: &serde_json::Value, trace: Option<Trace>) {
        let attr = |name: &str| {
            event
                .get(name)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
        };
        if self.cfg.receivers.is_empty() {
            return;
        }
        let trace = trace.unwrap_or_default();
        self.queue(
            attr("id"),
            attr("type"),
            attr("subject"),
            0,
            &event.to_string(),
            trace,
        );
    }

    /// Sets the hook told about every final outcome of a durable delivery (once).
    pub fn on_outcome(&self, hook: OutcomeHook) {
        let _ = self.hook.0.set(hook);
    }

    /// The configured receivers' keys.
    #[must_use]
    pub fn receivers(&self) -> Vec<String> {
        self.cfg
            .receivers
            .iter()
            .map(|r| receiver_key(&r.url))
            .collect()
    }

    /// The keys of the receivers for `audience` (028-umbrella-train/SR-001).
    #[must_use]
    pub fn receivers_for(&self, audience: &Audience) -> Vec<String> {
        self.cfg
            .receivers
            .iter()
            .filter(|r| &r.audience == audience)
            .map(|r| receiver_key(&r.url))
            .collect()
    }

    /// Whether `n` more deliveries fit into a durable queue.
    #[must_use]
    pub fn has_room(&self, n: usize) -> bool {
        lock(&self.state).pending.len() + n <= MAX_PENDING
    }

    /// Queues the exact `body` of a recorded event for the receivers named by key (durable
    /// pager only). Receivers not configured any more are skipped and returned.
    ///
    /// # Errors
    /// [`Full`] when the deliveries would not fit; nothing is queued then.
    pub fn queue_recorded(
        &self,
        event: &serde_json::Value,
        body: &str,
        receivers: &[String],
        trace: Trace,
    ) -> Result<Vec<String>, Full> {
        let attr = |name: &str| {
            event
                .get(name)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
        };
        let urls: Vec<&String> = self
            .cfg
            .receivers
            .iter()
            .map(|r| &r.url)
            .filter(|u| receivers.contains(&receiver_key(u)))
            .collect();
        let missing = receivers
            .iter()
            .filter(|k| !urls.iter().any(|u| &&receiver_key(u) == k))
            .cloned()
            .collect();
        let mut st = lock(&self.state);
        if !self.cfg.sandbox && st.pending.len() + urls.len() > MAX_PENDING {
            return Err(Full);
        }
        for url in urls {
            let d = self.delivery(
                &mut st,
                attr("id"),
                attr("type"),
                attr("subject"),
                0,
                url,
                body,
                trace,
            );
            self.place(&mut st, d);
        }
        drop(st);
        self.wake.notify_one();
        Ok(missing)
    }

    /// Lists a durable delivery that failed before a restart, so a person can see it and resend.
    pub fn restore_failed(
        &self,
        event_id: &str,
        event_type: &str,
        receiver: &str,
        last_status: Option<u16>,
        reason: &str,
        at: i64,
    ) {
        self.restore(
            Status::Failed,
            event_id,
            event_type,
            receiver,
            last_status,
            reason,
            at,
        );
    }

    /// Lists a durable delivery still owed to a receiver that is no longer configured: it waits,
    /// unsent, until the receiver is configured again.
    pub fn restore_waiting(&self, event_id: &str, event_type: &str, receiver: &str, at: i64) {
        let reason = "waiting: the receiver is no longer configured";
        self.restore(
            Status::Pending,
            event_id,
            event_type,
            receiver,
            None,
            reason,
            at,
        );
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one listed delivery is these facts"
    )]
    fn restore(
        &self,
        status: Status,
        event_id: &str,
        event_type: &str,
        receiver: &str,
        last_status: Option<u16>,
        reason: &str,
        at: i64,
    ) {
        let found = self
            .cfg
            .receivers
            .iter()
            .find(|r| receiver_key(&r.url) == receiver);
        let url = found.map(|r| &r.url);
        let (audience, operator) = found.map(|r| r.audience.view()).unzip();
        let operator = operator.flatten();
        let mut st = lock(&self.state);
        st.next_id += 1;
        let d = Delivery {
            id: st.next_id,
            event_id: event_id.to_owned(),
            event_type: event_type.to_owned(),
            alarm: String::new(),
            priority: 0,
            url: url.map_or_else(|| "‹not configured›".to_owned(), |u| redact(u)),
            receiver: receiver.to_owned(),
            audience,
            operator,
            durable: true,
            target: Target(url.cloned().unwrap_or_default()),
            status,
            attempts: 0,
            last_status,
            last_error: Some(reason.to_owned()),
            next_at: None,
            created_at: at,
            body: String::new(),
            trace: Trace::default(),
        };
        Self::log(&mut st, d);
    }

    /// One logged delivery.
    #[must_use]
    pub fn find(&self, id: u64) -> Option<Delivery> {
        let st = lock(&self.state);
        st.pending
            .iter()
            .chain(st.log.iter())
            .find(|d| d.id == id)
            .cloned()
    }

    #[expect(clippy::too_many_arguments, reason = "one delivery is these facts")]
    fn delivery(
        &self,
        st: &mut State,
        event_id: &str,
        event_type: &str,
        alarm: &str,
        priority: u8,
        url: &str,
        body: &str,
        trace: Trace,
    ) -> Delivery {
        st.next_id += 1;
        let (audience, operator) = self
            .cfg
            .receivers
            .iter()
            .find(|r| r.url == url)
            .map(|r| r.audience.view())
            .unzip();
        Delivery {
            id: st.next_id,
            event_id: event_id.to_owned(),
            event_type: event_type.to_owned(),
            alarm: alarm.to_owned(),
            priority,
            url: redact(url),
            receiver: receiver_key(url),
            audience,
            operator: operator.flatten(),
            durable: self.cfg.durable,
            target: Target(url.to_owned()),
            status: Status::Pending,
            attempts: 0,
            last_status: None,
            last_error: None,
            next_at: Some(now()),
            created_at: now(),
            body: body.to_owned(),
            trace,
        }
    }

    /// Puts a new delivery in the queue, or in the log in scenario mode.
    fn place(&self, st: &mut State, mut d: Delivery) {
        if self.cfg.sandbox {
            d.status = Status::NotSent;
            d.next_at = None;
            d.last_error = Some("scenario mode: nothing is sent".into());
            Self::log(st, d);
            return;
        }
        if !self.cfg.durable
            && st.pending.len() >= MAX_PENDING
            && let Some(mut old) = st.pending.pop_front()
        {
            tracing::warn!(
                delivery = old.id,
                alarm = old.alarm,
                "pager queue full: dropping the oldest delivery"
            );
            old.status = Status::Dropped;
            old.next_at = None;
            Self::log(st, old);
        }
        st.pending.push_back(d);
    }

    fn queue(
        &self,
        event_id: &str,
        event_type: &str,
        alarm: &str,
        priority: u8,
        body: &str,
        trace: Trace,
    ) {
        let mut st = lock(&self.state);
        for url in self.cfg.receivers.iter().map(|r| &r.url) {
            let d = self.delivery(
                &mut st, event_id, event_type, alarm, priority, url, body, trace,
            );
            self.place(&mut st, d);
        }
        drop(st);
        self.wake.notify_one();
    }

    fn log(st: &mut State, d: Delivery) {
        if st.log.len() >= MAX_LOG {
            st.log.pop_back();
        }
        st.log.push_front(d);
    }

    /// Pending deliveries first, then the log, newest first.
    #[must_use]
    pub fn deliveries(&self) -> Vec<Delivery> {
        let st = lock(&self.state);
        st.pending
            .iter()
            .rev()
            .chain(st.log.iter())
            .cloned()
            .collect()
    }

    /// The configured webhooks, as they may be shown.
    #[must_use]
    pub fn urls(&self) -> Vec<String> {
        self.cfg.receivers.iter().map(|r| redact(&r.url)).collect()
    }

    /// The highest alarm priority paged (`alarms.webhook_priority`).
    #[must_use]
    pub const fn max_priority(&self) -> u8 {
        self.cfg.max_priority
    }

    /// Whether scenario mode keeps everything unsent.
    #[must_use]
    pub fn sandbox(&self) -> bool {
        self.cfg.sandbox
    }

    /// Queues a logged page again (same event id, so receivers can deduplicate). A durable
    /// delivery is resent through [`crate::outbox::Outbox::resend`], which records it first.
    pub fn resend(&self, id: u64) -> Option<Delivery> {
        let mut st = lock(&self.state);
        let found = st.log.iter().find(|d| d.id == id && !d.durable)?.clone();
        if self.cfg.sandbox {
            return Some(found);
        }
        st.next_id += 1;
        let d = Delivery {
            id: st.next_id,
            status: Status::Pending,
            attempts: 0,
            last_status: None,
            last_error: None,
            next_at: Some(now()),
            created_at: now(),
            ..found
        };
        if st.pending.len() >= MAX_PENDING
            && let Some(mut old) = st.pending.pop_front()
        {
            old.status = Status::Dropped;
            old.next_at = None;
            Self::log(&mut st, old);
        }
        st.pending.push_back(d.clone());
        drop(st);
        self.wake.notify_one();
        Some(d)
    }

    async fn send(&self, d: &Delivery) -> Result<u16, (Option<u16>, String)> {
        let ts = now();
        // Each receiver verifies with its own secret (028-umbrella-train/SR-002).
        let signer = self
            .cfg
            .receivers
            .iter()
            .zip(&self.signers)
            .find(|(r, _)| receiver_key(&r.url) == d.receiver)
            .map(|(_, w)| w)
            .ok_or((None, "the receiver is no longer configured".to_owned()))?;
        let signature = signer
            .sign(&d.event_id, ts, d.body.as_bytes())
            .map_err(|e| (None, e.to_string()))?;
        // An exported delivery span names the attempt in `traceparent` (028-umbrella-train/SR-006: its fields are
        // the event type and the receiver key, never the URL).
        let span = flexpool_service::telemetry::exporting().then(|| {
            let span =
                flexpool_service::telemetry::delivery_span(&d.event_type, &d.receiver, d.attempts);
            flexpool_service::telemetry::join(&span, &d.trace);
            span
        });
        let traceparent = match span.as_ref().and_then(flexpool_service::telemetry::span_id) {
            Some(span_id) => Trace { span_id, ..d.trace }.traceparent(),
            None => d.trace.child().traceparent(),
        };
        let result = self.post(d, ts, &signature, &traceparent).await;
        if let Some(span) = &span {
            let status = match &result {
                Ok(s) | Err((Some(s), _)) => Some(*s),
                Err((None, _)) => None,
            };
            if let Some(status) = status {
                span.record("http.response.status_code", status);
            }
        }
        result
    }

    async fn post(
        &self,
        d: &Delivery,
        ts: i64,
        signature: &str,
        traceparent: &str,
    ) -> Result<u16, (Option<u16>, String)> {
        let response = self
            .client
            .post(&d.target.0)
            .header("content-type", "application/cloudevents+json")
            .header("webhook-id", &d.event_id)
            .header("webhook-timestamp", ts.to_string())
            .header("webhook-signature", signature)
            .header(TRACEPARENT, traceparent)
            .body(d.body.clone())
            .send()
            .await
            // The error without the URL: it may carry the receiver's credential.
            .map_err(|e| (None, format!("no answer: {}", e.without_url())))?;
        let status = response.status().as_u16();
        if response.status().is_success() {
            Ok(status)
        } else if response.status().is_redirection() {
            Err((Some(status), format!("redirect ({status}) not followed")))
        } else {
            Err((Some(status), format!("the receiver answered {status}")))
        }
    }

    /// Works the queue until the task is dropped: due deliveries go out in parallel (at most
    /// [`PARALLEL`] at a time), so one dead receiver never holds up a page to a healthy one.
    pub async fn run(self: Arc<Self>) {
        loop {
            let due: Vec<Delivery> = {
                let mut st = lock(&self.state);
                let t = now();
                let (ready, waiting): (Vec<Delivery>, Vec<Delivery>) = st
                    .pending
                    .drain(..)
                    .partition(|d| d.next_at.is_some_and(|n| n <= t));
                st.pending = waiting.into();
                ready
            };
            if due.is_empty() {
                let wait = {
                    let st = lock(&self.state);
                    st.pending
                        .iter()
                        .filter_map(|d| d.next_at)
                        .min()
                        .map_or(60, |n| (n - now()).clamp(0, 60))
                };
                let wait = Duration::from_secs(u64::try_from(wait).unwrap_or(1).max(1));
                let _ = tokio::time::timeout(wait, self.wake.notified()).await;
                continue;
            }
            let mut set = tokio::task::JoinSet::new();
            for d in due {
                while set.len() >= PARALLEL {
                    let _ = set.join_next().await;
                }
                let me = Arc::clone(&self);
                set.spawn(async move { me.attempt(d).await });
            }
            while set.join_next().await.is_some() {}
        }
    }

    /// Tells the outbox about a durable delivery's final outcome.
    fn report(&self, d: &Delivery) {
        if d.durable
            && let Some(hook) = self.hook.0.get()
        {
            hook(d);
        }
    }

    async fn attempt(&self, mut d: Delivery) {
        d.attempts += 1;
        match self.send(&d).await {
            Ok(status) => {
                d.status = Status::Delivered;
                d.last_status = Some(status);
                d.last_error = None;
                d.next_at = None;
                self.report(&d);
                Self::log(&mut lock(&self.state), d);
            }
            Err((status, error)) => {
                tracing::warn!(
                    delivery = d.id,
                    url = d.url,
                    attempt = d.attempts,
                    "{error}"
                );
                d.last_status = status;
                d.last_error = Some(error);
                let mut st = lock(&self.state);
                match RETRIES.get(usize::try_from(d.attempts - 1).unwrap_or(usize::MAX)) {
                    Some(wait) => {
                        d.next_at = Some(now() + i64::try_from(*wait).unwrap_or(i64::MAX));
                        st.pending.push_back(d);
                    }
                    None => {
                        d.status = Status::Failed;
                        d.next_at = None;
                        drop(st);
                        self.report(&d);
                        Self::log(&mut lock(&self.state), d);
                    }
                }
            }
        }
    }
}
