//! The local flexibility market, aggregator side (umbrella FX3).
//!
//! A grid operator asks for flexibility on a congestion point (`flex-request@1`); flexpool
//! builds an offer from the batteries behind it ([`offer`]) as a **draft**; a person sends it
//! (`flex-offer@1`, never an agent: an offer commits money, AUT-3); the operator orders an
//! option (`flex-order@1`) and later settles it (`flex-settlement@1`), and flexpool recomputes
//! every settlement before accepting it ([`verify`]).
//!
//! Events arrive at `POST /api/v1/events`, signed with Standard Webhooks and behind the
//! daemon's authentication (G8). They are selected by `dataschema` alone (G2), refused without
//! a known classification (CE-6), and deduplicated on the authenticated sender, `source` and `id`
//! (CE-1); the sender is the key of the secret whose signature verified. Requests, drafts and
//! verdicts are held in memory; what was sent is in the journal ([`crate::outbox`]).

pub mod offer;
pub mod verify;

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use flexibility::jiff::Timestamp;
use flexpool_core::AssetId;
use flexpool_portfolio::{AssetKind, Portfolio};
use flexpool_service::auth::Identity;
use flexpool_service::problem::{ClientError, ErrorCode};
use flexpool_service::trace::Trace;
use rust_decimal::Decimal;
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;

use crate::events::{self, Inbound, consumed};
use crate::outbox::{Outbox, Refused};
use crate::pager::Audience;
use crate::profiles::flex::{self, Baseline, FlexOffer, FlexOrder, FlexRequest};
use crate::telemetry::Telemetry;
use verify::{Inputs, Verdict};

/// The highest D-Prognosis revision tried for one congestion point, day and grid operator.
const MAX_REVISION: u64 = 10_000;

/// The largest request body of inbound events.
pub const MAX_EVENTS_BYTES: usize = 1024 * 1024;

/// What the market needs from the configuration.
#[derive(Debug, Clone)]
pub struct Settings {
    /// Our UFTP domain, the sender of our offers.
    pub domain: String,
    /// EUR per MWh of offered energy.
    pub price_per_mwh: Decimal,
    /// The smallest share the grid operator may order.
    pub min_activation_factor: Decimal,
    /// The CloudEvents `source` of what we emit.
    pub source: String,
}

/// Where an offer stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum OfferStatus {
    /// Built, waiting for a person to send it.
    Draft,
    /// Sent to the grid operator.
    Sent,
    /// Taken back before sending: its request was superseded, or nothing fits without an
    /// erased unit.
    Withdrawn,
}

/// Where a request stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum RequestStatus {
    /// Valid: its draft can be sent.
    Open,
    /// Past its expiration.
    Expired,
    /// A higher revision replaced it.
    Superseded,
}

/// The most entries of each kind the market keeps; the oldest closed go first (SR-009).
pub const MAX_ENTRIES: usize = 500;
/// The authenticated sender's key, `source` and `id`: what an inbound event is deduplicated on.
type SeenKey = (String, String, String);

/// The most (sender, `source`, `id`) keys remembered for deduplication.
pub const MAX_SEEN: usize = 10_000;

#[derive(Debug, Clone)]
struct RequestRecord {
    seq: u64,
    doc: FlexRequest,
    superseded_by: Option<String>,
    event_id: String,
    source: String,
    correlation_id: String,
    trace: Option<Trace>,
    received_at: String,
    offer: Option<String>,
    nothing: Option<String>,
}

#[derive(Debug, Clone)]
struct OfferRecord {
    seq: u64,
    request: String,
    doc: FlexOffer,
    event: Value,
    trace: Option<Trace>,
    status: OfferStatus,
    sent_by: Option<String>,
    sent_at: Option<String>,
    /// When it was drafted (retention counts from its year).
    created: Timestamp,
    /// The pool plan per ISP of the request.
    prognosis: Vec<(u32, i64)>,
    /// The `flex-prognosis@1` sent with it: message id and revision.
    sent_prognosis: Option<(String, u64)>,
    split: Vec<(String, Vec<(u32, i64)>)>,
    share: i64,
}

/// A `flex-prognosis@1` sent: what the grid operator settles `dprognosis@1` against.
#[derive(Debug, Clone)]
struct SentPrognosis {
    seq: u64,
    id: String,
    revision: u64,
    per_isp: Vec<(u32, i64)>,
}

#[derive(Debug, Clone)]
struct OrderRecord {
    seq: u64,
    doc: FlexOrder,
    event_id: String,
    source: String,
    received_at: String,
}

#[derive(Debug, Clone)]
struct SettlementRecord {
    event_id: String,
    source: String,
    client_reference: String,
    received_at: String,
    verdict: Verdict,
}

#[derive(Debug, Default)]
struct MarketState {
    next: u64,
    seen: HashSet<SeenKey>,
    seen_order: std::collections::VecDeque<SeenKey>,
    requests: BTreeMap<String, RequestRecord>,
    offers: BTreeMap<String, OfferRecord>,
    orders: BTreeMap<String, OrderRecord>,
    settlements: Vec<SettlementRecord>,
    /// Sent prognoses per congestion point, day and grid operator, in order.
    prognoses: BTreeMap<(String, String, String), Vec<SentPrognosis>>,
}

/// The market: state, the units it offers from, and where its events go.
pub struct Market {
    settings: Settings,
    portfolio: Arc<Portfolio>,
    telemetry: Option<Arc<Telemetry>>,
    outbox: Option<Arc<Outbox>>,
    /// Inbound secrets with the key that names their sender.
    inbound: Vec<(String, standardwebhooks::Webhook)>,
    erasure: Option<Arc<crate::erasure::Erasures>>,
    sandbox: bool,
    /// The sandbox DSO's secret: it signs with it, the endpoint verifies it (SR-012).
    sandbox_key: Option<standardwebhooks::Webhook>,
    state: Mutex<MarketState>,
    /// The Fahrplan acceptance, attached when the book exists (050).
    fahrplan: std::sync::OnceLock<Arc<crate::fahrplan::Acceptance>>,
}

impl std::fmt::Debug for Market {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Market")
            .field("domain", &self.settings.domain)
            .field("inbound_secrets", &self.inbound.len())
            .finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A D-Prognosis: whole watts per ISP.
pub type Prognosis = Vec<(u32, i64)>;
/// An order of ours, its D-Prognosis and the measured power per ISP it covers.
pub type SettlementInput = (FlexOrder, Prognosis, Vec<(u32, Option<i64>)>);

/// A fresh `whsec_` secret for the sandbox DSO; never written anywhere.
fn sandbox_key() -> Option<standardwebhooks::Webhook> {
    use base64::Engine as _;
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).ok()?;
    let secret = base64::engine::general_purpose::STANDARD.encode(bytes);
    standardwebhooks::Webhook::new(&format!("whsec_{secret}")).ok()
}

impl MarketState {
    /// The D-Prognosis an order settles against: the one it names, or the highest revision
    /// sent to its grid operator for the congestion point and day before the order arrived.
    fn baseline(&self, order: &FlexOrder, order_seq: u64) -> Option<&SentPrognosis> {
        let m = &order.market;
        if let Some(Baseline::DPrognosis(id)) = &order.baseline {
            return self.prognoses.values().flatten().find(|p| &p.id == id);
        }
        self.prognoses
            .get(&(
                m.congestion_point.clone(),
                m.period.date.clone(),
                m.sender.clone(),
            ))?
            .iter()
            .filter(|p| p.seq < order_seq)
            .max_by_key(|p| p.revision)
    }

    fn seq(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn remember(&mut self, key: SeenKey) {
        if self.seen.insert(key.clone()) {
            self.seen_order.push_back(key);
        }
        while self.seen_order.len() > MAX_SEEN {
            if let Some(old) = self.seen_order.pop_front() {
                self.seen.remove(&old);
            }
        }
    }

    /// Drops the oldest closed entries of each kind beyond [`MAX_ENTRIES`]; a draft and its
    /// request stay while they are open.
    fn prune(&mut self) {
        fn oldest<K: Clone + Ord, V>(
            map: &std::collections::BTreeMap<K, V>,
            seq: impl Fn(&V) -> u64,
            closed: impl Fn(&V) -> bool,
        ) -> Vec<K> {
            let excess = map.len().saturating_sub(MAX_ENTRIES);
            let mut c: Vec<(u64, K)> = map
                .iter()
                .filter(|(_, v)| closed(v))
                .map(|(k, v)| (seq(v), k.clone()))
                .collect();
            c.sort();
            c.into_iter().take(excess).map(|(_, k)| k).collect()
        }
        for k in oldest(&self.offers, |o| o.seq, |o| o.status != OfferStatus::Draft) {
            self.offers.remove(&k);
        }
        let offers = &self.offers;
        for k in oldest(
            &self.requests,
            |r| r.seq,
            |r| r.offer.as_ref().is_none_or(|o| !offers.contains_key(o)),
        ) {
            self.requests.remove(&k);
        }
        for k in oldest(&self.orders, |o| o.seq, |_| true) {
            self.orders.remove(&k);
        }
        let excess = self.settlements.len().saturating_sub(MAX_ENTRIES);
        self.settlements.drain(..excess);
    }
}

/// What happened to one inbound event.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Outcome {
    /// The event's `id`, if it had one.
    pub id: Option<String>,
    /// `accepted`, `duplicate`, `unchanged` (received, changes nothing) or `refused`.
    pub outcome: &'static str,
    /// What flexpool did, or why it refused.
    pub detail: String,
}

impl Outcome {
    fn accepted(id: &str, detail: impl Into<String>) -> Self {
        Self {
            id: Some(id.into()),
            outcome: "accepted",
            detail: detail.into(),
        }
    }
    fn refused(id: Option<&str>, detail: impl Into<String>) -> Self {
        Self {
            id: id.map(str::to_owned),
            outcome: "refused",
            detail: detail.into(),
        }
    }
}

/// `POST /api/v1/events`: what happened to each event.
#[derive(Debug, Serialize, ToSchema)]
pub struct Outcomes {
    /// One per event, in order.
    pub events: Vec<Outcome>,
}

impl Market {
    /// The market over `portfolio`; offers go to `outbox`, inbound events are verified with
    /// `inbound` secrets (none: the endpoint refuses every event).
    #[must_use]
    pub fn new(
        settings: Settings,
        portfolio: Arc<Portfolio>,
        telemetry: Option<Arc<Telemetry>>,
        outbox: Option<Arc<Outbox>>,
        inbound: Vec<(String, standardwebhooks::Webhook)>,
        erasure: Option<Arc<crate::erasure::Erasures>>,
        sandbox: bool,
    ) -> Arc<Self> {
        Arc::new(Self {
            settings,
            portfolio,
            telemetry,
            outbox,
            inbound,
            erasure,
            sandbox,
            sandbox_key: sandbox.then(sandbox_key).flatten(),
            state: Mutex::new(MarketState::default()),
            fahrplan: std::sync::OnceLock::new(),
        })
    }

    /// Routes `fahrplan-acceptance@1` answers to `acceptance` (050).
    pub fn attach_fahrplan(&self, acceptance: Arc<crate::fahrplan::Acceptance>) {
        let _ = self.fahrplan.set(acceptance);
    }

    /// Delivers `event` as the sandbox DSO: signed with the per-process sandbox secret and
    /// verified on the same path as any grid operator's.
    ///
    /// # Errors
    /// Outside the sandbox, or what [`Self::receive_signed`] refuses.
    pub fn deliver_as_sandbox_dso(&self, event: &Value) -> Result<Outcomes, ClientError> {
        let Some(key) = &self.sandbox_key else {
            return Err(ClientError::new(
                ErrorCode::Conflict,
                "the sandbox DSO exists only in scenario mode",
            ));
        };
        let body = serde_json::to_vec(event).unwrap_or_default();
        let id = event.get("id").and_then(Value::as_str).unwrap_or("sandbox");
        let ts = Timestamp::now().as_second();
        let sig = key
            .sign(id, ts, &body)
            .map_err(|e| ClientError::new(ErrorCode::Internal, e.to_string()))?;
        let mut headers = HeaderMap::new();
        for (k, v) in [
            ("webhook-id", id.to_owned()),
            ("webhook-timestamp", ts.to_string()),
            ("webhook-signature", sig),
        ] {
            if let Ok(v) = v.parse() {
                headers.insert(k, v);
            }
        }
        self.receive_signed(&headers, &body)
    }

    /// Our UFTP domain.
    #[must_use]
    pub fn domain(&self) -> &str {
        &self.settings.domain
    }

    /// The offers sent, as `flex-offer@1` documents.
    #[must_use]
    pub fn sent_offers(&self) -> Vec<FlexOffer> {
        lock(&self.state)
            .offers
            .values()
            .filter(|o| o.status == OfferStatus::Sent)
            .map(|o| o.doc.clone())
            .collect()
    }

    /// For each received order of ours: the order, the D-Prognosis kept with its offer and the
    /// measured power per ISP it covers — what an honest grid operator settles from.
    #[must_use]
    pub fn settlement_inputs(&self) -> Vec<SettlementInput> {
        let orders: Vec<(FlexOrder, Option<Prognosis>)> = {
            let st = lock(&self.state);
            st.orders
                .values()
                .map(|o| {
                    let base = st.baseline(&o.doc, o.seq).map(|p| p.per_isp.clone());
                    (o.doc.clone(), base)
                })
                .collect()
        };
        orders
            .into_iter()
            .filter_map(|(order, base)| {
                let wire = flex::wire_order(&order, self.now()).ok()?;
                let covered: HashSet<u32> = wire
                    .isps
                    .iter()
                    .flat_map(|i| i.span.start()..=i.span.end())
                    .collect();
                let base = base?
                    .into_iter()
                    .filter(|(n, _)| covered.contains(n))
                    .collect();
                let actual = self
                    .measured(&wire)
                    .into_iter()
                    .filter(|(n, _)| covered.contains(n))
                    .collect();
                Some((order, base, actual))
            })
            .collect()
    }

    /// The market's time, Unix seconds (the test clock in the sandbox).
    #[must_use]
    pub fn now_seconds(&self) -> i64 {
        self.now().as_second()
    }

    /// The market's time: the test clock in the sandbox, the wall clock otherwise.
    fn now(&self) -> Timestamp {
        let s = self
            .telemetry
            .as_ref()
            .map_or_else(|| Timestamp::now().as_second(), |t| t.now());
        Timestamp::from_second(s).unwrap_or(Timestamp::UNIX_EPOCH)
    }

    /// The batteries behind `congestion_point`, as the offer builder takes them.
    fn units(&self, congestion_point: &str) -> Vec<offer::Unit> {
        self.portfolio
            .assets()
            .filter(|a| {
                a.kind == AssetKind::Battery
                    && a.congestion_point.as_deref() == Some(congestion_point)
            })
            .filter(|a| {
                !self
                    .erasure
                    .as_ref()
                    .is_some_and(|e| e.excluded(a.id.as_str()))
            })
            .filter_map(|a| {
                let w = |d: Decimal| (d * Decimal::from(1000)).trunc().try_into().ok();
                Some(offer::Unit {
                    id: a.id.to_string(),
                    rated_w: w(a.rated_kw.value())?,
                    energy_ws: w(a.energy_kwh?.value()).map(|wh: i64| wh * 3600)?,
                })
            })
            .collect()
    }

    /// Measured power at the congestion point per ISP of `order`, UFTP's sign: the batteries'
    /// quarter-hour means, complete and good, summed; `None` where one is missing.
    fn measured(&self, order: &uftp::FlexOrder) -> Vec<(u32, Option<i64>)> {
        let Ok(grid) = flexibility::uftp::ordered(order, flexibility::Rounding::HalfAwayFromZero)
            .map(|s| s.grid().clone())
        else {
            return Vec::new();
        };
        let cp = order.header.congestion_point.as_str();
        let assets: Vec<_> = self
            .portfolio
            .assets()
            .filter(|a| a.kind == AssetKind::Battery && a.congestion_point.as_deref() == Some(cp))
            .collect();
        let quarter = grid.isp().minutes() == 15;
        grid.numbers()
            .map(|isp| {
                let (Some(t), Some(w), true) = (&self.telemetry, grid.interval(isp), quarter)
                else {
                    return (isp, None);
                };
                let (from, until) = (w.from().as_second(), w.until().as_second());
                let now = t.now();
                let mut kw = Decimal::ZERO;
                for a in &assets {
                    let q = t.quarters(a, from, until, now);
                    let Some(mean) = q
                        .iter()
                        .find(|q| q.start == from && q.good_share >= 1.0)
                        .and_then(|q| q.mean_power_kw)
                    else {
                        return (isp, None);
                    };
                    let Ok(step) = flexpool_core::Granularity::new(
                        Decimal::new(1, 3),
                        flexpool_core::RoundDirection::NearestHalfEven,
                    ) else {
                        return (isp, None);
                    };
                    let Ok(exact) = flexpool_core::quantize(mean, step) else {
                        return (isp, None);
                    };
                    kw += exact.value;
                }
                // Telemetry counts feed-in positive; UFTP counts consumption positive.
                (isp, (-kw * Decimal::from(1000)).trunc().try_into().ok())
            })
            .collect()
    }

    /// The accounting vouchers that name any of `assets`: offers an order accepted, each with
    /// the Berlin day it was created (retention counts from that year). An offer no order
    /// accepted is no voucher; erasure drops the unit from it.
    #[must_use]
    pub fn offered(&self, assets: &[String]) -> Vec<(String, flexibility::jiff::civil::Date)> {
        let berlin = flexibility::jiff::tz::TimeZone::get("Europe/Berlin").ok();
        let st = lock(&self.state);
        let ordered: HashSet<&str> = st
            .orders
            .values()
            .filter_map(|o| o.doc.flex_offer.as_deref())
            .collect();
        st.offers
            .iter()
            .filter(|(id, _)| ordered.contains(id.as_str()))
            .flat_map(|(_, o)| {
                let day = berlin
                    .as_ref()
                    .map(|tz| o.created.to_zoned_datetime(tz.clone()).date());
                o.split
                    .iter()
                    .filter(|(a, v)| assets.contains(a) && v.iter().any(|(_, w)| *w != 0))
                    .filter_map(move |(a, _)| Some((a.clone(), day?)))
            })
            .collect()
    }

    /// The sender whose secret verifies the Standard Webhooks headers for `body`, if any.
    fn signed(&self, headers: &HeaderMap, body: &[u8]) -> Option<String> {
        self.inbound
            .iter()
            .find(|(_, w)| w.verify(body, headers).is_ok())
            .map(|(k, _)| k.clone())
            .or_else(|| {
                self.sandbox_key
                    .as_ref()
                    .filter(|w| w.verify(body, headers).is_ok())
                    .map(|_| "sandbox".to_owned())
            })
    }

    /// What `POST /api/v1/events` does: verify the signature, then accept the events. The
    /// sandbox DSO delivers through here too, signed with its own secret (SR-012).
    ///
    /// # Errors
    /// No valid signature, a body that is not JSON, or every event refused.
    pub fn receive_signed(
        &self,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Result<Outcomes, ClientError> {
        let Some(sender) = self.signed(headers, body) else {
            return Err(ClientError::new(
                ErrorCode::Unauthorized,
                "the events carry no valid Standard Webhooks signature (G8)",
            ));
        };
        match self.receive(&sender, body) {
            Ok(o) if !o.events.is_empty() && o.events.iter().all(|e| e.outcome == "refused") => {
                let reasons: Vec<String> = o.events.iter().map(|e| e.detail.clone()).collect();
                Err(ClientError::new(
                    ErrorCode::InvalidRequest,
                    reasons.join("; "),
                ))
            }
            Ok(o) => Ok(o),
            Err(e) => Err(ClientError::new(ErrorCode::InvalidRequest, e)),
        }
    }

    /// Accepts the events in `body` (one structured event or a batch array) from `sender`.
    pub fn receive(&self, sender: &str, body: &[u8]) -> Result<Outcomes, String> {
        let value: Value = serde_json::from_slice(body).map_err(|e| format!("not JSON: {e}"))?;
        let list = match value {
            Value::Array(items) => items,
            one => vec![one],
        };
        Ok(Outcomes {
            events: list.iter().map(|e| self.one(sender, e)).collect(),
        })
    }

    fn one(&self, sender: &str, event: &Value) -> Outcome {
        let inbound = match events::accept(event) {
            Ok(i) => i,
            Err(e) => return Outcome::refused(event.get("id").and_then(Value::as_str), e),
        };
        // OpenTelemetry semantic conventions for CloudEvents and messaging (CE-8). The span's
        // link to the event's creation context is its `traceparent`, recorded as a field: the
        // daemon exports no spans, so there is no link to set.
        let attr = |name: &str| {
            event
                .get(name)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let (kind, subject) = (attr("type"), attr("subject"));
        let span = tracing::info_span!(
            "process",
            "messaging.operation.type" = "process",
            "messaging.system" = "cloudevents",
            "cloudevents.event_id" = %inbound.id,
            "cloudevents.event_source" = %inbound.source,
            "cloudevents.event_type" = %kind,
            "cloudevents.event_subject" = %subject,
            "link.traceparent" = inbound.trace.map(|t| t.traceparent()).unwrap_or_default(),
        );
        let _entered = span.enter();
        let key = (
            sender.to_owned(),
            inbound.source.clone(),
            inbound.id.clone(),
        );
        if lock(&self.state).seen.contains(&key) {
            return Outcome {
                id: Some(inbound.id),
                outcome: "duplicate",
                detail: "already received from this sender and source (CE-1)".into(),
            };
        }
        let result = match inbound.dataschema {
            consumed::FLEX_REQUEST => self.on_request(&inbound),
            consumed::FLEX_ORDER => self.on_order(&inbound),
            consumed::FLEX_SETTLEMENT => self.on_settlement(&inbound),
            consumed::ERASURE => match &self.erasure {
                Some(e) => e.on_erasure(&inbound, &|ids| self.offered(ids)),
                None => Err("erasure@1: no portfolio is configured to erase from".into()),
            },
            consumed::FAHRPLAN_ACCEPTANCE => {
                match self.fahrplan.get().map(|f| f.answer(sender, &inbound)) {
                    Some(Ok(crate::fahrplan::Answered::Recorded(detail))) => Ok(detail),
                    Some(Ok(crate::fahrplan::Answered::Duplicate(detail))) => {
                        return Outcome {
                            id: Some(inbound.id),
                            outcome: "duplicate",
                            detail,
                        };
                    }
                    Some(Ok(crate::fahrplan::Answered::Unchanged(detail))) => {
                        return Outcome {
                            id: Some(inbound.id),
                            outcome: "unchanged",
                            detail,
                        };
                    }
                    Some(Err(e)) => Err(e),
                    None => {
                        Err("fahrplan-acceptance@1: no book is configured to answer for".into())
                    }
                }
            }
            other => Err(format!("dataschema: {other} has no handler")),
        };
        match result {
            Ok(detail) => {
                if inbound.dataschema == consumed::ERASURE {
                    self.rebuild_drafts();
                }
                let mut st = lock(&self.state);
                st.remember(key);
                st.prune();
                drop(st);
                Outcome::accepted(&inbound.id, detail)
            }
            Err(e) => Outcome::refused(Some(&inbound.id), e),
        }
    }

    fn on_request(&self, inbound: &Inbound) -> Result<String, String> {
        let doc =
            flex::read_request(inbound.data.clone()).map_err(|e| format!("flex-request@1 {e}"))?;
        let at = self.now();
        flex::wire_request(&doc, at).map_err(|e| format!("flex-request@1 {e}"))?;
        let id = doc.market.message_id.clone();
        // A request is the DSO's for one congestion point and day; a revision replaces it
        // (UFTP: a lower or equal revision is a subordinate sequence).
        let same = |r: &RequestRecord| {
            r.superseded_by.is_none()
                && r.doc.market.sender == doc.market.sender
                && r.doc.market.congestion_point == doc.market.congestion_point
                && r.doc.market.period.date == doc.market.period.date
        };
        let prior = lock(&self.state)
            .requests
            .iter()
            .find(|(_, r)| same(r))
            .map(|(k, r)| (k.clone(), r.doc.revision));
        if let Some((_, revision)) = &prior
            && *revision >= doc.revision
        {
            return Err(format!(
                "flex-request@1 revision: {} is not above revision {revision} already received for this congestion point and day (subordinate sequence)",
                doc.revision
            ));
        }
        let cause = inbound.cause();
        let mut record = RequestRecord {
            seq: 0,
            superseded_by: None,
            doc: doc.clone(),
            event_id: inbound.id.clone(),
            source: inbound.source.clone(),
            correlation_id: cause.correlation_id.to_owned(),
            trace: inbound.trace,
            received_at: at.to_string(),
            offer: None,
            nothing: None,
        };
        let detail = match self.draft(&id, &doc, cause, &inbound.source, inbound.trace, at)? {
            Ok((offer_id, units)) => {
                record.offer = Some(offer_id.clone());
                format!("offer {offer_id} drafted from {units} batteries; a person sends it")
            }
            Err(nothing) => {
                let detail = format!("no offer: {nothing}");
                record.nothing = Some(nothing);
                detail
            }
        };
        let mut st = lock(&self.state);
        if let Some((old, _)) = prior {
            let old_offer = st.requests.get_mut(&old).and_then(|r| {
                r.superseded_by = Some(id.clone());
                r.offer.clone()
            });
            if let Some(o) = old_offer.and_then(|o| st.offers.get_mut(&o))
                && o.status == OfferStatus::Draft
            {
                o.status = OfferStatus::Withdrawn;
            }
        }
        record.seq = st.seq();
        st.requests.insert(id, record);
        Ok(detail)
    }

    /// Drafts the offer for request `id` from the batteries behind its congestion point and
    /// stores it: `Ok(Ok((offer, batteries)))`, or `Ok(Err(why))` when there is none.
    fn draft(
        &self,
        id: &str,
        doc: &FlexRequest,
        cause: events::Cause<'_>,
        requester: &str,
        trace: Option<Trace>,
        at: Timestamp,
    ) -> Result<Result<(String, usize), String>, String> {
        if self.settings.domain.is_empty() {
            return Ok(Err(
                "flex.domain is not configured: flexpool has no UFTP domain to offer from".into(),
            ));
        }
        let wire = flex::wire_request(doc, at).map_err(|e| format!("flex-request@1 {e}"))?;
        let terms = offer::Terms {
            domain: self.settings.domain.clone(),
            price_per_mwh: self.settings.price_per_mwh,
            min_activation_factor: self.settings.min_activation_factor,
        };
        let units = self.units(&doc.market.congestion_point);
        let built =
            match offer::build(&wire, &units, &terms, at).map_err(|e| format!("offer: {e}"))? {
                Ok(built) => built,
                Err(nothing) => return Ok(Err(nothing.reason().into())),
            };
        let offer_doc =
            flex::offer_document(&built.offer).map_err(|e| format!("flex-offer@1 {e}"))?;
        let offer_id = offer_doc.market.message_id.clone();
        let event = events::envelope(events::Event {
            name: events::FLEX_OFFER_SENT,
            id: &offer_id,
            source: &self.settings.source,
            subject: &offer_doc.market.congestion_point,
            time: &built.offer.header.meta.timestamp.to_string(),
            data: serde_json::to_value(&offer_doc).map_err(|e| e.to_string())?,
            cause: Some(cause),
            actor: Some(events::Actor::ServiceAccount(requester)),
            trace: Some(trace.unwrap_or_default()),
            in_home: false,
        })?;
        let mut st = lock(&self.state);
        let seq = st.seq();
        st.offers.insert(
            offer_id.clone(),
            OfferRecord {
                seq,
                request: id.to_owned(),
                doc: offer_doc,
                trace: event
                    .get("traceparent")
                    .and_then(Value::as_str)
                    .and_then(Trace::parse),
                event,
                status: OfferStatus::Draft,
                sent_by: None,
                sent_at: None,
                created: at,
                prognosis: built.prognosis,
                sent_prognosis: None,
                split: built.split,
                share: built.share,
            },
        );
        Ok(Ok((offer_id, units.len())))
    }

    /// An erased unit leaves every draft at once: each draft that moved one is built again
    /// from the remaining batteries, or withdrawn when nothing fits without it (SR-008).
    fn rebuild_drafts(&self) {
        let Some(erasure) = &self.erasure else {
            return;
        };
        // A sent offer no order accepted is no voucher: the erased unit leaves its split.
        {
            let mut st = lock(&self.state);
            let ordered: HashSet<String> = st
                .orders
                .values()
                .filter_map(|o| o.doc.flex_offer.clone())
                .collect();
            for (id, o) in &mut st.offers {
                if o.status != OfferStatus::Draft && !ordered.contains(id) {
                    o.split.retain(|(a, _)| !erasure.excluded(a));
                }
            }
        }
        let stale: Vec<(String, String)> = lock(&self.state)
            .offers
            .iter()
            .filter(|(_, o)| o.status == OfferStatus::Draft)
            .filter(|(_, o)| {
                o.split
                    .iter()
                    .any(|(a, v)| erasure.excluded(a) && v.iter().any(|(_, w)| *w != 0))
            })
            .map(|(k, o)| (k.clone(), o.request.clone()))
            .collect();
        for (offer_id, request_id) in stale {
            let Some(r) = lock(&self.state).requests.get(&request_id).cloned() else {
                continue;
            };
            let cause = events::Cause {
                correlation_id: &r.correlation_id,
                causation_id: &r.event_id,
            };
            let at = self.now();
            let outcome = self.draft(&request_id, &r.doc, cause, &r.source, r.trace, at);
            let mut st = lock(&self.state);
            // The id covers the offer's content, not its split: an equal offer from the
            // remaining batteries replaced the record and stays a draft.
            let same = matches!(&outcome, Ok(Ok((new, _))) if *new == offer_id);
            if !same && let Some(o) = st.offers.get_mut(&offer_id) {
                o.status = OfferStatus::Withdrawn;
            }
            if let Some(req) = st.requests.get_mut(&request_id) {
                match outcome {
                    Ok(Ok((new, _))) => {
                        req.offer = Some(new);
                        req.nothing = None;
                    }
                    Ok(Err(why)) | Err(why) => {
                        req.offer = None;
                        req.nothing = Some(format!("an erased unit left the draft: {why}"));
                    }
                }
            }
        }
    }

    fn on_order(&self, inbound: &Inbound) -> Result<String, String> {
        let doc =
            flex::read_order(inbound.data.clone()).map_err(|e| format!("flex-order@1 {e}"))?;
        flex::wire_order(&doc, self.now()).map_err(|e| format!("flex-order@1 {e}"))?;
        let mut st = lock(&self.state);
        let ours = doc.flex_offer.as_ref().and_then(|id| st.offers.get(id));
        let note = match (ours, &doc.option_reference) {
            (Some(o), _) if o.status != OfferStatus::Sent => {
                return Err(format!(
                    "flex-order@1 flex_offer: offer {} was never sent",
                    o.doc.market.message_id
                ));
            }
            (Some(o), Some(opt)) if !o.doc.options.iter().any(|x| &x.option_reference == opt) => {
                return Err(format!(
                    "flex-order@1 option_reference: {opt:?} is not an option of our offer"
                ));
            }
            (Some(_), _) => "orders our offer",
            (None, _) if doc.unsolicited => {
                "unsolicited: no offer of ours, settlement is held unverifiable"
            }
            (None, _) => return Err("flex-order@1 flex_offer: not an offer flexpool sent".into()),
        };
        if let Some(prior) = st.orders.get(&doc.client_reference)
            && prior.doc != doc
        {
            return Err(format!(
                "flex-order@1 client_reference {:?} is already an order with other content (REF-4)",
                doc.client_reference
            ));
        }
        let reference = doc.client_reference.clone();
        let seq = st.seq();
        st.orders.insert(
            reference.clone(),
            OrderRecord {
                seq,
                doc,
                event_id: inbound.id.clone(),
                source: inbound.source.clone(),
                received_at: self.now().to_string(),
            },
        );
        Ok(format!("order {reference}: {note}"))
    }

    fn on_settlement(&self, inbound: &Inbound) -> Result<String, String> {
        let doc = flex::read_settlement(inbound.data.clone())
            .map_err(|e| format!("flex-settlement@1 {e}"))?;
        let expected = format!("{}/{}", doc.market.message_id, doc.client_reference);
        if inbound.id != expected {
            return Err(format!(
                "id: a settlement's id is <market.message_id>/<client_reference>, {expected:?}"
            ));
        }
        let (order, baseline) = {
            let st = lock(&self.state);
            let order = st.orders.get(&doc.client_reference);
            let baseline = order
                .and_then(|o| st.baseline(&o.doc, o.seq))
                .map(|p| p.per_isp.clone());
            (order.map(|o| o.doc.clone()), baseline)
        };
        let Some(order) = order else {
            return Err(format!(
                "flex-settlement@1 client_reference: no order {:?} was received",
                doc.client_reference
            ));
        };
        let wire = flex::wire_order(&order, self.now()).map_err(|e| format!("flex-order@1 {e}"))?;
        let covered: HashSet<u32> = wire
            .isps
            .iter()
            .flat_map(|i| i.span.start()..=i.span.end())
            .collect();
        let inputs = Inputs {
            baseline: baseline
                .map(|b| b.into_iter().filter(|(n, _)| covered.contains(n)).collect()),
            actual: self
                .measured(&wire)
                .into_iter()
                .filter(|(n, _)| covered.contains(n))
                .collect(),
        };
        let verdict =
            verify::verify(&doc, &order, &inputs).map_err(|e| format!("flex-settlement@1 {e}"))?;
        let detail = match &verdict {
            Verdict::Agreed { digest } => format!("agreed: {digest}"),
            Verdict::Disputed { detail, .. } => format!("disputed: {detail}"),
            Verdict::Unverifiable { reason } => format!("held: {reason}"),
        };
        lock(&self.state).settlements.push(SettlementRecord {
            event_id: inbound.id.clone(),
            source: inbound.source.clone(),
            client_reference: doc.client_reference,
            received_at: self.now().to_string(),
            verdict,
        });
        Ok(detail)
    }

    /// Sends a draft offer, as `by`.
    ///
    /// # Errors
    /// No such offer, one already sent, an expired one, or nowhere to send it.
    pub fn send(&self, id: &str, by: &str) -> Result<FlexOfferView, ClientError> {
        let now = self.now();
        let mut st = lock(&self.state);
        // In the sandbox the scenario's DSO takes the offer from here; nothing leaves. Elsewhere
        // the offer and its D-Prognosis go only to the market of the operator that asked
        // (028-umbrella-train/SR-001), so none is recorded unless that market is configured.
        if let Some(o) = st.offers.get(id)
            && !self.reaches(&o.doc.market.recipient)
        {
            return Err(
                Refused::NoReceiver(Audience::market(&o.doc.market.recipient))
                    .client_error(&format!("offer {id}")),
            );
        }
        let request = st.offers.get(id).map(|o| o.request.clone());
        if let Some(r) = request.and_then(|r| st.requests.get(&r))
            && let Some(newer) = &r.superseded_by
        {
            return Err(ClientError::new(
                ErrorCode::Conflict,
                format!("the request was replaced by revision {newer}; send its draft instead"),
            ));
        }
        let Some(o) = st.offers.get_mut(id) else {
            return Err(ClientError::new(
                ErrorCode::NotFound,
                format!("no offer {id}"),
            ));
        };
        if o.status == OfferStatus::Withdrawn {
            return Err(ClientError::new(
                ErrorCode::Conflict,
                format!("offer {id} was withdrawn"),
            ));
        }
        let offer_event = o
            .event
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if let Some(at) = self.outbox.as_ref().and_then(|x| x.recorded(offer_event)) {
            return Err(Refused::Recorded(at).client_error(&format!("offer {id}")));
        }
        if o.status == OfferStatus::Sent {
            return Err(ClientError::new(
                ErrorCode::Conflict,
                format!(
                    "offer {id} was sent by {}",
                    o.sent_by.clone().unwrap_or_default()
                ),
            ));
        }
        if o.doc
            .expiration
            .parse::<Timestamp>()
            .is_ok_and(|e| e <= now)
        {
            return Err(ClientError::new(
                ErrorCode::Conflict,
                format!("offer {id} expired at {}", o.doc.expiration),
            ));
        }
        // The D-Prognosis goes first, so the grid operator has the baseline before any order.
        let (doc, plan, trace, request) = (
            o.doc.clone(),
            o.prognosis.clone(),
            o.trace,
            o.request.clone(),
        );
        let cause = st
            .requests
            .get(&request)
            .map(|r| (r.correlation_id.clone(), r.event_id.clone()));
        let sent = self.prognosis(&mut st, &doc, &plan, Origin { cause, by, trace }, now)?;
        let Some(o) = st.offers.get_mut(id) else {
            return Err(ClientError::new(
                ErrorCode::NotFound,
                format!("no offer {id}"),
            ));
        };
        if let Some(outbox) = &self.outbox {
            outbox
                .emit(
                    &o.event,
                    &Audience::market(&o.doc.market.recipient),
                    o.trace,
                )
                .map_err(|e| e.client_error(&format!("offer {id}")))?;
        }
        o.status = OfferStatus::Sent;
        o.sent_by = Some(by.to_owned());
        o.sent_at = Some(now.to_string());
        o.sent_prognosis = Some(sent);
        tracing::info!(offer = id, by, "flex offer sent");
        let mut view = FlexOfferView::from((id, &*o));
        view.market_configured = self.reaches(&view.recipient);
        Ok(view)
    }

    /// The prognosis an offer stands on: the pool plan for the whole day. A plan already sent
    /// to this grid operator for the congestion point and day is not sent again; a changed one
    /// goes out as the next revision.
    fn prognosis(
        &self,
        st: &mut MarketState,
        offer: &FlexOffer,
        plan: &[(u32, i64)],
        origin: Origin<'_>,
        now: Timestamp,
    ) -> Result<(String, u64), ClientError> {
        let Origin { cause, by, trace } = origin;
        let bad =
            |e: String| ClientError::new(ErrorCode::Conflict, format!("flex-prognosis@1 {e}"));
        let m = &offer.market;
        let day = flex::isps_of_day(&m.period, &m.isp_duration).map_err(|e| bad(e.to_string()))?;
        let per_isp: Vec<(u32, i64)> = (1..=day)
            .map(|n| (n, plan.iter().find(|(i, _)| *i == n).map_or(0, |(_, w)| *w)))
            .collect();
        let key = (
            m.congestion_point.clone(),
            m.period.date.clone(),
            m.recipient.clone(),
        );
        let last = st.prognoses.get(&key).and_then(|v| v.last()).cloned();
        if let Some(p) = &last
            && p.per_isp == per_isp
        {
            return Ok((p.id.clone(), p.revision));
        }
        // A revision the journal holds from before a restart is never reused: the grid operator
        // would discard it as a duplicate (027-durable-outbox/SR-004).
        let mut revision = last.map_or(1, |p| p.revision + 1);
        loop {
            let id = offer::derived_id(&[
                "flex-prognosis",
                &m.congestion_point,
                &m.period.date,
                &m.recipient,
                &revision.to_string(),
            ])
            .to_string();
            let market = flex::Market {
                congestion_point: m.congestion_point.clone(),
                period: m.period.clone(),
                isp_duration: m.isp_duration.clone(),
                sender: m.sender.clone(),
                recipient: m.recipient.clone(),
                message_id: id.clone(),
                conversation_id: None,
            };
            let doc = flex::prognosis_document(market, revision, &per_isp)
                .map_err(|e| bad(e.to_string()))?;
            let principal = events::Principal::of(by);
            let event = events::envelope(events::Event {
                name: events::FLEX_PROGNOSIS_SENT,
                id: &id,
                source: &self.settings.source,
                subject: &m.congestion_point,
                time: &now.to_string(),
                data: serde_json::to_value(&doc).map_err(|e| bad(e.to_string()))?,
                cause: cause.as_ref().map(|(c, e)| events::Cause {
                    correlation_id: c,
                    causation_id: e,
                }),
                actor: Some(principal.actor()),
                trace: Some(trace.unwrap_or_default()),
                in_home: false,
            })
            .map_err(bad)?;
            if let Some(outbox) = &self.outbox {
                match outbox.emit(&event, &Audience::market(&m.recipient), trace) {
                    Ok(()) => {}
                    Err(Refused::Recorded(_)) if revision < MAX_REVISION => {
                        revision += 1;
                        continue;
                    }
                    Err(e) => return Err(e.client_error("the D-Prognosis")),
                }
            }
            let seq = st.seq();
            st.prognoses.entry(key).or_default().push(SentPrognosis {
                seq,
                id: id.clone(),
                revision,
                per_isp,
            });
            return Ok((id, revision));
        }
    }

    /// Every request, newest message id last.
    #[must_use]
    pub fn requests(&self) -> Vec<FlexRequestView> {
        let now = self.now();
        lock(&self.state)
            .requests
            .iter()
            .map(|(id, r)| FlexRequestView::from((id.as_str(), r, now)))
            .collect()
    }

    /// Every offer.
    #[must_use]
    pub fn offers(&self) -> Vec<FlexOfferView> {
        let mut views: Vec<_> = lock(&self.state)
            .offers
            .iter()
            .map(|(id, o)| FlexOfferView::from((id.as_str(), o)))
            .collect();
        for v in &mut views {
            v.market_configured = self.reaches(&v.recipient);
        }
        views
    }

    /// Whether an offer for `recipient` can leave: its grid operator's market is configured
    /// (028-umbrella-train/SR-001). In the sandbox the scenario's DSO takes every offer, so always.
    fn reaches(&self, recipient: &str) -> bool {
        self.sandbox
            || self
                .outbox
                .as_ref()
                .is_some_and(|x| x.reaches(&Audience::market(recipient)))
    }

    /// Every order.
    #[must_use]
    pub fn orders(&self) -> Vec<FlexOrderView> {
        lock(&self.state)
            .orders
            .values()
            .map(FlexOrderView::from)
            .collect()
    }

    /// Every settlement and its verdict.
    #[must_use]
    pub fn settlements(&self) -> Vec<FlexSettlementView> {
        lock(&self.state)
            .settlements
            .iter()
            .map(FlexSettlementView::from)
            .collect()
    }

    /// The outbox's deliveries, newest first.
    #[must_use]
    pub fn deliveries(&self) -> Vec<crate::pager::Delivery> {
        self.outbox
            .as_ref()
            .map(|p| p.deliveries())
            .unwrap_or_default()
    }

    /// Resends a failed delivery ([`Outbox::resend`]).
    ///
    /// # Errors
    /// No outbox, or the outbox's refusal.
    pub fn resend(&self, id: u64) -> Result<crate::pager::Delivery, ClientError> {
        self.outbox
            .as_ref()
            .ok_or_else(|| ClientError::new(ErrorCode::NotFound, format!("no delivery {id}")))?
            .resend(id)
    }

    /// The portfolio's assets that sit behind a congestion point.
    #[must_use]
    pub fn congestion_points(&self) -> BTreeMap<String, Vec<AssetId>> {
        let mut out: BTreeMap<String, Vec<AssetId>> = BTreeMap::new();
        for a in self.portfolio.assets() {
            if let Some(cp) = &a.congestion_point {
                out.entry(cp.clone()).or_default().push(a.id.clone());
            }
        }
        out
    }
}

/// A received flexibility request.
#[derive(Debug, Serialize, ToSchema)]
pub struct FlexRequestView {
    /// The request's UFTP message id.
    pub message_id: String,
    /// The congestion point.
    pub congestion_point: String,
    /// The day, `YYYY-MM-DD`, and its zone.
    pub date: String,
    /// The zone.
    pub zone: String,
    /// The grid operator's UFTP domain.
    pub sender: String,
    /// Until when it holds.
    pub expiration: String,
    /// The CloudEvent it came in.
    pub event_id: String,
    /// The CloudEvent's source.
    pub source: String,
    /// The chain it belongs to (CE-7).
    pub correlation_id: String,
    /// The trace that started the chain (CE-8), if the event carried one.
    pub traceparent: Option<String>,
    /// When flexpool received it.
    pub received_at: String,
    /// `open`, `expired` or `superseded`.
    pub status: RequestStatus,
    /// The revision, from 1.
    pub revision: u64,
    /// The request that replaced it.
    pub superseded_by: Option<String>,
    /// The offer drafted for it.
    pub offer: Option<String>,
    /// Why no offer was drafted.
    pub no_offer: Option<String>,
    /// The `flex-request@1` document.
    #[schema(value_type = Object)]
    pub document: Value,
}

impl From<(&str, &RequestRecord, Timestamp)> for FlexRequestView {
    fn from((id, r, now): (&str, &RequestRecord, Timestamp)) -> Self {
        let status = if r.superseded_by.is_some() {
            RequestStatus::Superseded
        } else if r
            .doc
            .expiration
            .parse::<Timestamp>()
            .is_ok_and(|e| e <= now)
        {
            RequestStatus::Expired
        } else {
            RequestStatus::Open
        };
        Self {
            status,
            revision: r.doc.revision,
            superseded_by: r.superseded_by.clone(),
            message_id: id.to_owned(),
            congestion_point: r.doc.market.congestion_point.clone(),
            date: r.doc.market.period.date.clone(),
            zone: r.doc.market.period.zone.clone(),
            sender: r.doc.market.sender.clone(),
            expiration: r.doc.expiration.clone(),
            event_id: r.event_id.clone(),
            source: r.source.clone(),
            correlation_id: r.correlation_id.clone(),
            traceparent: r.trace.map(|t| t.traceparent()),
            received_at: r.received_at.clone(),
            offer: r.offer.clone(),
            no_offer: r.nothing.clone(),
            document: serde_json::to_value(&r.doc).unwrap_or_default(),
        }
    }
}

/// A `flex-prognosis@1` flexpool sent.
#[derive(Debug, Serialize, ToSchema)]
pub struct PrognosisRef {
    /// Its message id, which `baseline.d_prognosis` may name.
    pub message_id: String,
    /// Its revision for the congestion point and day.
    pub revision: u64,
}

/// One battery's share of an offer.
#[derive(Debug, Serialize, ToSchema)]
pub struct ShareView {
    /// The asset.
    pub asset: String,
    /// Watts per ISP it would move (UFTP's sign), only ISPs where it moves.
    pub isps: Vec<IspPower>,
}

/// Power in one ISP.
#[derive(Debug, Serialize, ToSchema)]
pub struct IspPower {
    /// The ISP, from 1.
    pub isp: u32,
    /// Whole watts; positive is consumption.
    pub watts: i64,
}

/// An offer and how it was built.
#[derive(Debug, Serialize, ToSchema)]
pub struct FlexOfferView {
    /// The offer's UFTP message id, also its event id.
    pub message_id: String,
    /// The request it answers.
    pub request: String,
    /// `draft`, `sent` or `withdrawn`.
    pub status: OfferStatus,
    /// Who sent it.
    pub sent_by: Option<String>,
    /// When it was sent.
    pub sent_at: Option<String>,
    /// The `flex-prognosis@1` sent with it, the baseline its settlement measures against.
    pub prognosis: Option<PrognosisRef>,
    /// The grid operator it is for: the UFTP domain of the document's recipient.
    pub recipient: String,
    /// Whether that operator's market is configured (`flex.markets`), so a send can leave; a
    /// draft for an operator without one is refused with `409`. Always true in the sandbox.
    pub market_configured: bool,
    /// The share of the wanted deviation offered, in 64ths (64: all of it).
    pub share: i64,
    /// How the offer splits across the batteries, proven by `flexibility::pool::check_split`.
    pub split: Vec<ShareView>,
    /// The `flex-offer@1` document.
    #[schema(value_type = Object)]
    pub document: Value,
}

impl From<(&str, &OfferRecord)> for FlexOfferView {
    fn from((id, o): (&str, &OfferRecord)) -> Self {
        Self {
            message_id: id.to_owned(),
            request: o.request.clone(),
            status: o.status,
            sent_by: o.sent_by.clone(),
            sent_at: o.sent_at.clone(),
            prognosis: o
                .sent_prognosis
                .clone()
                .map(|(message_id, revision)| PrognosisRef {
                    message_id,
                    revision,
                }),
            recipient: o.doc.market.recipient.to_ascii_lowercase(),
            market_configured: false,
            share: o.share,
            split: o
                .split
                .iter()
                .map(|(asset, v)| ShareView {
                    asset: asset.clone(),
                    isps: v
                        .iter()
                        .filter(|(_, w)| *w != 0)
                        .map(|&(isp, watts)| IspPower { isp, watts })
                        .collect(),
                })
                .filter(|s| !s.isps.is_empty())
                .collect(),
            document: serde_json::to_value(&o.doc).unwrap_or_default(),
        }
    }
}

/// A received order.
#[derive(Debug, Serialize, ToSchema)]
pub struct FlexOrderView {
    /// UFTP's OrderReference.
    pub client_reference: String,
    /// The offer it orders.
    pub flex_offer: Option<String>,
    /// The option.
    pub option_reference: Option<String>,
    /// The share ordered.
    pub activation_factor: String,
    /// The CloudEvent it came in.
    pub event_id: String,
    /// Its source.
    pub source: String,
    /// When flexpool received it.
    pub received_at: String,
    /// The `flex-order@1` document.
    #[schema(value_type = Object)]
    pub document: Value,
}

impl From<&OrderRecord> for FlexOrderView {
    fn from(o: &OrderRecord) -> Self {
        Self {
            client_reference: o.doc.client_reference.clone(),
            flex_offer: o.doc.flex_offer.clone(),
            option_reference: o.doc.option_reference.clone(),
            activation_factor: o.doc.activation_factor.clone(),
            event_id: o.event_id.clone(),
            source: o.source.clone(),
            received_at: o.received_at.clone(),
            document: serde_json::to_value(&o.doc).unwrap_or_default(),
        }
    }
}

/// A received settlement and flexpool's verdict.
#[derive(Debug, Serialize, ToSchema)]
pub struct FlexSettlementView {
    /// `<market.message_id>/<client_reference>`.
    pub event_id: String,
    /// Its source.
    pub source: String,
    /// The order it settles.
    pub client_reference: String,
    /// When flexpool received it.
    pub received_at: String,
    /// Agreed, disputed (naming the first difference) or held.
    pub verdict: Verdict,
}

impl From<&SettlementRecord> for FlexSettlementView {
    fn from(s: &SettlementRecord) -> Self {
        Self {
            event_id: s.event_id.clone(),
            source: s.source.clone(),
            client_reference: s.client_reference.clone(),
            received_at: s.received_at.clone(),
            verdict: s.verdict.clone(),
        }
    }
}

/// Receives signed CloudEvents: flexibility requests, orders and settlements, and erasures.
#[utoipa::path(post, path = "/api/v1/events", tag = "events",
    request_body(content = Object, content_type = "application/cloudevents+json",
        description = "One structured-mode CloudEvent, or an array of them (application/cloudevents-batch+json), signed with Standard Webhooks"),
    responses((status = 200, description = "What happened to each event", body = Outcomes),
              (status = 400, description = "Not JSON, or every event was refused", body = crate::ProblemSchema),
              (status = 401, description = "Missing or invalid Standard Webhooks signature", body = crate::ProblemSchema)))]
async fn receive(State(m): State<Arc<Market>>, headers: HeaderMap, body: Bytes) -> Response {
    match m.receive_signed(&headers, &body) {
        Ok(o) => Json(o).into_response(),
        Err(e) => e.into_response(),
    }
}

/// Received flexibility requests and what flexpool offered for each.
#[utoipa::path(get, path = "/api/v1/flex/requests", tag = "flex",
    responses((status = 200, description = "Every request", body = [FlexRequestView])),
    extensions(("x-mcp" = json!({"tool": "list_flex_requests", "level": "read"}))))]
async fn requests(State(m): State<Arc<Market>>) -> Json<Vec<FlexRequestView>> {
    Json(m.requests())
}

/// Offers, drafted and sent, with their split across the batteries.
#[utoipa::path(get, path = "/api/v1/flex/offers", tag = "flex",
    responses((status = 200, description = "Every offer", body = [FlexOfferView])),
    extensions(("x-mcp" = json!({"tool": "list_flex_offers", "level": "read"}))))]
async fn offers(State(m): State<Arc<Market>>) -> Json<Vec<FlexOfferView>> {
    Json(m.offers())
}

/// Sends a drafted offer to the grid operator. A person's decision: it commits a price
/// (AUT-3), so it has no MCP tool.
#[utoipa::path(post, path = "/api/v1/flex/offers/{id}/send", tag = "flex",
    params(("id" = String, Path, description = "The offer's message id")),
    responses((status = 200, description = "Sent", body = FlexOfferView),
              (status = 404, description = "No such offer", body = crate::ProblemSchema),
              (status = 409, description = "Already sent (also before a restart), withdrawn, expired, superseded, or nowhere to send", body = crate::ProblemSchema),
              (status = 503, description = "The outbox is full or the journal cannot be written; the offer stays a draft", body = crate::ProblemSchema)))]
async fn send(
    State(m): State<Arc<Market>>,
    identity: Option<Extension<Identity>>,
    Path(id): Path<String>,
) -> Response {
    let by = crate::alarms::who(identity);
    // Recording syncs the spool and the journal: off the async workers.
    crate::alarms::blocking(move || match m.send(&id, &by) {
        Ok(v) => Json(v).into_response(),
        Err(e) => e.into_response(),
    })
    .await
}

/// Sends a failed delivery again: recorded as owed to that receiver, with the same id and the
/// same bytes. A person's decision (it repeats a committed offer), so it has no MCP tool.
#[utoipa::path(post, path = "/api/v1/flex/deliveries/resend", tag = "flex",
    request_body = crate::alarms::DeliveryRef,
    responses((status = 200, description = "The delivery, pending again", body = crate::pager::Delivery),
              (status = 404, description = "No such delivery", body = crate::ProblemSchema),
              (status = 409, description = "It arrived, waits already, or its spooled bytes no longer match the journal", body = crate::ProblemSchema),
              (status = 503, description = "The outbox is full or the journal cannot be written", body = crate::ProblemSchema)))]
async fn resend(
    State(m): State<Arc<Market>>,
    Json(r): Json<crate::alarms::DeliveryRef>,
) -> Response {
    crate::alarms::blocking(move || match m.resend(r.id) {
        Ok(d) => Json(d).into_response(),
        Err(e) => e.into_response(),
    })
    .await
}

/// Orders the grid operator placed.
#[utoipa::path(get, path = "/api/v1/flex/orders", tag = "flex",
    responses((status = 200, description = "Every order", body = [FlexOrderView])),
    extensions(("x-mcp" = json!({"tool": "list_flex_orders", "level": "read"}))))]
async fn orders(State(m): State<Arc<Market>>) -> Json<Vec<FlexOrderView>> {
    Json(m.orders())
}

/// Settlements and flexpool's verdict on each: agreed, disputed or held.
#[utoipa::path(get, path = "/api/v1/flex/settlements", tag = "flex",
    responses((status = 200, description = "Every settlement", body = [FlexSettlementView])),
    extensions(("x-mcp" = json!({"tool": "list_flex_settlements", "level": "read"}))))]
async fn settlements(State(m): State<Arc<Market>>) -> Json<Vec<FlexSettlementView>> {
    Json(m.settlements())
}

/// What the market sent and where each delivery stands: pending first, then the log, newest
/// first. Undelivered and failed ones are rebuilt from the journal after a restart.
#[utoipa::path(get, path = "/api/v1/flex/deliveries", tag = "flex",
    responses((status = 200, description = "Deliveries", body = [crate::pager::Delivery])),
    extensions(("x-mcp" = json!({"tool": "list_flex_deliveries", "level": "read"}))))]
async fn deliveries(State(m): State<Arc<Market>>) -> Json<Vec<crate::pager::Delivery>> {
    Json(m.deliveries())
}

/// The market's routes.
pub fn routes(market: Arc<Market>) -> Router {
    Router::new()
        .route("/api/v1/events", post(receive))
        .route("/api/v1/flex/requests", get(requests))
        .route("/api/v1/flex/offers", get(offers))
        .route("/api/v1/flex/offers/{id}/send", post(send))
        .route("/api/v1/flex/orders", get(orders))
        .route("/api/v1/flex/settlements", get(settlements))
        .route("/api/v1/flex/deliveries", get(deliveries))
        .route("/api/v1/flex/deliveries/resend", post(resend))
        .layer(axum::extract::DefaultBodyLimit::max(MAX_EVENTS_BYTES))
        .with_state(market)
}

/// The market's OpenAPI paths.
#[derive(utoipa::OpenApi)]
#[openapi(
    paths(receive, requests, offers, send, orders, settlements, deliveries, resend),
    components(schemas(Outcomes, Outcome, FlexRequestView, RequestStatus, FlexOfferView, OfferStatus, PrognosisRef, ShareView, IspPower, FlexOrderView, FlexSettlementView, Verdict)),
    tags((name = "events", description = "Inbound CloudEvents, signed (G8), selected by dataschema (G2)"),
         (name = "flex", description = "The local flexibility market, aggregator side (UFTP 3.1 profiles)"))
)]
pub struct MarketDoc;

/// Where a sent prognosis comes from: the request it answers (correlation, causation), the
/// person who sent the offer, and the trace of that request.
struct Origin<'a> {
    cause: Option<(String, String)>,
    by: &'a str,
    trace: Option<Trace>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 013-flex-market/SR-009: the state is bounded; the oldest closed entries go first and an
    /// open draft stays.
    #[test]
    fn the_state_keeps_the_newest_and_every_open_draft() -> Result<(), serde_json::Error> {
        let mut st = MarketState::default();
        let order: FlexOrder = serde_json::from_str(include_str!(
            "../../fixtures/profiles/flex-order@1.example.json"
        ))?;
        for i in 0..MAX_ENTRIES + 20 {
            let seq = st.seq();
            let mut doc = order.clone();
            doc.client_reference = format!("o-{i}");
            st.orders.insert(
                doc.client_reference.clone(),
                OrderRecord {
                    seq,
                    doc,
                    event_id: format!("e-{i}"),
                    source: "s".into(),
                    received_at: String::new(),
                },
            );
        }
        for i in 0..MAX_SEEN + 5 {
            st.remember(("k".into(), "s".into(), format!("e-{i}")));
        }
        st.prune();
        assert_eq!(st.orders.len(), MAX_ENTRIES);
        assert!(
            !st.orders.contains_key("o-0")
                && st.orders.contains_key(&format!("o-{}", MAX_ENTRIES + 19))
        );
        assert_eq!(st.seen.len(), MAX_SEEN);
        assert!(!st.seen.contains(&("k".into(), "s".into(), "e-0".into())));
        Ok(())
    }

    /// 013-flex-market/SR-016: only an offer an order accepted is an accounting voucher, dated
    /// by the day it was created; an offer no order accepted is none.
    #[test]
    fn only_an_ordered_offer_is_retained() -> Result<(), Box<dyn std::error::Error>> {
        let market = Market::new(
            Settings {
                domain: "agr.example".into(),
                price_per_mwh: Decimal::ONE,
                min_activation_factor: Decimal::ONE,
                source: "urn:test".into(),
            },
            Arc::default(),
            None,
            None,
            Vec::new(),
            None,
            false,
        );
        let doc: FlexOffer = serde_json::from_str(include_str!(
            "../../fixtures/profiles/flex-offer@1.example.json"
        ))?;
        let mut order: FlexOrder = serde_json::from_str(include_str!(
            "../../fixtures/profiles/flex-order@1.example.json"
        ))?;
        let record = |created: &str| -> Result<OfferRecord, Box<dyn std::error::Error>> {
            Ok(OfferRecord {
                seq: 1,
                request: "r".into(),
                doc: doc.clone(),
                event: Value::Null,
                trace: None,
                status: OfferStatus::Sent,
                sent_by: None,
                sent_at: None,
                created: created.parse()?,
                prognosis: Vec::new(),
                sent_prognosis: None,
                split: vec![("home-1-bat".into(), vec![(69, -1_000)])],
                share: 64,
            })
        };
        {
            let mut st = lock(&market.state);
            st.offers
                .insert("ordered".into(), record("2026-12-31T23:30:00Z")?);
            st.offers
                .insert("unordered".into(), record("2026-06-01T10:00:00Z")?);
            order.flex_offer = Some("ordered".into());
            st.orders.insert(
                order.client_reference.clone(),
                OrderRecord {
                    seq: 2,
                    doc: order,
                    event_id: "o".into(),
                    source: "s".into(),
                    received_at: String::new(),
                },
            );
        }
        let held = market.offered(&["home-1-bat".into()]);
        // 23:30 UTC on 31 December is already 1 January in Berlin.
        assert_eq!(held, [("home-1-bat".to_owned(), "2027-01-01".parse()?)]);
        Ok(())
    }

    /// 013-flex-market/SR-012: outside scenario mode there is no sandbox secret, so nothing
    /// can be delivered as the sandbox's grid operator.
    #[test]
    fn the_sandbox_dso_exists_only_in_scenario_mode() {
        let settings = || Settings {
            domain: "agr.example".into(),
            price_per_mwh: Decimal::ONE,
            min_activation_factor: Decimal::ONE,
            source: "urn:test".into(),
        };
        let event = serde_json::json!({"id": "x"});
        let live = Market::new(
            settings(),
            Arc::default(),
            None,
            None,
            Vec::new(),
            None,
            false,
        );
        assert!(live.deliver_as_sandbox_dso(&event).is_err());
        assert!(live.sandbox_key.is_none());
        let sandbox = Market::new(
            settings(),
            Arc::default(),
            None,
            None,
            Vec::new(),
            None,
            true,
        );
        assert!(sandbox.sandbox_key.is_some());
    }
}
