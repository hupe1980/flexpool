//! Erasure (umbrella N6, G7): acting on `erasure@1` from the roles that send flexpool a
//! household's references, and answering with a true `erasure@1` confirmation (`urn:open-utility-stack:erasure:1:confirmation`).
//!
//! 1. The event names the person by references; flexpool matches its own mappings only:
//!    a `unit` reference against an asset's id, SR-ID or TR-ID, a `metering-point` against
//!    its Marktlokation.
//! 2. A matched unit is excluded from every offer at once (it stops being processed).
//! 3. While the unit is still in the portfolio, nothing is confirmed: the portfolio is a
//!    reviewed file, so a person removes the row and restarts flexpoold. With
//!    `erasure.pending_file` set, the erasure waits there and is answered at the next start.
//! 4. Once no unit is left, the confirmation says what flexpool keeps ([`answer`]) and goes
//!    out through the market outbox; without one it is only recorded.
//!
//! [`answer`]: crate::profiles::erasure::answer

use std::collections::HashSet;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use flexibility::jiff::Timestamp;
use flexibility::jiff::civil::Date;
use flexpool_portfolio::Portfolio;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use utoipa::ToSchema;

use crate::events::{self, Inbound, consumed};
use crate::outbox::{Outbox, Refused};
use crate::pager::Audience;
use crate::profiles::erasure::{self, Action, Answer, Confirmation, Holding, Kind, Reference};

/// The delivery days of offers that named any of the given asset ids.
pub type Offered<'a> = &'a dyn Fn(&[String]) -> Vec<(String, Date)>;

/// The largest pending file read at start.
const MAX_PENDING_BYTES: u64 = 16 * 1024 * 1024;

/// What the erasure service needs from the configuration.
#[derive(Debug, Clone, Default)]
pub struct Settings {
    /// This system's name in confirmations (`consumer`).
    pub consumer: String,
    /// The CloudEvents `source` of confirmations.
    pub source: String,
    /// The alarm journal, searched for unit ids.
    pub journal: Option<PathBuf>,
    /// Where erasures that wait for a person are kept across restarts.
    pub pending_file: Option<PathBuf>,
}

/// Where one erasure stands.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ErasureView {
    /// The erasure event's id.
    pub erasure: String,
    /// Its source.
    pub source: String,
    /// The person's reference the confirmation names.
    pub subject: Reference,
    /// `action-required` or `confirmed`.
    pub status: &'static str,
    /// What a person must do first.
    pub actions: Vec<Action>,
    /// The confirmation, once true.
    pub confirmation: Option<Confirmation>,
}

#[derive(Debug, Default)]
struct ErasureState {
    excluded: HashSet<String>,
    records: Vec<ErasureView>,
}

/// The erasure service.
#[derive(Debug)]
pub struct Erasures {
    settings: Settings,
    portfolio: Arc<Portfolio>,
    outbox: Option<Arc<Outbox>>,
    state: Mutex<ErasureState>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn berlin_today(at: Timestamp) -> Date {
    flexibility::jiff::tz::TimeZone::get("Europe/Berlin").map_or_else(
        |_| {
            at.to_zoned_datetime(flexibility::jiff::tz::TimeZone::UTC)
                .date()
        },
        |tz| at.to_zoned_datetime(tz).date(),
    )
}

impl Erasures {
    /// The service over `portfolio`; confirmations go to `outbox`.
    #[must_use]
    pub fn new(
        settings: Settings,
        portfolio: Arc<Portfolio>,
        outbox: Option<Arc<Outbox>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            settings,
            portfolio,
            outbox,
            state: Mutex::new(ErasureState::default()),
        })
    }

    /// Whether an erasure excluded the asset from offers.
    #[must_use]
    pub fn excluded(&self, asset: &str) -> bool {
        lock(&self.state).excluded.contains(asset)
    }

    /// Every erasure received since the start, oldest first.
    #[must_use]
    pub fn records(&self) -> Vec<ErasureView> {
        lock(&self.state).records.clone()
    }

    /// The portfolio's assets a reference names.
    fn matching(&self, r: &Reference) -> Vec<String> {
        self.portfolio
            .assets()
            .filter(|a| match r.kind {
                Kind::Unit => {
                    a.id.as_str() == r.id
                        || a.sr_id.as_deref() == Some(&r.id)
                        || a.tr_id.as_deref() == Some(&r.id)
                }
                Kind::MeteringPoint => a.malo.as_deref() == Some(&r.id),
                _ => false,
            })
            .map(|a| a.id.to_string())
            .collect()
    }

    /// Asset ids the alarm journal names.
    fn in_journal(&self, ids: &[String]) -> Vec<String> {
        let Some(path) = &self.settings.journal else {
            return Vec::new();
        };
        let Ok(text) = crate::read_capped_utf8(path, flexpool_files::MAX_JOURNAL_BYTES) else {
            return Vec::new();
        };
        ids.iter()
            .filter(|id| text.contains(&format!("/{id}\"")) || text.contains(&format!("\"{id}\"")))
            .cloned()
            .collect()
    }

    /// Acts on one accepted `erasure@1` event; `offered` lists the delivery days of offers
    /// that named any of the given asset ids.
    ///
    /// # Errors
    /// A document `erasure@1` does not allow.
    pub fn on_erasure(&self, inbound: &Inbound, offered: Offered<'_>) -> Result<String, String> {
        self.act(inbound, offered, false)
    }

    /// `replayed`: the erasure comes back from the pending file after a restart; its `pending`
    /// answer was sent before.
    fn act(
        &self,
        inbound: &Inbound,
        offered: Offered<'_>,
        replayed: bool,
    ) -> Result<String, String> {
        let doc = erasure::read(inbound.data.clone()).map_err(|e| format!("erasure@1 {e}"))?;
        // A unit no longer in the portfolio is still known by id in offers and the journal.
        let mut ids: Vec<String> = Vec::new();
        let mut present: Vec<String> = Vec::new();
        for r in doc.ours() {
            let found = self.matching(r);
            if found.is_empty() && r.kind == Kind::Unit {
                ids.push(r.id.clone());
            }
            present.extend(found.iter().cloned());
            ids.extend(found);
        }
        ids.sort();
        ids.dedup();
        lock(&self.state).excluded.extend(present.iter().cloned());
        let mut holds: Vec<Holding> = present
            .iter()
            .map(|a| Holding::Portfolio { asset: a.clone() })
            .collect();
        holds.extend(
            offered(&ids)
                .into_iter()
                .map(|(asset, day)| Holding::Offer { asset, day }),
        );
        holds.extend(
            self.in_journal(&ids)
                .into_iter()
                .map(|asset| Holding::Journal { asset }),
        );
        let now =
            Timestamp::from_second(Timestamp::now().as_second()).unwrap_or(Timestamp::UNIX_EPOCH);
        let answer = erasure::answer(
            &doc,
            &inbound.id,
            &holds,
            &self.settings.consumer,
            now,
            berlin_today(now),
        )
        .map_err(|e| format!("erasure@1 {e}"))?;
        let mut view = ErasureView {
            erasure: inbound.id.clone(),
            source: inbound.source.clone(),
            subject: doc.subject.clone(),
            status: "action-required",
            actions: Vec::new(),
            confirmation: None,
        };
        let detail = match answer {
            Answer::Act(actions, pending) => {
                self.keep_pending(inbound);
                if !replayed {
                    self.confirm(inbound, &pending, false)?;
                }
                view.confirmation = Some(pending);
                let assets: Vec<String> = actions
                    .iter()
                    .map(|Action::RemoveFromPortfolio { asset }| asset.clone())
                    .collect();
                view.actions = actions;
                format!(
                    "excluded from offers; remove {} from the portfolio to confirm",
                    assets.join(", ")
                )
            }
            Answer::Confirm(c) => {
                let outcome = serde_json::to_value(c.outcome)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default();
                self.confirm(inbound, &c, true)?;
                view.status = "confirmed";
                view.confirmation = Some(c);
                format!("confirmed: {outcome}")
            }
        };
        let mut st = lock(&self.state);
        st.records
            .retain(|r| !(r.erasure == view.erasure && r.source == view.source));
        st.records.push(view);
        Ok(detail)
    }

    /// Sends `c`; a `final_answer` also closes the pending erasure. The `pending` answer has an
    /// id of its own, so consumers that deduplicate on `source` + `id` keep the final one.
    fn confirm(
        &self,
        inbound: &Inbound,
        c: &Confirmation,
        final_answer: bool,
    ) -> Result<(), String> {
        let suffix = if final_answer { "" } else { "/pending" };
        let mut id = format!("{}/{}{suffix}", inbound.id, self.settings.consumer);
        if id.chars().count() > 256 {
            let digest = Sha256::digest(inbound.id.as_bytes());
            id = format!(
                "sha256:{}/{}",
                digest
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>(),
                self.settings.consumer
            ) + suffix;
        }
        let event = events::envelope(events::Event {
            name: events::ERASURE_CONFIRMED,
            id: &id,
            source: &self.settings.source,
            subject: &c.subject.id,
            time: &c.done_at.to_string(),
            data: serde_json::to_value(c).map_err(|e| e.to_string())?,
            cause: Some(inbound.cause()),
            actor: Some(events::Actor::ServiceAccount(&inbound.source)),
            trace: Some(inbound.trace.unwrap_or_default()),
            in_home: false,
        })?;
        if let Some(outbox) = &self.outbox {
            match outbox.emit(&event, &Audience::Erasure, inbound.trace) {
                // Recorded before a restart: the confirmation is owed already (027).
                Ok(()) | Err(Refused::Recorded(_)) => {}
                // Nowhere to send it: only recorded, as without an outbox (028).
                Err(Refused::NoReceiver(_)) => {
                    tracing::warn!(
                        erasure = inbound.id,
                        "no erasure.webhooks: the confirmation is recorded, not sent"
                    );
                }
                Err(e) => {
                    if final_answer {
                        self.keep_pending(inbound);
                    }
                    return Err(format!("not confirmed: {e}"));
                }
            }
        }
        if final_answer {
            self.drop_pending(&inbound.source, &inbound.id);
        }
        tracing::info!(erasure = inbound.id, final_answer, "erasure confirmed");
        Ok(())
    }

    /// The pending event as it can be accepted again.
    fn pending_line(inbound: &Inbound) -> Value {
        let mut e = json!({"specversion": "1.0", "id": inbound.id, "source": inbound.source, "type": "flexpool.pending",
            "dataschema": consumed::ERASURE, "dataclassification": "confidential", "dataregulation": "GDPR",
            "datacategory": "standard", "data": inbound.data});
        if let (Some(c), Some(o)) = (&inbound.correlation_id, e.as_object_mut()) {
            o.insert("correlationid".into(), c.clone().into());
        }
        if let (Some(t), Some(o)) = (inbound.trace, e.as_object_mut()) {
            o.insert("traceparent".into(), t.traceparent().into());
        }
        e
    }

    fn read_pending(&self) -> Vec<Value> {
        let Some(path) = &self.settings.pending_file else {
            return Vec::new();
        };
        let Ok(text) = crate::read_capped_utf8(path, MAX_PENDING_BYTES) else {
            return Vec::new();
        };
        text.lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    fn write_pending(&self, lines: &[Value]) {
        let Some(path) = &self.settings.pending_file else {
            return;
        };
        let tmp = path.with_extension("tmp");
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        let written = std::fs::File::create(&tmp)
            .and_then(|mut f| f.write_all(text.as_bytes()).and_then(|()| f.sync_all()))
            .and_then(|()| std::fs::rename(&tmp, path));
        if let Err(e) = written {
            tracing::error!(error = %e, path = %path.display(), "cannot write the pending erasures");
        }
    }

    fn keep_pending(&self, inbound: &Inbound) {
        let mut lines = self.read_pending();
        let same = |l: &Value| {
            l.get("id").and_then(Value::as_str) == Some(&inbound.id)
                && l.get("source").and_then(Value::as_str) == Some(&inbound.source)
        };
        if !lines.iter().any(same) {
            lines.push(Self::pending_line(inbound));
            self.write_pending(&lines);
        }
    }

    fn drop_pending(&self, source: &str, id: &str) {
        let lines = self.read_pending();
        let keep: Vec<Value> = lines
            .iter()
            .filter(|l| {
                !(l.get("id").and_then(Value::as_str) == Some(id)
                    && l.get("source").and_then(Value::as_str) == Some(source))
            })
            .cloned()
            .collect();
        if keep.len() != lines.len() {
            self.write_pending(&keep);
        }
    }

    /// Answers the erasures that waited for a person, against the portfolio as it is now.
    pub fn resume(&self, offered: Offered<'_>) {
        for line in self.read_pending() {
            match events::accept(&line) {
                Ok(inbound) => match self.act(&inbound, offered, true) {
                    Ok(detail) => tracing::info!(erasure = inbound.id, detail, "pending erasure"),
                    Err(e) => tracing::error!(erasure = inbound.id, error = e, "pending erasure"),
                },
                Err(e) => tracing::error!(error = e, "unreadable pending erasure"),
            }
        }
    }
}

/// Erasures received since the start and where each stands.
#[utoipa::path(get, path = "/api/v1/erasures", tag = "erasure",
    responses((status = 200, description = "Every erasure", body = [ErasureView])),
    extensions(("x-mcp" = json!({"tool": "list_erasures", "level": "read"}))))]
async fn list(State(e): State<Arc<Erasures>>) -> Json<Vec<ErasureView>> {
    Json(e.records())
}

/// The erasure routes.
pub fn routes(erasures: Arc<Erasures>) -> Router {
    Router::new()
        .route("/api/v1/erasures", get(list))
        .with_state(erasures)
}

/// The erasure OpenAPI paths.
#[derive(utoipa::OpenApi)]
#[openapi(paths(list), components(schemas(ErasureView, Action, Reference, Kind, Confirmation, erasure::Outcome, erasure::Retained)),
    tags((name = "erasure", description = "erasure@1: acting on another role's erasure, and the confirmation (G7)")))]
pub struct ErasureDoc;

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests fail loudly")]

    use super::*;

    const TOML: &str = "[[owner]]\nid = \"h\"\nhousehold = true\n[[pool]]\nid = \"p\"\n[[technical_unit]]\nid = \"tu\"\npool = \"p\"\n";

    fn portfolio(rows: &str) -> Arc<Portfolio> {
        let csv =
            format!("id,kind,technical_unit,owner,rated_kw,energy_kwh,malo,sr_id,tr_id\n{rows}");
        Arc::new(flexpool_portfolio::parse(TOML, &csv).unwrap())
    }

    fn event(data: Value) -> Inbound {
        events::accept(&json!({"specversion": "1.0", "id": "er-1", "source": "https://estate.example/tenants/swm/ems",
            "type": "x", "dataschema": consumed::ERASURE, "dataclassification": "confidential", "dataregulation": "GDPR",
            "datacategory": "standard", "data": data}))
        .unwrap()
    }

    fn naming(kind: &str, id: &str) -> Value {
        json!({"profile": "erasure@1", "subject": {"kind": "party", "id": "p-1", "scheme": "esales"},
            "also_known_as": [{"kind": kind, "id": id}], "basis": "request", "erased_at": "2026-11-29T09:30:00Z"})
    }

    fn settings(dir: &std::path::Path) -> Settings {
        Settings {
            consumer: "flexpool".into(),
            source: "https://estate.example/tenants/swm/flexpool".into(),
            journal: None,
            pending_file: Some(dir.join("pending.jsonl")),
        }
    }

    /// 013-flex-market/SR-008: no confirmation while the unit is held; a true one after.
    #[test]
    fn a_unit_in_the_portfolio_is_excluded_and_waits_for_a_person() {
        let dir = tempfile::tempdir().unwrap();
        let e = Erasures::new(
            settings(dir.path()),
            portfolio("home-1-bat,battery,tu,h,8,10,50000000013,,\n"),
            None,
        );
        // Matched by its Marktlokation.
        let detail = e
            .on_erasure(&event(naming("metering-point", "50000000013")), &|_| {
                Vec::new()
            })
            .unwrap();
        assert!(detail.contains("remove home-1-bat"), "{detail}");
        assert!(e.excluded("home-1-bat"));
        assert_eq!(e.records()[0].status, "action-required");
        assert!(
            std::fs::read_to_string(dir.path().join("pending.jsonl"))
                .unwrap()
                .contains("er-1")
        );

        // After the person removed the row and restarted, the pending erasure is answered.
        let after = Erasures::new(settings(dir.path()), portfolio(""), None);
        let day = Date::new(2026, 12, 1).unwrap();
        after.resume(&|ids| ids.iter().map(|id| (id.clone(), day)).collect());
        let r = &after.records()[0];
        assert_eq!(r.status, "confirmed");
        let c = r.confirmation.as_ref().unwrap();
        assert_eq!(
            c.outcome,
            erasure::Outcome::NoneHeld,
            "the MaLo maps to nothing any more"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("pending.jsonl")).unwrap(),
            ""
        );
    }

    /// 013-flex-market/SR-008: a unit seen in an offer is retained for settlement.
    #[test]
    fn a_unit_id_seen_in_an_offer_is_retained_for_settlement() {
        let dir = tempfile::tempdir().unwrap();
        let e = Erasures::new(settings(dir.path()), portfolio(""), None);
        let day = Date::new(2026, 12, 1).unwrap();
        e.on_erasure(&event(naming("unit", "home-9-bat")), &|ids| {
            ids.iter().map(|id| (id.clone(), day)).collect()
        })
        .unwrap();
        let c = e.records()[0].confirmation.clone().unwrap();
        assert_eq!(c.outcome, erasure::Outcome::Retained);
        assert_eq!(c.consumer, "flexpool");
        assert_eq!(
            c.subject.id, "p-1",
            "the confirmation names the erasure's subject"
        );
    }
}
