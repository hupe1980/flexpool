//! The market's outbox (027): offers, D-Prognoses and erasure confirmations reach every receiver
//! exactly as recorded, across restarts.
//!
//! 1. The exact bytes go to the spool (`<journal dir>/outbox/<sha256(id)>.json`): written, synced,
//!    renamed into place.
//! 2. The journal records the event as `owed`: id, type, `sha256:` of the bytes, receiver keys.
//!    Never the bytes (an erasure confirmation names a person, and the journal is never
//!    rewritten), never a URL (it may carry a credential).
//! 3. The durable pager delivers; each final outcome is recorded (`delivered`, `failed`), and the
//!    spool file goes once every receiver has the event.
//!
//! At start, [`Outbox::resume`] queues what is owed, refusing bytes that do not hash to the
//! record, lists what failed so a person can resend it, and removes spool files nothing owes.
//! In scenario mode nothing is recorded or sent.

use std::collections::HashSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use flexpool_alarms::{Body, Conflict, DeliveryError, Kind, Outcome};
use flexpool_service::problem::{ClientError, ErrorCode};
use flexpool_service::trace::Trace;
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::alarms::Alarms;
use crate::pager::{Audience, Delivery, Pager, Status};

/// Who writes the outbox's records.
pub const WRITER: &str = "flexpoold";

/// Why an event was not recorded; nothing left and nothing was recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// The id is already recorded (at Unix seconds); receivers would discard a second event
    /// under it (CE-1).
    Recorded(i64),
    /// [`crate::pager::MAX_PENDING`] deliveries wait.
    Full,
    /// The spool or the journal could not be written.
    Storage(String),
    /// No receiver is configured for the event's audience (028-umbrella-train/SR-001).
    NoReceiver(Audience),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Recorded(at) => write!(f, "already recorded on {}", rfc3339(*at)),
            Self::Full => write!(
                f,
                "{} events wait for their receivers",
                crate::pager::MAX_PENDING
            ),
            Self::Storage(_) => f.write_str("it could not be recorded"),
            Self::NoReceiver(a) => write!(f, "no receiver is configured for {a}"),
        }
    }
}

impl Refused {
    /// The refusal as the API answers it.
    #[must_use]
    pub fn client_error(&self, what: &str) -> ClientError {
        match self {
            Self::Recorded(at) => ClientError::new(
                ErrorCode::Conflict,
                format!(
                    "{what} was already sent on {}; a restart does not make it a draft again",
                    rfc3339(*at)
                ),
            ),
            Self::Full => ClientError::new(
                ErrorCode::Overloaded,
                format!(
                    "{what} was not sent: {} events wait for their receivers; resolve the failed deliveries first",
                    crate::pager::MAX_PENDING
                ),
            ),
            Self::NoReceiver(Audience::Market(domain)) => ClientError::new(
                ErrorCode::Conflict,
                format!(
                    "{what} was not sent: no market is configured for {domain}; add {domain}=<its market URL> to flex.markets and the secret its operator issued to flex.market_secrets"
                ),
            ),
            Self::NoReceiver(a) => ClientError::new(
                ErrorCode::Conflict,
                format!("{what} was not sent: no receiver is configured for {a}"),
            ),
            Self::Storage(e) => {
                // The cause stays in the log: an OS error may name a path.
                tracing::error!(error = %e, "{what} was not sent: the journal or the spool cannot be written");
                ClientError::new(
                    ErrorCode::Overloaded,
                    format!(
                        "{what} was not sent: it could not be recorded; the log names the cause"
                    ),
                )
            }
        }
    }
}

/// The outbox over a durable pager and the journal.
#[derive(Debug)]
pub struct Outbox {
    pager: Arc<Pager>,
    alarms: Arc<Alarms>,
    /// `None` in scenario mode: nothing is recorded.
    spool: Option<PathBuf>,
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn digest(body: &str) -> String {
    format!("sha256:{}", sha256_hex(body.as_bytes()))
}

fn rfc3339(t: i64) -> String {
    time::OffsetDateTime::from_unix_timestamp(t)
        .ok()
        .and_then(|t| {
            t.format(&time::format_description::well_known::Rfc3339)
                .ok()
        })
        .unwrap_or_default()
}

/// The spool file of an event: named by a hash, so an id never becomes a path.
fn spool_file(dir: &Path, event: &str) -> PathBuf {
    dir.join(format!("{}.json", sha256_hex(event.as_bytes())))
}

fn write_atomically(dir: &Path, path: &Path, body: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(body.as_bytes())?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)?;
    // The rename itself must survive a crash.
    std::fs::File::open(dir).and_then(|d| d.sync_all())
}

/// What a spool file holds, if it still hashes to `expected`.
fn spooled(path: &Path, expected: &str) -> Result<String, &'static str> {
    let body = std::fs::read_to_string(path).map_err(|_| "the spooled bytes are missing")?;
    if digest(&body) == expected {
        Ok(body)
    } else {
        Err("the spooled bytes do not match the journal")
    }
}

impl Outbox {
    /// The outbox over `pager` (durable), recording in `alarms`' journal. Without a journal
    /// file it records nothing: scenario mode (the start refuses webhooks without one, 027-durable-outbox/SR-001).
    pub fn new(pager: Arc<Pager>, alarms: Arc<Alarms>) -> Arc<Self> {
        let spool = alarms
            .journal_path()
            .map(|p| p.parent().unwrap_or_else(|| Path::new(".")).join("outbox"));
        let me = Arc::new(Self {
            pager: Arc::clone(&pager),
            alarms,
            spool,
        });
        let gauge = Arc::downgrade(&me);
        flexpool_service::metrics::gauge(
            "outbox_deliveries",
            "Market deliveries by state: pending, failed, delivered (since the start).",
            Box::new(move || {
                let Some(o) = gauge.upgrade() else {
                    return Vec::new();
                };
                let mut by = std::collections::BTreeMap::<String, f64>::new();
                for d in o.pager.deliveries() {
                    let state = serde_json::to_value(d.status)
                        .ok()
                        .and_then(|v| v.as_str().map(str::to_owned))
                        .unwrap_or_default();
                    *by.entry(state).or_default() += 1.0;
                }
                by.into_iter()
                    .map(|(s, n)| (vec![("state", s)], n))
                    .collect()
            }),
        );
        let weak = Arc::downgrade(&me);
        pager.on_outcome(Box::new(move |d| {
            if let Some(o) = weak.upgrade() {
                o.outcome(d);
            }
        }));
        me
    }

    /// Whether events are recorded (outside scenario mode).
    #[must_use]
    pub fn durable(&self) -> bool {
        self.spool.is_some()
    }

    /// Whether a receiver is configured for `audience`.
    #[must_use]
    pub fn reaches(&self, audience: &Audience) -> bool {
        !self.pager.receivers_for(audience).is_empty()
    }

    /// Records `event` as owed to the receivers of `audience`, and only to them, and queues it
    /// (028-umbrella-train/SR-001).
    ///
    /// # Errors
    /// [`Refused`]: no receiver for the audience, an id already recorded, a full outbox, or
    /// storage that cannot be written — then nothing is recorded or sent.
    pub fn emit(
        &self,
        event: &Value,
        audience: &Audience,
        trace: Option<Trace>,
    ) -> Result<(), Refused> {
        let body = event.to_string();
        let trace = trace.unwrap_or_default();
        let receivers = self.pager.receivers_for(audience);
        if receivers.is_empty() && self.spool.is_some() {
            return Err(Refused::NoReceiver(audience.clone()));
        }
        let Some(dir) = &self.spool else {
            // Scenario mode: logged as not sent.
            let _ = self.pager.queue_recorded(event, &body, &receivers, trace);
            return Ok(());
        };
        let id = event.get("id").and_then(Value::as_str).unwrap_or_default();
        if let Some((_, at)) = self.alarms.obligations().recorded(id) {
            return Err(Refused::Recorded(at));
        }
        if !self.pager.has_room(receivers.len()) {
            return Err(Refused::Full);
        }
        let path = spool_file(dir, id);
        write_atomically(dir, &path, &body).map_err(|e| Refused::Storage(e.to_string()))?;
        let owed = Body {
            kind: Some(Kind::Owed),
            event: Some(id.to_owned()),
            digest: Some(digest(&body)),
            receivers: Some(receivers.clone()),
            text: event.get("type").and_then(Value::as_str).map(str::to_owned),
            who: Some(WRITER.into()),
            ..Body::default()
        };
        if let Err(e) = self.alarms.record_delivery(owed) {
            let _ = std::fs::remove_file(&path);
            return Err(match e {
                DeliveryError::Conflict(Conflict::OtherBytes { .. }) => {
                    Refused::Recorded(self.recorded(id).unwrap_or_default())
                }
                other => Refused::Storage(other.to_string()),
            });
        }
        if self
            .pager
            .queue_recorded(event, &body, &receivers, trace)
            .is_err()
        {
            // Recorded, so not lost: the next start queues it.
            tracing::warn!(
                event = id,
                "outbox full after recording: the event waits for the next start"
            );
        }
        Ok(())
    }

    /// When `event` was first recorded, if ever.
    #[must_use]
    pub fn recorded(&self, event: &str) -> Option<i64> {
        self.alarms.obligations().recorded(event).map(|(_, at)| at)
    }

    /// Records a durable delivery's final outcome; removes the spool file once all have it.
    fn outcome(&self, d: &Delivery) {
        let Some(dir) = &self.spool else { return };
        let failed = d.status == Status::Failed;
        let body = Body {
            kind: Some(if failed {
                Kind::Failed
            } else {
                Kind::Delivered
            }),
            event: Some(d.event_id.clone()),
            receiver: Some(d.receiver.clone()),
            status: d.last_status,
            text: failed.then(|| {
                d.last_error
                    .clone()
                    .unwrap_or_else(|| "out of retries".into())
            }),
            who: Some(WRITER.into()),
            ..Body::default()
        };
        if failed {
            tracing::error!(
                event = d.event_id,
                receiver = d.receiver,
                reason = d.last_error,
                "delivery failed after the last retry: a person can resend it"
            );
        }
        if let Err(e) = self.alarms.record_delivery(body) {
            tracing::error!(event = d.event_id, receiver = d.receiver, error = %e, "the delivery's outcome was not recorded");
            return;
        }
        if self.alarms.obligations().get(&d.event_id).is_none() {
            let _ = std::fs::remove_file(spool_file(dir, &d.event_id));
        }
    }

    /// Queues everything the journal says is owed, lists what failed, and removes spool files
    /// nothing owes (027-durable-outbox/SR-001, 027-durable-outbox/SR-002, 027-durable-outbox/SR-003).
    pub fn resume(&self) {
        let Some(dir) = &self.spool else { return };
        let mut keep = HashSet::new();
        for o in self.alarms.obligations().open() {
            let path = spool_file(dir, &o.event);
            keep.insert(path.clone());
            let mut pending = Vec::new();
            for (key, outcome) in &o.receivers {
                match outcome {
                    Outcome::Pending => pending.push(key.clone()),
                    Outcome::Failed { status, reason } => {
                        self.pager.restore_failed(
                            &o.event,
                            &o.event_type,
                            key,
                            *status,
                            reason,
                            o.at,
                        );
                    }
                    Outcome::Delivered { .. } => {}
                }
            }
            if pending.is_empty() {
                continue;
            }
            let body = match spooled(&path, &o.digest) {
                Ok(b) => b,
                Err(reason) => {
                    tracing::error!(event = o.event, reason, "an owed event is not sent");
                    for key in &pending {
                        let _ = self.alarms.record_delivery(Body {
                            kind: Some(Kind::Failed),
                            event: Some(o.event.clone()),
                            receiver: Some(key.clone()),
                            text: Some(reason.into()),
                            who: Some(WRITER.into()),
                            ..Body::default()
                        });
                        self.pager
                            .restore_failed(&o.event, &o.event_type, key, None, reason, o.at);
                    }
                    continue;
                }
            };
            let event: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            match self
                .pager
                .queue_recorded(&event, &body, &pending, Trace::new())
            {
                Ok(missing) => {
                    for key in missing {
                        tracing::warn!(
                            event = o.event,
                            receiver = key,
                            "owed to a receiver no longer configured: not sent"
                        );
                        self.pager
                            .restore_waiting(&o.event, &o.event_type, &key, o.at);
                    }
                }
                Err(_) => tracing::error!(event = o.event, "outbox full at start: the event waits"),
            }
        }
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                let p = e.path();
                if !keep.contains(&p) {
                    tracing::info!(file = %p.display(), "removing a spool file nothing owes");
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
    }

    /// Resends a failed delivery: recorded as owed to that receiver again, same id and bytes.
    ///
    /// # Errors
    /// 404 unknown, 409 when it arrived, waits already, or cannot be sent as recorded, 503 when
    /// it cannot be recorded or the outbox is full.
    pub fn resend(&self, id: u64) -> Result<Delivery, ClientError> {
        let d =
            self.pager.find(id).filter(|d| d.durable).ok_or_else(|| {
                ClientError::new(ErrorCode::NotFound, format!("no delivery {id}"))
            })?;
        let conflict = |m: String| ClientError::new(ErrorCode::Conflict, m);
        let Some(dir) = &self.spool else {
            return Err(conflict("scenario mode: nothing is sent".into()));
        };
        let obligations = self.alarms.obligations();
        let o = obligations.get(&d.event_id);
        match o.and_then(|o| o.receivers.get(&d.receiver)) {
            None | Some(Outcome::Delivered { .. }) => {
                return Err(conflict(format!(
                    "event {} arrived at {}; nothing to resend",
                    d.event_id, d.url
                )));
            }
            Some(Outcome::Pending) => {
                return Err(conflict(format!(
                    "event {} is already waiting for {}",
                    d.event_id, d.url
                )));
            }
            Some(Outcome::Failed { .. }) => {}
        }
        let o = o.ok_or_else(|| conflict("nothing is owed".into()))?;
        let body = spooled(&spool_file(dir, &o.event), &o.digest)
            .map_err(|r| conflict(format!("{r}: it cannot be sent as recorded")))?;
        if !self.pager.has_room(1) {
            return Err(Refused::Full.client_error(&format!("event {}", o.event)));
        }
        self.alarms
            .record_delivery(Body {
                kind: Some(Kind::Owed),
                event: Some(o.event.clone()),
                digest: Some(o.digest.clone()),
                receivers: Some(vec![d.receiver.clone()]),
                text: Some(o.event_type.clone()),
                who: Some(WRITER.into()),
                ..Body::default()
            })
            .map_err(|e| {
                Refused::Storage(e.to_string()).client_error(&format!("event {}", o.event))
            })?;
        let event: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        let _ = self.pager.queue_recorded(
            &event,
            &body,
            std::slice::from_ref(&d.receiver),
            Trace::new(),
        );
        self.pager
            .deliveries()
            .into_iter()
            .find(|x| {
                x.event_id == d.event_id && x.receiver == d.receiver && x.status == Status::Pending
            })
            .ok_or_else(|| {
                ClientError::new(
                    ErrorCode::Internal,
                    "the resend was recorded but not queued",
                )
            })
    }

    /// The deliveries, pending first, then the log, newest first.
    #[must_use]
    pub fn deliveries(&self) -> Vec<Delivery> {
        self.pager.deliveries()
    }
}
