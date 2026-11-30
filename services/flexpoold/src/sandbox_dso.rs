//! The sandbox's grid operator: the scenario's `[dso]` played on the test clock.
//!
//! It asks for the scenario's band at `request_at`, orders every offer a person sent it, and
//! settles each order an hour after its last quarter from the measured power, as an honest
//! operator would; `dispute_isp` changes that quarter's deficiency so a dispute can be seen.
//! Each event is signed with the market's per-process sandbox secret and goes through the same
//! verification as a real operator's (SR-012). It exists only in scenario mode.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

use flexibility::jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};

use crate::events::consumed;
use crate::market::{Market, verify};
use crate::profiles::flex::{self, FlexOffer, FlexOrder};

/// The operator's UFTP domain.
pub const DOMAIN: &str = "dso.sandbox.example";
/// The CloudEvents `source` of its events.
pub const SOURCE: &str = "urn:flexpool:sandbox:dso";

#[derive(Debug, Default)]
struct Progress {
    requested: bool,
    ordered: HashSet<String>,
    settled: HashSet<String>,
    orders: u32,
}

/// The simulated grid operator.
#[derive(Debug)]
pub struct SandboxDso {
    plan: flexpool_sim::Dso,
    day: String,
    market: Arc<Market>,
    progress: Mutex<Progress>,
}

/// A random version-4 UUID.
fn uuid() -> String {
    let mut b = [0_u8; 16];
    let _ = getrandom::fill(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}

fn event(id: &str, kind: &str, dataschema: &str, time: Timestamp, data: Value) -> Value {
    json!({
        "specversion": "1.0",
        "id": id,
        "source": SOURCE,
        "type": format!("example.sandbox.dso.{kind}"),
        "dataschema": dataschema,
        "datacontenttype": "application/json",
        "dataclassification": "confidential",
        "subject": data["market"]["congestion_point"],
        "time": time.to_string(),
        "data": data,
    })
}

impl SandboxDso {
    /// The operator of `scenario`, if it has one.
    #[must_use]
    pub fn new(scenario: &flexpool_sim::Scenario, market: Arc<Market>) -> Option<Arc<Self>> {
        Some(Arc::new(Self {
            plan: scenario.dso.clone()?,
            day: scenario.day.to_string(),
            market,
            progress: Mutex::new(Progress::default()),
        }))
    }

    /// Delivers what is due at the test clock's now; returns one line per event delivered.
    pub fn tick(&self) -> Vec<String> {
        let now = Timestamp::from_second(self.market.now_seconds()).unwrap_or_default();
        let mut out = Vec::new();
        let mut p = self.progress.lock().unwrap_or_else(PoisonError::into_inner);
        if !p.requested && now.as_second() >= self.plan.request_at.unix_timestamp() {
            p.requested = true;
            out.push(self.deliver(&self.request(now)));
        }
        for offer in self.market.sent_offers() {
            if offer.market.recipient == DOMAIN && p.ordered.insert(offer.market.message_id.clone())
            {
                p.orders += 1;
                if let Some(e) = Self::order(&offer, p.orders, now) {
                    out.push(self.deliver(&e));
                }
            }
        }
        for (order, base, actual) in self.market.settlement_inputs() {
            if order.market.sender != DOMAIN || p.settled.contains(&order.client_reference) {
                continue;
            }
            if let Some(e) = self.settlement(&order, &base, &actual, now) {
                p.settled.insert(order.client_reference.clone());
                out.push(self.deliver(&e));
            }
        }
        out
    }

    fn deliver(&self, event: &Value) -> String {
        let id = event["id"].as_str().unwrap_or_default().to_owned();
        let line = match self.market.deliver_as_sandbox_dso(event) {
            Ok(o) => o
                .events
                .first()
                .map(|e| format!("{}: {}", e.outcome, e.detail))
                .unwrap_or_default(),
            Err(e) => format!("refused: {}", e.detail),
        };
        tracing::info!(event = %id, outcome = %line, "sandbox DSO");
        line
    }

    fn request(&self, now: Timestamp) -> Value {
        let (first, last) = self.plan.isps;
        let id = uuid();
        let data = json!({
            "profile": "flex-request@1",
            "market": {
                "congestion_point": self.plan.congestion_point,
                "period": {"date": self.day, "zone": "Europe/Berlin"},
                "isp_duration": "PT15M",
                "sender": DOMAIN,
                "recipient": self.market.domain(),
                "message_id": id,
            },
            "revision": 1,
            "expiration": (now + SignedDuration::from_hours(6)).to_string(),
            "isps": [{
                "start": first,
                "duration": last - first + 1,
                "disposition": "requested",
                "min_power": self.plan.min_kw * 1000,
                "max_power": self.plan.max_kw * 1000,
            }],
        });
        event(&id, "flex.request", consumed::FLEX_REQUEST, now, data)
    }

    fn order(offer: &FlexOffer, n: u32, now: Timestamp) -> Option<Value> {
        let option = offer.options.first()?;
        let id = uuid();
        let data = json!({
            "profile": "flex-order@1",
            "market": {
                "congestion_point": offer.market.congestion_point,
                "period": offer.market.period,
                "isp_duration": offer.market.isp_duration,
                "sender": DOMAIN,
                "recipient": offer.market.sender,
                "message_id": id,
            },
            "client_reference": format!("SBX-{n:04}"),
            "unsolicited": false,
            "flex_offer": offer.market.message_id,
            "option_reference": option.option_reference,
            "activation_factor": "1",
            "baseline": offer.baseline,
            "price": option.price,
            "isps": option.isps,
        });
        Some(event(&id, "flex.order", consumed::FLEX_ORDER, now, data))
    }

    fn settlement(
        &self,
        order: &FlexOrder,
        base: &[(u32, i64)],
        actual: &[(u32, Option<i64>)],
        now: Timestamp,
    ) -> Option<Value> {
        let wire = flex::wire_order(order, now).ok()?;
        let end = flexibility::uftp::ordered(&wire, flexibility::Rounding::HalfAwayFromZero)
            .ok()?
            .grid()
            .end();
        let waited = now.duration_since(end);
        if waited < SignedDuration::from_hours(1) {
            return None;
        }
        // Its own meter: complete after an hour, or the baseline where flexpool has no value
        // after three (flexpool then holds the settlement as unverifiable).
        let late = waited >= SignedDuration::from_hours(3);
        let mut measured = Vec::with_capacity(actual.len());
        for (isp, w) in actual {
            match (w, base.iter().find(|(n, _)| n == isp)) {
                (Some(w), _) => measured.push((*isp, *w)),
                (None, Some((_, b))) if late => measured.push((*isp, *b)),
                _ => return None,
            }
        }
        let id = uuid();
        let mut doc = verify::honest(order, &id, base, &measured, "0.00").ok()?;
        if let Some(isp) = self.plan.dispute_isp {
            dispute(&mut doc, isp);
        }
        let data = serde_json::to_value(&doc).ok()?;
        Some(event(
            &format!("{id}/{}", order.client_reference),
            "flex.settlement",
            consumed::FLEX_SETTLEMENT,
            now,
            data,
        ))
    }
}

/// Counts 50 kW more deficiency in `isp` than delivered, splitting its span, and digests the
/// document again: a consistent document that disagrees with flexpool in one quarter.
fn dispute(doc: &mut flex::FlexSettlement, isp: u32) {
    let mut isps = Vec::with_capacity(doc.isps.len() + 2);
    for i in doc.isps.drain(..) {
        if !(i.start..i.start + i.duration).contains(&isp) {
            isps.push(i);
            continue;
        }
        let mut before = i;
        before.duration = isp - i.start;
        let mut after = i;
        after.start = isp + 1;
        after.duration = i.start + i.duration - isp - 1;
        let mut changed = i;
        changed.start = isp;
        changed.duration = 1;
        changed.power_deficiency += 50_000;
        isps.extend(
            [before, changed, after]
                .into_iter()
                .filter(|x| x.duration > 0),
        );
    }
    doc.isps = isps;
    doc.settlement_digest = None;
    doc.settlement_digest = flex::digest(doc).ok();
}

/// Plays the operator every 2 s, like the alarm loop.
pub async fn run(dso: Arc<SandboxDso>) {
    let mut every = tokio::time::interval(std::time::Duration::from_secs(2));
    loop {
        every.tick().await;
        let d = Arc::clone(&dso);
        let _ = tokio::task::spawn_blocking(move || d.tick()).await;
    }
}
