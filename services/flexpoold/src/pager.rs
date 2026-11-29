//! Paging (spec 006 US4): alarm transitions as CloudEvents 1.0, signed per Standard Webhooks, to
//! the configured webhooks: retried, logged, resendable, and never from the sandbox. Envelopes
//! come from the event catalogue ([`crate::events`]), so every page carries its `dataschema`,
//! classification and the deployment's `source`.
//!
//! - URLs come only from configuration and must be HTTPS (loopback may be HTTP); redirects are
//!   not followed (alarms/SR-005).
//! - Every request carries `webhook-id`, `webhook-timestamp` and a `v1` signature over
//!   `id.timestamp.body` with the configured secret (alarms/SR-006).
//! - At most 1,000 deliveries wait; the oldest is dropped and logged (alarms/SR-007).
//! - Each alarm starts a trace; the request carries a span of it in `traceparent` (CE-8).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use flexpool_alarms::Record;
use flexpool_rules::AlarmDef;
use flexpool_service::trace::{TRACEPARENT, Trace};
use serde::Serialize;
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

/// What the pager needs from the configuration.
#[derive(Clone)]
pub struct PagerConfig {
    /// Webhook URLs.
    pub urls: Vec<String>,
    /// Standard Webhooks secret (`whsec_…`).
    pub secret: String,
    /// Highest priority number sent (1 = only P1).
    pub max_priority: u8,
    /// Base URL of the desk for links in events.
    pub desk_url: Option<String>,
    /// Scenario mode: nothing is sent.
    pub sandbox: bool,
    /// The CloudEvents `source`: a URI naming this deployment (`events.source`, CE-1).
    pub source: String,
}

impl std::fmt::Debug for PagerConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Neither the secret nor the URLs (they often carry a credential) reach a log.
        f.debug_struct("PagerConfig")
            .field(
                "webhooks",
                &self.urls.iter().map(|u| redact(u)).collect::<Vec<_>>(),
            )
            .field("secret", &"‹redacted›")
            .field("max_priority", &self.max_priority)
            .field("sandbox", &self.sandbox)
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
    webhook: standardwebhooks::Webhook,
    client: reqwest::Client,
    state: Mutex<State>,
    wake: tokio::sync::Notify,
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
        if let Some(p) = cfg.urls.iter().find_map(|u| url_problem(u)) {
            return Err(p);
        }
        let webhook = standardwebhooks::Webhook::new(&cfg.secret)
            .map_err(|e| format!("alarms.webhook_secret: {e}"))?;
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(TIMEOUT)
            .user_agent(concat!("flexpoold/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| format!("cannot build the webhook client: {e}"))?;
        Ok(Arc::new(Self {
            cfg,
            webhook,
            client,
            state: Mutex::new(State::default()),
            wake: tokio::sync::Notify::new(),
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
        if priority > self.cfg.max_priority || self.cfg.urls.is_empty() {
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
                "{}/?view=meldungen&alarm={}",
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
        if self.cfg.urls.is_empty() {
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
        for url in &self.cfg.urls {
            st.next_id += 1;
            let mut d = Delivery {
                id: st.next_id,
                event_id: event_id.to_owned(),
                event_type: event_type.to_owned(),
                alarm: alarm.to_owned(),
                priority,
                url: redact(url),
                target: Target(url.clone()),
                status: Status::Pending,
                attempts: 0,
                last_status: None,
                last_error: None,
                next_at: Some(now()),
                created_at: now(),
                body: body.to_owned(),
                trace,
            };
            if self.cfg.sandbox {
                d.status = Status::NotSent;
                d.next_at = None;
                d.last_error = Some("scenario mode: nothing is sent".into());
                Self::log(&mut st, d);
                continue;
            }
            if st.pending.len() >= MAX_PENDING
                && let Some(mut old) = st.pending.pop_front()
            {
                tracing::warn!(
                    delivery = old.id,
                    alarm = old.alarm,
                    "pager queue full: dropping the oldest delivery"
                );
                old.status = Status::Dropped;
                old.next_at = None;
                Self::log(&mut st, old);
            }
            st.pending.push_back(d);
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
        self.cfg.urls.iter().map(|u| redact(u)).collect()
    }

    /// Whether scenario mode keeps everything unsent.
    #[must_use]
    pub fn sandbox(&self) -> bool {
        self.cfg.sandbox
    }

    /// Queues a logged delivery again (same event id, so receivers can deduplicate).
    pub fn resend(&self, id: u64) -> Option<Delivery> {
        let mut st = lock(&self.state);
        let found = st.log.iter().find(|d| d.id == id)?.clone();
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
        let signature = self
            .webhook
            .sign(&d.event_id, ts, d.body.as_bytes())
            .map_err(|e| (None, e.to_string()))?;
        let response = self
            .client
            .post(&d.target.0)
            .header("content-type", "application/cloudevents+json")
            .header("webhook-id", &d.event_id)
            .header("webhook-timestamp", ts.to_string())
            .header("webhook-signature", signature)
            .header(TRACEPARENT, d.trace.child().traceparent())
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

    async fn attempt(&self, mut d: Delivery) {
        d.attempts += 1;
        match self.send(&d).await {
            Ok(status) => {
                d.status = Status::Delivered;
                d.last_status = Some(status);
                d.last_error = None;
                d.next_at = None;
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
                        Self::log(&mut st, d);
                    }
                }
            }
        }
    }
}
