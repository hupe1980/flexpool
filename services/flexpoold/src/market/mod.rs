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
//! a known classification (CE-6), and deduplicated on `source` + `id` (CE-1). State is held in
//! memory: a restart forgets drafts and verdicts, and the operator's resend is deduplicated
//! again from then on.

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
use crate::pager::Pager;
use crate::profiles::flex::{self, FlexOffer, FlexOrder, FlexRequest};
use crate::telemetry::Telemetry;
use verify::{Inputs, Verdict};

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
}

#[derive(Debug, Clone)]
struct RequestRecord {
    doc: FlexRequest,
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
    request: String,
    doc: FlexOffer,
    event: Value,
    trace: Option<Trace>,
    status: OfferStatus,
    sent_by: Option<String>,
    prognosis: Vec<(u32, i64)>,
    split: Vec<(String, Vec<(u32, i64)>)>,
    share: i64,
}

#[derive(Debug, Clone)]
struct OrderRecord {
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
    seen: HashSet<(String, String)>,
    requests: BTreeMap<String, RequestRecord>,
    offers: BTreeMap<String, OfferRecord>,
    orders: BTreeMap<String, OrderRecord>,
    settlements: Vec<SettlementRecord>,
}

/// The market: state, the units it offers from, and where its events go.
pub struct Market {
    settings: Settings,
    portfolio: Arc<Portfolio>,
    telemetry: Option<Arc<Telemetry>>,
    outbox: Option<Arc<Pager>>,
    inbound: Vec<standardwebhooks::Webhook>,
    erasure: Option<Arc<crate::erasure::Erasures>>,
    state: Mutex<MarketState>,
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

fn now() -> Timestamp {
    Timestamp::from_second(Timestamp::now().as_second()).unwrap_or(Timestamp::UNIX_EPOCH)
}

/// What happened to one inbound event.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Outcome {
    /// The event's `id`, if it had one.
    pub id: Option<String>,
    /// `accepted`, `duplicate` or `refused`.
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
        outbox: Option<Arc<Pager>>,
        inbound: Vec<standardwebhooks::Webhook>,
        erasure: Option<Arc<crate::erasure::Erasures>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            settings,
            portfolio,
            telemetry,
            outbox,
            inbound,
            erasure,
            state: Mutex::new(MarketState::default()),
        })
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

    /// The delivery days of offers whose split moved any of `assets`.
    #[must_use]
    pub fn offered(&self, assets: &[String]) -> Vec<(String, flexibility::jiff::civil::Date)> {
        let st = lock(&self.state);
        st.offers
            .values()
            .flat_map(|o| {
                let day = o.doc.market.period.date.parse().ok();
                o.split
                    .iter()
                    .filter(|(a, v)| assets.contains(a) && v.iter().any(|(_, w)| *w != 0))
                    .filter_map(move |(a, _)| Some((a.clone(), day?)))
            })
            .collect()
    }

    /// Verifies Standard Webhooks headers for `body` against any configured secret.
    fn signed(&self, headers: &HeaderMap, body: &[u8]) -> bool {
        self.inbound.iter().any(|w| w.verify(body, headers).is_ok())
    }

    /// Accepts the events in `body` (one structured event or a batch array).
    pub fn receive(&self, body: &[u8]) -> Result<Outcomes, String> {
        let value: Value = serde_json::from_slice(body).map_err(|e| format!("not JSON: {e}"))?;
        let list = match value {
            Value::Array(items) => items,
            one => vec![one],
        };
        Ok(Outcomes {
            events: list.iter().map(|e| self.one(e)).collect(),
        })
    }

    fn one(&self, event: &Value) -> Outcome {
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
        let key = (inbound.source.clone(), inbound.id.clone());
        if lock(&self.state).seen.contains(&key) {
            return Outcome {
                id: Some(inbound.id),
                outcome: "duplicate",
                detail: "already received from this source (CE-1)".into(),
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
            other => Err(format!("dataschema: {other} has no handler")),
        };
        match result {
            Ok(detail) => {
                lock(&self.state).seen.insert(key);
                Outcome::accepted(&inbound.id, detail)
            }
            Err(e) => Outcome::refused(Some(&inbound.id), e),
        }
    }

    fn on_request(&self, inbound: &Inbound) -> Result<String, String> {
        let doc =
            flex::read_request(inbound.data.clone()).map_err(|e| format!("flex-request@1 {e}"))?;
        let at = now();
        let wire = flex::wire_request(&doc, at).map_err(|e| format!("flex-request@1 {e}"))?;
        let id = doc.market.message_id.clone();
        let cause = inbound.cause();
        let mut record = RequestRecord {
            doc: doc.clone(),
            event_id: inbound.id.clone(),
            source: inbound.source.clone(),
            correlation_id: cause.correlation_id.to_owned(),
            trace: inbound.trace,
            received_at: at.to_string(),
            offer: None,
            nothing: None,
        };
        let terms = offer::Terms {
            domain: self.settings.domain.clone(),
            price_per_mwh: self.settings.price_per_mwh,
            min_activation_factor: self.settings.min_activation_factor,
        };
        let units = self.units(&doc.market.congestion_point);
        let built = if self.settings.domain.is_empty() {
            Ok(Err(None))
        } else {
            offer::build(&wire, &units, &terms, at).map(|r| r.map_err(Some))
        };
        let detail = match built.map_err(|e| format!("offer: {e}"))? {
            Err(None) => {
                record.nothing = Some(
                    "flex.domain is not configured: flexpool has no UFTP domain to offer from"
                        .into(),
                );
                "no offer: flex.domain is not configured".into()
            }
            Err(Some(nothing)) => {
                record.nothing = Some(nothing.reason().into());
                format!("no offer: {}", nothing.reason())
            }
            Ok(built) => {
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
                    trace: Some(inbound.trace.unwrap_or_default()),
                    in_home: false,
                })?;
                record.offer = Some(offer_id.clone());
                lock(&self.state).offers.insert(
                    offer_id.clone(),
                    OfferRecord {
                        request: id.clone(),
                        doc: offer_doc,
                        trace: event
                            .get("traceparent")
                            .and_then(Value::as_str)
                            .and_then(Trace::parse),
                        event,
                        status: OfferStatus::Draft,
                        sent_by: None,
                        prognosis: built.prognosis,
                        split: built.split,
                        share: built.share,
                    },
                );
                format!(
                    "offer {offer_id} drafted from {} batteries; a person sends it",
                    units.len()
                )
            }
        };
        lock(&self.state).requests.insert(id, record);
        Ok(detail)
    }

    fn on_order(&self, inbound: &Inbound) -> Result<String, String> {
        let doc =
            flex::read_order(inbound.data.clone()).map_err(|e| format!("flex-order@1 {e}"))?;
        flex::wire_order(&doc, now()).map_err(|e| format!("flex-order@1 {e}"))?;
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
        st.orders.insert(
            reference.clone(),
            OrderRecord {
                doc,
                event_id: inbound.id.clone(),
                source: inbound.source.clone(),
                received_at: now().to_string(),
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
            let order = st.orders.get(&doc.client_reference).map(|o| o.doc.clone());
            let baseline = order
                .as_ref()
                .and_then(|o| o.flex_offer.as_ref())
                .and_then(|id| st.offers.get(id))
                .map(|o| o.prognosis.clone());
            (order, baseline)
        };
        let Some(order) = order else {
            return Err(format!(
                "flex-settlement@1 client_reference: no order {:?} was received",
                doc.client_reference
            ));
        };
        let wire = flex::wire_order(&order, now()).map_err(|e| format!("flex-order@1 {e}"))?;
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
            received_at: now().to_string(),
            verdict,
        });
        Ok(detail)
    }

    /// Sends a draft offer, as `by`.
    ///
    /// # Errors
    /// No such offer, one already sent, an expired one, or nowhere to send it.
    pub fn send(&self, id: &str, by: &str) -> Result<OfferView, ClientError> {
        let Some(outbox) = &self.outbox else {
            return Err(ClientError::new(
                ErrorCode::Conflict,
                "no events.webhooks are configured: there is nowhere to send an offer",
            ));
        };
        let mut st = lock(&self.state);
        let Some(o) = st.offers.get_mut(id) else {
            return Err(ClientError::new(
                ErrorCode::NotFound,
                format!("no offer {id}"),
            ));
        };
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
            .is_ok_and(|e| e <= now())
        {
            return Err(ClientError::new(
                ErrorCode::Conflict,
                format!("offer {id} expired at {}", o.doc.expiration),
            ));
        }
        outbox.enqueue(&o.event, o.trace);
        o.status = OfferStatus::Sent;
        o.sent_by = Some(by.to_owned());
        tracing::info!(offer = id, by, "flex offer sent");
        Ok(OfferView::from((id, &*o)))
    }

    /// Every request, newest message id last.
    #[must_use]
    pub fn requests(&self) -> Vec<RequestView> {
        lock(&self.state)
            .requests
            .iter()
            .map(|(id, r)| RequestView::from((id.as_str(), r)))
            .collect()
    }

    /// Every offer.
    #[must_use]
    pub fn offers(&self) -> Vec<OfferView> {
        lock(&self.state)
            .offers
            .iter()
            .map(|(id, o)| OfferView::from((id.as_str(), o)))
            .collect()
    }

    /// Every order.
    #[must_use]
    pub fn orders(&self) -> Vec<OrderView> {
        lock(&self.state)
            .orders
            .values()
            .map(OrderView::from)
            .collect()
    }

    /// Every settlement and its verdict.
    #[must_use]
    pub fn settlements(&self) -> Vec<SettlementView> {
        lock(&self.state)
            .settlements
            .iter()
            .map(SettlementView::from)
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
pub struct RequestView {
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
    /// The offer drafted for it.
    pub offer: Option<String>,
    /// Why no offer was drafted.
    pub no_offer: Option<String>,
    /// The `flex-request@1` document.
    #[schema(value_type = Object)]
    pub document: Value,
}

impl From<(&str, &RequestRecord)> for RequestView {
    fn from((id, r): (&str, &RequestRecord)) -> Self {
        Self {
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
pub struct OfferView {
    /// The offer's UFTP message id, also its event id.
    pub message_id: String,
    /// The request it answers.
    pub request: String,
    /// `draft` or `sent`.
    pub status: OfferStatus,
    /// Who sent it.
    pub sent_by: Option<String>,
    /// The share of the wanted deviation offered, in 64ths (64: all of it).
    pub share: i64,
    /// How the offer splits across the batteries, proven by `flexibility::pool::check_split`.
    pub split: Vec<ShareView>,
    /// The `flex-offer@1` document.
    #[schema(value_type = Object)]
    pub document: Value,
}

impl From<(&str, &OfferRecord)> for OfferView {
    fn from((id, o): (&str, &OfferRecord)) -> Self {
        Self {
            message_id: id.to_owned(),
            request: o.request.clone(),
            status: o.status,
            sent_by: o.sent_by.clone(),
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
pub struct OrderView {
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

impl From<&OrderRecord> for OrderView {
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
pub struct SettlementView {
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

impl From<&SettlementRecord> for SettlementView {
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
    if !m.signed(&headers, &body) {
        return ClientError::new(
            ErrorCode::Unauthorized,
            "the events carry no valid Standard Webhooks signature (G8)",
        )
        .into_response();
    }
    match m.receive(&body) {
        Ok(o) if !o.events.is_empty() && o.events.iter().all(|e| e.outcome == "refused") => {
            let reasons: Vec<String> = o.events.iter().map(|e| e.detail.clone()).collect();
            ClientError::new(ErrorCode::InvalidRequest, reasons.join("; ")).into_response()
        }
        Ok(o) => Json(o).into_response(),
        Err(e) => ClientError::new(ErrorCode::InvalidRequest, e).into_response(),
    }
}

/// Received flexibility requests and what flexpool offered for each.
#[utoipa::path(get, path = "/api/v1/flex/requests", tag = "flex",
    responses((status = 200, description = "Every request", body = [RequestView])),
    extensions(("x-mcp" = json!({"tool": "list_flex_requests", "level": "read"}))))]
async fn requests(State(m): State<Arc<Market>>) -> Json<Vec<RequestView>> {
    Json(m.requests())
}

/// Offers, drafted and sent, with their split across the batteries.
#[utoipa::path(get, path = "/api/v1/flex/offers", tag = "flex",
    responses((status = 200, description = "Every offer", body = [OfferView])),
    extensions(("x-mcp" = json!({"tool": "list_flex_offers", "level": "read"}))))]
async fn offers(State(m): State<Arc<Market>>) -> Json<Vec<OfferView>> {
    Json(m.offers())
}

/// Sends a drafted offer to the grid operator. A person's decision: it commits a price
/// (AUT-3), so it has no MCP tool.
#[utoipa::path(post, path = "/api/v1/flex/offers/{id}/send", tag = "flex",
    params(("id" = String, Path, description = "The offer's message id")),
    responses((status = 200, description = "Sent", body = OfferView),
              (status = 404, description = "No such offer", body = crate::ProblemSchema),
              (status = 409, description = "Already sent, expired, or nowhere to send", body = crate::ProblemSchema)))]
async fn send(
    State(m): State<Arc<Market>>,
    identity: Option<Extension<Identity>>,
    Path(id): Path<String>,
) -> Response {
    let by = crate::alarms::who(identity);
    match m.send(&id, &by) {
        Ok(v) => Json(v).into_response(),
        Err(e) => e.into_response(),
    }
}

/// Orders the grid operator placed.
#[utoipa::path(get, path = "/api/v1/flex/orders", tag = "flex",
    responses((status = 200, description = "Every order", body = [OrderView])),
    extensions(("x-mcp" = json!({"tool": "list_flex_orders", "level": "read"}))))]
async fn orders(State(m): State<Arc<Market>>) -> Json<Vec<OrderView>> {
    Json(m.orders())
}

/// Settlements and flexpool's verdict on each: agreed, disputed or held.
#[utoipa::path(get, path = "/api/v1/flex/settlements", tag = "flex",
    responses((status = 200, description = "Every settlement", body = [SettlementView])),
    extensions(("x-mcp" = json!({"tool": "list_flex_settlements", "level": "read"}))))]
async fn settlements(State(m): State<Arc<Market>>) -> Json<Vec<SettlementView>> {
    Json(m.settlements())
}

/// The market outbox's webhook deliveries, newest first.
#[utoipa::path(get, path = "/api/v1/flex/deliveries", tag = "flex",
    responses((status = 200, description = "Deliveries", body = [crate::pager::Delivery])))]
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
        .layer(axum::extract::DefaultBodyLimit::max(MAX_EVENTS_BYTES))
        .with_state(market)
}

/// The market's OpenAPI paths.
#[derive(utoipa::OpenApi)]
#[openapi(
    paths(receive, requests, offers, send, orders, settlements, deliveries),
    components(schemas(Outcomes, Outcome, RequestView, OfferView, OfferStatus, ShareView, IspPower, OrderView, SettlementView, Verdict)),
    tags((name = "events", description = "Inbound CloudEvents, signed (G8), selected by dataschema (G2)"),
         (name = "flex", description = "The local flexibility market, aggregator side (UFTP 3.1 profiles)"))
)]
pub struct MarketDoc;
