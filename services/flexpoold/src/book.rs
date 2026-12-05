//! The book: release of the day-ahead orders after pre-trade checks, the kill switch,
//! positions and the Fahrplan. Paper only — nothing leaves flexpool.
//!
//! Every release, withdrawal, halt and resume is a record on the chained journal before it takes
//! effect (book/SR-003). Checks, the halt state and the release are decided in one critical section
//! (book/SR-002); a halt withdraws released orders whose gate has not passed in that same section.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};

use axum::extract::{Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use flexpool_alarms::{Action, Kind};
use flexpool_core::calendar::BusinessDay;
use flexpool_plan::{Market, Side, execute};
use flexpool_service::auth::Identity;
use flexpool_service::problem::{ClientError, ErrorCode};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use time::format_description::well_known::Rfc3339;
use time::{Date, OffsetDateTime};
use utoipa::{IntoParams, ToSchema};

use crate::alarms::{Alarms, refused, who};
use crate::plan::{PlanParams, Planned, PlannedPool, Plans, Problem};
use crate::telemetry::Telemetry;
use flexpool_alarms::Condition;
use flexpool_telemetry::sim::Dispatch;

mod intraday;

pub use intraday::{
    AuctionView, GainView, IdaPoolView, IdaReleaseRequest, IdaReleaseView, IdaReplayView, IdaState,
    IdaView,
};

/// A traded day: the release, the day-ahead prices and the IDA1 prices once known.
type Traded = (Release, Vec<f64>, Option<Vec<f64>>);

/// The book.
#[derive(Debug)]
pub struct Book {
    plans: Arc<Plans>,
    alarms: Arc<Alarms>,
    telemetry: Arc<Telemetry>,
    /// Releases per delivery day — the critical section of release and halt.
    releases: Mutex<BTreeMap<Date, Release>>,
    /// The released, not withdrawn days — read by the alarm tick, which runs under the
    /// engine lock: never take `releases` there (release holds it while journaling).
    traded: RwLock<BTreeMap<Date, Arc<Release>>>,
    /// Days whose schedule the sandbox batteries already follow, and whether with the IDA1 fills.
    dispatched: Mutex<BTreeMap<Date, bool>>,
    /// The IDA1 re-plans per day and the day-ahead digest they start from (030).
    ida_cache: intraday::IdaCache,
    /// When each pool's running unit was first projected off its schedule: the alarm's date.
    off_since: Mutex<BTreeMap<String, i64>>,
    /// Set once the releases in the journal are restored (D32): the first read of the book
    /// restores them, every read waits for it.
    restored: tokio::sync::OnceCell<()>,
    /// The access configuration, for the controls (029).
    access: crate::controls::Access,
}

#[derive(Debug, Clone)]
struct Release {
    model: String,
    risk: flexpool_plan::Risk,
    issued_at: OffsetDateTime,
    at: i64,
    by: String,
    digest: String,
    summary: Summary,
    starts: Vec<OffsetDateTime>,
    hours: f64,
    pools: Vec<PlannedPool>,
    /// Each pool's Fahrplan route at release, in `pools`' order: what the nomination serves,
    /// whatever the portfolio says later (028/SR-003).
    routes: Vec<Option<RouteView>>,
    withdrawn: Option<(i64, String)>,
    /// The IDA1 change released on top (030).
    ida: Option<intraday::IdaRelease>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Summary {
    orders: usize,
    /// Energy of all orders, MWh.
    mwh: f64,
    buy_eur: f64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn rfc3339(t: OffsetDateTime) -> String {
    t.format(&Rfc3339).unwrap_or_default()
}

fn unix(t: i64) -> String {
    OffsetDateTime::from_unix_timestamp(t)
        .map(rfc3339)
        .unwrap_or_default()
}

/// Rounded to cents (or hundredths), never `-0.0`.
fn r2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0 + 0.0
}

/// A refused request, boxed: a `Response` is large.
type Rejection = Box<Response>;

fn conflict(detail: impl Into<String>) -> Rejection {
    Box::new(ClientError::new(ErrorCode::Conflict, detail.into()).into_response())
}

fn rejected(e: &flexpool_alarms::Refusal) -> Rejection {
    Box::new(refused(e))
}

/// Orders, MW and the worst-case purchase (Σ buy MW × max(limit, 0) × hours) of a plan.
fn summary(pools: &[PlannedPool], hours: f64) -> Summary {
    let mut s = Summary::default();
    for p in pools {
        for o in &p.plan.orders {
            s.orders += 1;
            s.mwh += o.mw.to_f64().unwrap_or(0.0) * hours;
            if o.side == Side::Buy {
                s.buy_eur +=
                    o.mw.to_f64().unwrap_or(0.0) * o.limit.to_f64().unwrap_or(0.0).max(0.0) * hours;
            }
        }
    }
    s
}

/// SHA-256 over the bundled rule pack and source register, in their fixed order.
fn rules_fingerprint() -> &'static str {
    static FINGERPRINT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    FINGERPRINT.get_or_init(|| {
        let mut h = Sha256::new();
        for (path, text) in flexpool_rules::RuleBook::bundled_texts() {
            h.update(path.as_bytes());
            h.update(b"\n");
            h.update(text.as_bytes());
            h.update(b"\n");
        }
        hex(&h.finalize())
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// The `key=value` fields of a decision record.
fn fields(text: &str) -> BTreeMap<&str, &str> {
    text.split_whitespace()
        .filter_map(|kv| kv.split_once('='))
        .collect()
}

/// A route as one canonical field list, `-` for none.
fn route_line(route: Option<&RouteView>) -> String {
    route.map_or_else(
        || "-".to_owned(),
        |r| {
            format!(
                "{}|{}|{}|{}|{}",
                r.balance_group, r.counterparty, r.control_area, r.tso, r.tso_mp_id
            )
        },
    )
}

/// SHA-256 over the canonical routes: `pool|balance_group|counterparty|control_area|tso|tso_mp_id`
/// or `pool|-` lines, in the release's pool order (028/SR-003).
fn routes_fingerprint<'a>(
    pools: impl IntoIterator<Item = (&'a str, Option<&'a RouteView>)>,
) -> String {
    let mut h = Sha256::new();
    for (pool, route) in pools {
        h.update(format!("{pool}|{}\n", route_line(route)).as_bytes());
    }
    hex(&h.finalize())
}

/// The `route.<pool>=…` fields of a release record.
fn recorded_routes(f: &BTreeMap<&str, &str>) -> BTreeMap<String, RouteView> {
    f.iter()
        .filter_map(|(k, v)| {
            let pool = k.strip_prefix("route.")?;
            let mut it = v.split('|');
            let route = RouteView {
                balance_group: it.next()?.to_owned(),
                counterparty: it.next()?.to_owned(),
                control_area: it.next()?.to_owned(),
                tso: it.next()?.to_owned(),
                tso_mp_id: it.next()?.to_owned(),
            };
            it.next().is_none().then(|| (pool.to_owned(), route))
        })
        .collect()
}

/// What a release record says it was decided with: model, risk, forecast issue time, settings.
fn recorded_inputs(
    f: &BTreeMap<&str, &str>,
) -> Option<(
    String,
    flexpool_plan::Risk,
    OffsetDateTime,
    crate::plan::Settings,
)> {
    let get = |k: &str| f.get(k).copied().unwrap_or_default();
    let settings = crate::plan::Settings {
        round_trip_percent: get("round_trip").parse().unwrap_or(0),
        cycle_cost: get("cycle_cost").parse().unwrap_or(0),
        max_order_mw: get("max_order_mw").parse().unwrap_or(0),
        // Not an input of the orders: a release check only.
        max_day_buy_eur: 0,
        // Not an input of the day-ahead orders.
        ida_min_gain_eur: 0,
    };
    let risk = flexpool_plan::Risk::parse(get("risk"))?;
    let issued = OffsetDateTime::parse(get("issued"), &Rfc3339).ok()?;
    (50..=100)
        .contains(&settings.round_trip_percent)
        .then(|| (get("model").to_owned(), risk, issued, settings))
}

/// The nomination's identity: SHA-256 over `day|quarters`, then per pool
/// `pool|route|sell csv|buy csv` (028/SR-004). Equal on every read of one release; changes when a
/// route or a quantity does.
fn nomination_revision(day: Date, quarters: u16, pools: &[PoolNominationView]) -> String {
    let csv = |v: &[i64]| v.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
    let mut h = Sha256::new();
    h.update(format!("{day}|{quarters}\n").as_bytes());
    for p in pools {
        h.update(
            format!(
                "{}|{}|{}|{}\n",
                p.pool,
                route_line(p.route.as_ref()),
                csv(&p.sell_kw),
                csv(&p.buy_kw)
            )
            .as_bytes(),
        );
    }
    format!("sha256:{}", hex(&h.finalize()))
}

/// SHA-256 over the canonical order set: `pool|start|side|mw|limit` lines (book/SR-003).
fn digest(pools: &[PlannedPool]) -> String {
    let mut h = Sha256::new();
    for p in pools {
        for o in &p.plan.orders {
            let side = if o.side == Side::Buy { "buy" } else { "sell" };
            h.update(
                format!(
                    "{}|{}|{side}|{}|{}\n",
                    p.id,
                    rfc3339(o.start),
                    o.mw,
                    o.limit
                )
                .as_bytes(),
            );
        }
    }
    h.finalize()
        .iter()
        .fold(String::with_capacity(64), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

impl Book {
    /// The book over the planner and the journal; `access` is shown among the controls.
    #[must_use]
    pub fn new(
        plans: Arc<Plans>,
        alarms: Arc<Alarms>,
        telemetry: Arc<Telemetry>,
        access: crate::controls::Access,
    ) -> Arc<Self> {
        let book = Arc::new(Self {
            plans,
            alarms: Arc::clone(&alarms),
            telemetry,
            releases: Mutex::new(BTreeMap::new()),
            traded: RwLock::new(BTreeMap::new()),
            dispatched: Mutex::new(BTreeMap::new()),
            ida_cache: Mutex::new(BTreeMap::new()),
            off_since: Mutex::new(BTreeMap::new()),
            restored: tokio::sync::OnceCell::new(),
            access,
        });
        // The delivery deviation is an alarm like any other; a weak link, so the alarm
        // service does not keep the book alive.
        let weak = Arc::downgrade(&book);
        alarms.add_conditions(Arc::new(move |now| {
            weak.upgrade()
                .map(|b| b.conditions(now))
                .unwrap_or_default()
        }));
        book
    }

    fn traded(&self) -> BTreeMap<Date, Arc<Release>> {
        self.traded
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The filled schedule of `r` per pool: kW per unit, sell positive — day-ahead plus IDA1 once
    /// `ida` (its results) is known (030 FR-006).
    fn filled_kw(r: &Release, prices: &[f64], ida: Option<&[f64]>) -> Vec<Vec<f64>> {
        Self::net_mw(r, prices, ida)
            .into_iter()
            .map(|mw| mw.into_iter().map(|v| v * 1000.0).collect())
            .collect()
    }

    /// Lets the sandbox batteries follow every published, released day's schedule — pro rata by
    /// rated power, starting half full (010, FR-001). Idempotent; refused with real devices.
    fn sync_dispatch(&self) {
        let f = self.plans.forecasts();
        let now = f.now();
        for (day, r) in self.traded() {
            let Some(prices) = f.published(day, now) else {
                continue;
            };
            // Again once the IDA1 fills are known: the batteries follow the whole position.
            let ida = self.ida_prices(day, now);
            let with_ida = ida.is_some() && r.ida.as_ref().is_some_and(|i| i.withdrawn.is_none());
            if lock(&self.dispatched).get(&day) == Some(&with_ida) {
                continue;
            }
            let round_trip = f64::from(self.plans.settings().round_trip_percent) / 100.0;
            #[expect(clippy::cast_possible_truncation, reason = "a unit is minutes long")]
            let unit_secs = (r.hours * 3600.0).round() as i64;
            let mut schedules = Vec::new();
            for (p, kw) in r
                .pools
                .iter()
                .zip(Self::filled_kw(&r, &prices, ida.as_deref()))
            {
                let batteries = self.plans.batteries(&p.id);
                let total: f64 = batteries.iter().map(flexpool_telemetry::rated_kw).sum();
                for a in &batteries {
                    let share = if total > 0.0 {
                        flexpool_telemetry::rated_kw(a) / total
                    } else {
                        0.0
                    };
                    let units = r
                        .starts
                        .iter()
                        .zip(&kw)
                        .map(|(s, k)| (s.unix_timestamp(), k * share))
                        .collect();
                    let energy = flexpool_telemetry::energy_kwh(a).unwrap_or(0.0);
                    schedules.push((
                        a.id.clone(),
                        Dispatch::new(units, unit_secs, 50.0, energy, round_trip),
                    ));
                }
            }
            if self.telemetry.dispatch(schedules) {
                lock(&self.dispatched).insert(day, with_ida);
            }
        }
    }

    /// Delivery of a traded day against its schedule, per pool and completed unit.
    fn delivery_of(&self, day: Date, r: &Release, prices: &[f64]) -> DeliveryView {
        let now = self.plans.forecasts().now();
        let now_unix = now.unix_timestamp();
        #[expect(clippy::cast_possible_truncation, reason = "a unit is minutes long")]
        let unit_secs = (r.hours * 3600.0).round() as i64;
        let ida = self.ida_prices(day, now);
        let pools = r
            .pools
            .iter()
            .zip(Self::filled_kw(r, prices, ida.as_deref()))
            .map(|(p, kw)| {
                let batteries = self.plans.batteries(&p.id);
                let total: f64 = batteries.iter().map(flexpool_telemetry::rated_kw).sum();
                let mut units = Vec::new();
                let (mut short, mut long, mut value, mut lowest) = (0.0, 0.0, 0.0, 1.0_f64);
                let (mut scheduled_mwh, mut measured_mwh) = (0.0, 0.0);
                for (t, start) in r.starts.iter().enumerate() {
                    let from = start.unix_timestamp();
                    let to = from + unit_secs;
                    if to > now_unix {
                        break;
                    }
                    let (mut measured, mut rated) = (0.0, 0.0);
                    for a in &batteries {
                        let q = self.telemetry.quarters(a, from, to, now_unix);
                        let good: Vec<f64> = q
                            .iter()
                            .filter(|x| x.good_share >= 0.9)
                            .filter_map(|x| x.mean_power_kw)
                            .collect();
                        if !q.is_empty() && good.len() == q.len() {
                            #[expect(clippy::cast_precision_loss, reason = "four quarters at most")]
                            let mean = good.iter().sum::<f64>() / good.len() as f64;
                            measured += mean;
                            rated += flexpool_telemetry::rated_kw(a);
                        }
                    }
                    let share = if total > 0.0 { rated / total } else { 0.0 };
                    let scheduled = kw[t];
                    // Measured assets against their share of the schedule (SR-003): a silent asset
                    // is neither zero nor delivered.
                    let deviation =
                        (share > 0.0).then(|| (measured - scheduled * share) / 1000.0 * r.hours);
                    if let Some(d) = deviation {
                        if d < 0.0 {
                            short -= d
                        } else {
                            long += d
                        }
                        value += d * prices[t];
                    }
                    if scheduled.abs() > 0.0 {
                        lowest = lowest.min(share);
                    }
                    scheduled_mwh += scheduled.abs() / 1000.0 * r.hours;
                    measured_mwh += measured.abs() / 1000.0 * r.hours;
                    units.push(DeliveryUnitView {
                        start: rfc3339(*start),
                        scheduled_mw: r2(scheduled / 1000.0),
                        measured_mw: (share > 0.0).then(|| r2(measured / 1000.0)),
                        share: r2(share),
                        deviation_mwh: deviation.map(|d| (d * 1000.0).round() / 1000.0 + 0.0),
                        price: prices[t],
                    });
                }
                let outlook = self.outlook(day, r, &kw, &batteries, prices, now_unix);
                PoolDeliveryView {
                    outlook,
                    pool: p.id.clone(),
                    name: p.name.clone(),
                    power_mw: r2(total / 1000.0),
                    completed: units.len(),
                    of: r.starts.len(),
                    scheduled_mwh: r2(scheduled_mwh),
                    measured_mwh: r2(measured_mwh),
                    short_mwh: r2(short),
                    long_mwh: r2(long),
                    value_eur: r2(value),
                    lowest_share: r2(lowest),
                    units,
                }
            })
            .collect();
        DeliveryView {
            day: day.to_string(),
            now: rfc3339(now),
            begins: r.starts.first().map(|s| rfc3339(*s)).unwrap_or_default(),
            ends: r
                .starts
                .last()
                .map(|s| rfc3339(*s + time::Duration::seconds(unit_secs)))
                .unwrap_or_default(),
            pools,
        }
    }

    /// The pool's outlook: impaired batteries now, the running unit projected, the next four
    /// by persistence, and bounded correction proposals. `None` outside the delivery day.
    fn outlook(
        &self,
        day: Date,
        r: &Release,
        kw: &[f64],
        batteries: &[flexpool_portfolio::Asset],
        prices: &[f64],
        now: i64,
    ) -> Option<OutlookView> {
        #[expect(clippy::cast_possible_truncation, reason = "a unit is minutes long")]
        let unit_secs = (r.hours * 3600.0).round() as i64;
        let first = r.starts.first()?.unix_timestamp();
        let n = r.starts.len();
        if now < first || now >= first + unit_secs * i64::try_from(n).ok()? {
            return None;
        }
        let u = usize::try_from((now - first) / unit_secs).ok()?;
        let unit_start = first + unit_secs * i64::try_from(u).ok()?;
        let volume = Market::from_rules(self.plans.forecasts().rules(), day)
            .ok()
            .map(|m| m.volume);
        let total: f64 = batteries.iter().map(flexpool_telemetry::rated_kw).sum();
        if total <= 0.0 {
            return None;
        }
        // Each battery now: its share of the schedule against its latest value.
        struct Seen {
            share: f64,
            /// Latest good power, kW; none: silent (unknown).
            power: Option<f64>,
            impaired: bool,
            id: String,
            quality: &'static str,
        }
        let seen: Vec<(Seen, &flexpool_portfolio::Asset)> = batteries
            .iter()
            .map(|a| {
                let rated = flexpool_telemetry::rated_kw(a);
                let share = rated / total;
                let state = self.telemetry.asset_now(a, now);
                let power = (state.quality == flexpool_telemetry::Quality::Good)
                    .then(|| state.power.map(|p| p.value))
                    .flatten();
                let setpoint = kw[u] * share;
                let impaired = power.is_none_or(|p| (p - setpoint).abs() > 0.1 * rated);
                let quality = match state.quality {
                    flexpool_telemetry::Quality::Good => "good",
                    flexpool_telemetry::Quality::Stale => "stale",
                    flexpool_telemetry::Quality::Invalid => "invalid",
                    flexpool_telemetry::Quality::Offline => "offline",
                };
                (
                    Seen {
                        share,
                        power,
                        impaired,
                        id: a.id.as_str().to_owned(),
                        quality,
                    },
                    a,
                )
            })
            .collect();
        // The running unit: energy so far from good values, the latest power for the rest; silent
        // batteries are unknown, never short (imbalance/SR-002).
        #[expect(clippy::cast_precision_loss, reason = "seconds of a unit")]
        let remaining_h = (unit_start + unit_secs - now) as f64 / 3600.0;
        let (mut deviation_kwh, mut unknown_kw) = (0.0, 0.0);
        for (s, a) in &seen {
            let setpoint = kw[u] * s.share;
            match s.power {
                Some(p) => {
                    let so_far: f64 = self
                        .telemetry
                        .quarters(a, unit_start, unit_start + unit_secs, now)
                        .iter()
                        .filter_map(|q| q.mean_power_kw.map(|m| m * q.good_share * 0.25))
                        .sum();
                    deviation_kwh += so_far + p * remaining_h - setpoint * r.hours;
                }
                None => unknown_kw += setpoint.abs(),
            }
        }
        let impaired: Vec<ImpairedView> = seen
            .iter()
            .filter(|(s, _)| s.impaired)
            .map(|(s, _)| ImpairedView {
                asset: s.id.clone(),
                setpoint_mw: r2(kw[u] * s.share / 1000.0),
                measured_mw: s.power.map(|p| r2(p / 1000.0)),
                quality: s.quality,
            })
            .collect();
        // The next four units by persistence: impaired reporting batteries keep their power.
        let units = (u + 1..n.min(u + 5))
            .map(|t| {
                let (mut dev_kw, mut unknown) = (0.0, 0.0);
                for (s, _) in seen.iter().filter(|(s, _)| s.impaired) {
                    let setpoint = kw[t] * s.share;
                    match s.power {
                        Some(p) => dev_kw += p - setpoint,
                        None => unknown += setpoint.abs(),
                    }
                }
                // Short → buy back; long → sell (imbalance/SR-003), on the volume step toward zero.
                let mw = volume
                    .and_then(|g| flexpool_core::quantize(dev_kw.abs() / 1000.0, g).ok())
                    .map(|q| q.value)
                    .filter(|v| !v.is_zero());
                OutlookUnitView {
                    start: rfc3339(r.starts[t]),
                    expected_deviation_mw: r2(dev_kw / 1000.0),
                    unknown_mw: r2(unknown / 1000.0),
                    proposal: mw.map(|mw| ProposalView {
                        side: if dev_kw < 0.0 { "buy" } else { "sell" },
                        mw: mw.to_string(),
                        price: prices[t],
                    }),
                }
            })
            .collect();
        Some(OutlookView {
            unit_start: rfc3339(r.starts[u]),
            projected_deviation_mwh: (deviation_kwh).round() / 1000.0 + 0.0,
            unknown_mw: r2(unknown_kw / 1000.0),
            impaired,
            units,
        })
    }

    /// The deviation alarm's conditions (010, FR-004): per pool, the current run of completed units
    /// off the schedule by more than the threshold of its battery power or measured below 90 %.
    fn conditions(&self, now: i64) -> Vec<Condition> {
        self.sync_dispatch();
        let f = self.plans.forecasts();
        let Ok(at) = OffsetDateTime::from_unix_timestamp(now) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (day, r) in self.traded() {
            let Some(prices) = f.published(day, at) else {
                continue;
            };
            let threshold = f
                .rules()
                .alarm("alarm.delivery-deviation", day)
                .ok()
                .and_then(|(a, _)| a.threshold)
                .and_then(|t| t.to_f64())
                .unwrap_or(0.1);
            let view = self.delivery_of(day, &r, &prices);
            for p in view.pools {
                let off = |u: &DeliveryUnitView| {
                    let scheduled = u.scheduled_mw.abs() > 0.0;
                    let deviates = u
                        .deviation_mwh
                        .is_some_and(|d| d.abs() / r.hours > threshold * p.power_mw);
                    (scheduled && u.share < 0.9) || deviates
                };
                let run: Vec<&DeliveryUnitView> =
                    p.units.iter().rev().take_while(|u| off(u)).collect();
                // Known when the unit completed: dated at its end, never before.
                #[expect(clippy::cast_possible_truncation, reason = "a unit is minutes long")]
                let completed = run.last().map(|first| {
                    OffsetDateTime::parse(&first.start, &Rfc3339).map_or(now, |s| {
                        s.unix_timestamp() + (r.hours * 3600.0).round() as i64
                    })
                });
                // The running unit's projection: the same alarm, as soon as it is seen.
                let projected = p.outlook.as_ref().is_some_and(|o| {
                    o.projected_deviation_mwh.abs() / r.hours > threshold * p.power_mw
                        || o.unknown_mw > 0.1 * p.power_mw
                });
                let early = {
                    let mut seen = lock(&self.off_since);
                    if projected {
                        Some(
                            *seen
                                .entry(p.pool.clone())
                                .or_insert(now - now.rem_euclid(60)),
                        )
                    } else {
                        seen.remove(&p.pool);
                        None
                    }
                };
                let since = match (completed, early) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
                if let Some(since) = since {
                    out.push(Condition {
                        rule: "alarm.delivery-deviation".into(),
                        subject: p.pool.clone(),
                        since,
                        affected: u32::try_from(run.len().max(1)).unwrap_or(u32::MAX),
                    });
                }
            }
        }
        out
    }

    /// The delivery view of `day`.
    fn delivery(&self, day: Date) -> Result<DeliveryView, Rejection> {
        self.sync_dispatch();
        let Some(r) = self.traded().get(&day).cloned() else {
            return Err(Box::new(
                ClientError::new(ErrorCode::NotFound, format!("nothing was traded for {day}"))
                    .into_response(),
            ));
        };
        let f = self.plans.forecasts();
        let Some(prices) = f.published(day, f.now()) else {
            return Err(Box::new(
                ClientError::new(
                    ErrorCode::NotYetKnown,
                    format!("prices for {day} are not published yet"),
                )
                .into_response(),
            ));
        };
        Ok(self.delivery_of(day, &r, &prices))
    }

    /// The pre-trade checks of `planned` now (book/SR-002).
    /// Every control for the rules of `day`, read from what the checks read (029-trading-controls/SR-002).
    fn controls(&self, day: Date) -> crate::controls::ControlsView {
        let pager = self.alarms.pager();
        crate::controls::controls(&crate::controls::Inputs {
            settings: self.plans.settings(),
            rules: self.plans.forecasts().rules(),
            rules_fingerprint: rules_fingerprint(),
            day,
            journal: self.alarms.journal_path().is_some(),
            paging: pager.map_or((0, 0), |p| {
                (
                    p.receivers_for(&crate::pager::Audience::Alarms).len(),
                    p.max_priority(),
                )
            }),
            access: &self.access,
            sandbox: self.telemetry.sandbox(),
        })
    }

    fn checks(&self, planned: &Planned) -> Vec<CheckView> {
        let settings = self.plans.settings();
        let now = self.plans.forecasts().now();
        let s = summary(&planned.pools, planned.hours);
        let mut largest = Decimal::ZERO;
        let mut over_rated = None;
        let mut outside = 0usize;
        let mut off_unit = 0usize;
        for p in &planned.pools {
            for o in &p.plan.orders {
                largest = largest.max(o.mw);
                if o.mw.to_f64().unwrap_or(f64::MAX) > p.rated_mw + 1e-9 {
                    over_rated = Some(p.name.clone());
                }
                let limit = o.limit.to_f64().unwrap_or(f64::NAN);
                if !(planned.market.lo..=planned.market.hi).contains(&limit) {
                    outside += 1;
                }
                if o.mw <= Decimal::ZERO || !planned.starts.contains(&o.start) {
                    off_unit += 1;
                }
            }
        }
        let max_mw = settings.max_order_mw;
        let max_buy = settings.max_day_buy_eur;
        #[expect(clippy::cast_precision_loss, reason = "a limit of at most 1e8")]
        let max_buy_f = max_buy as f64;
        let halt = self.alarms.halt();
        let lo_hi = (planned.market.lo, planned.market.hi);
        vec![
            CheckView {
                id: "order-size",
                passed: over_rated.is_none() && (max_mw == 0 || largest <= Decimal::from(max_mw)),
                value: largest.to_f64().unwrap_or(f64::NAN),
                limit: (max_mw > 0).then_some(f64::from(max_mw)),
                detail: over_rated.map(|p| format!("an order exceeds the rated power of {p}")),
            },
            CheckView {
                id: "day-buy",
                passed: max_buy == 0 || s.buy_eur <= max_buy_f,
                value: r2(s.buy_eur),
                limit: (max_buy > 0).then_some(max_buy_f),
                detail: None,
            },
            CheckView {
                id: "price-limits",
                #[expect(clippy::cast_precision_loss, reason = "a count of orders")]
                value: outside as f64,
                passed: outside == 0,
                limit: Some(0.0),
                detail: Some(format!("{} … {} EUR/MWh", lo_hi.0, lo_hi.1)),
            },
            CheckView {
                id: "units",
                passed: off_unit == 0,
                #[expect(clippy::cast_precision_loss, reason = "a count of orders")]
                value: off_unit as f64,
                limit: Some(0.0),
                detail: None,
            },
            CheckView {
                id: "gate",
                passed: now < planned.gate,
                #[expect(clippy::cast_precision_loss, reason = "seconds of a day")]
                value: (planned.gate - now).whole_seconds() as f64,
                limit: Some(0.0),
                detail: Some(rfc3339(planned.gate)),
            },
            CheckView {
                id: "halt",
                passed: halt.is_none(),
                value: if halt.is_some() { 1.0 } else { 0.0 },
                limit: Some(0.0),
                detail: halt.map(|h| format!("halted by {}: {}", h.by, h.reason)),
            },
        ]
    }

    /// Records the release of `planned` if every check passes — one critical section (book/SR-002).
    fn release(&self, planned: Planned, by: &str) -> Result<(), Rejection> {
        let mut releases = lock(&self.releases);
        let failing: Vec<String> = self
            .checks(&planned)
            .into_iter()
            .filter(|c| !c.passed)
            .map(|c| match (c.id, c.detail) {
                ("gate", Some(d)) => format!("gate: closed at {d}"),
                (_, Some(d)) => format!("{}: {d}", c.id),
                (_, None) => format!("{}: {} (limit {})", c.id, c.value, c.limit.unwrap_or(0.0)),
            })
            .collect();
        if !failing.is_empty() {
            return Err(conflict(format!("not released — {}", failing.join("; "))));
        }
        let s = summary(&planned.pools, planned.hours);
        if s.orders == 0 {
            return Err(conflict(
                "not released — the plan has no orders (the storage stays idle)",
            ));
        }
        let digest = digest(&planned.pools);
        // The routes are frozen here: a later portfolio edit cannot redirect this release (FX6).
        let routes: Vec<Option<RouteView>> = planned
            .pools
            .iter()
            .map(|p| self.plans.route(&p.id).map(RouteView::from))
            .collect();
        let routes_fp = routes_fingerprint(
            planned
                .pools
                .iter()
                .map(|p| p.id.as_str())
                .zip(routes.iter().map(Option::as_ref)),
        );
        // The decision record: every input a replay needs, as key=value; the routes in full, so a
        // restart restores the release with them; the controls in force, so the journal names
        // them for this order set (029-trading-controls/SR-003).
        let st = planned.settings;
        let controls = self.controls(planned.day).fingerprint;
        let mut text = format!(
            "day={} model={} risk={} issued={} round_trip={} cycle_cost={} max_order_mw={} rules=sha256:{} orders={} mwh={:.1} buy_eur={:.0} digest=sha256:{digest} routes=sha256:{routes_fp} controls={controls}",
            planned.day,
            planned.model,
            planned.risk.name(),
            rfc3339(planned.issued_at),
            st.round_trip_percent,
            st.cycle_cost,
            st.max_order_mw,
            rules_fingerprint(),
            s.orders,
            s.mwh,
            s.buy_eur
        );
        for (p, r) in planned.pools.iter().zip(&routes) {
            if let Some(r) = r {
                let _ = write!(text, " route.{}={}", p.id, route_line(Some(r)));
            }
        }
        // Journal before effect (book/SR-003).
        let record = self
            .alarms
            .act(
                by,
                Action::Trading {
                    kind: Kind::Released,
                    text,
                },
            )
            .map_err(|e| rejected(&e))?
            .ok_or_else(|| conflict("not released"))?;
        let day = planned.day;
        releases.insert(
            day,
            Release {
                model: planned.model,
                risk: planned.risk,
                issued_at: planned.issued_at,
                at: record.body.at,
                by: by.to_owned(),
                digest,
                summary: s,
                starts: planned.starts,
                hours: planned.hours,
                pools: planned.pools,
                routes,
                withdrawn: None,
                ida: None,
            },
        );
        if let Some(r) = releases.get(&day) {
            self.traded
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(day, Arc::new(r.clone()));
        }
        Ok(())
    }

    /// Restores the journal's releases once, before the book's first answer: the journal is the
    /// system of record (D32), so what was released before a restart is still released after it,
    /// nominated to the routes it was released with (FX6).
    async fn ready(&self) {
        self.restored
            .get_or_init(|| async {
                self.restore().await;
                self.restore_ida().await;
            })
            .await;
    }

    /// Restores every release of the last days that no halt withdrew, from its record: the
    /// orders recomputed from the recorded inputs and checked against the recorded digest, the
    /// routes as recorded (D32, FX6). A release that cannot be restored is logged as an error.
    async fn restore(&self) {
        let now = self.plans.forecasts().now();
        let since = now.date() - time::Duration::days(2);
        let withdrawn: Vec<(u64, String)> = self
            .alarms
            .records_of(Kind::Withdrawn)
            .into_iter()
            .map(|r| (r.seq, r.body.text.unwrap_or_default()))
            .collect();
        let mut latest: BTreeMap<Date, flexpool_alarms::Record> = BTreeMap::new();
        for r in self.alarms.records_of(Kind::Released) {
            let day = r.body.text.as_deref().and_then(|t| {
                fields(t).get("day").and_then(|d| {
                    Date::parse(d, time::macros::format_description!("[year]-[month]-[day]")).ok()
                })
            });
            if let Some(day) = day.filter(|d| *d >= since) {
                latest.insert(day, r);
            }
        }
        for (day, record) in latest {
            let tag = format!("{day}:");
            if withdrawn
                .iter()
                .any(|(seq, t)| *seq > record.seq && t.starts_with(&tag))
            {
                continue;
            }
            match self.rebuild(day, &record).await {
                Ok(r) => {
                    tracing::info!(%day, orders = r.summary.orders, "release restored from the journal");
                    self.traded
                        .write()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(day, Arc::new(r.clone()));
                    lock(&self.releases).insert(day, r);
                }
                Err(e) => {
                    tracing::error!(%day, seq = record.seq, error = %e, "a release in the journal cannot be restored: its day is not nominated")
                }
            }
        }
    }

    async fn rebuild(
        &self,
        day: Date,
        record: &flexpool_alarms::Record,
    ) -> Result<Release, String> {
        let text = record.body.text.clone().unwrap_or_default();
        let f = fields(&text);
        let (model, risk, issued, settings) =
            recorded_inputs(&f).ok_or("the record does not name every input")?;
        let planned = self
            .plans
            .planned_at_now(day, model, risk, issued, settings)
            .await
            .map_err(|e| match e {
                Problem::NotFound(e) => e,
                Problem::Plan(e) => e.to_string(),
            })?;
        let digest = digest(&planned.pools);
        if Some(format!("sha256:{digest}").as_str()) != f.get("digest").copied() {
            return Err("the recomputed orders differ from the recorded ones".into());
        }
        let routes: Vec<Option<RouteView>> = if f.contains_key("routes") {
            let recorded = recorded_routes(&f);
            let routes: Vec<_> = planned
                .pools
                .iter()
                .map(|p| recorded.get(&p.id).cloned())
                .collect();
            let fp = routes_fingerprint(
                planned
                    .pools
                    .iter()
                    .map(|p| p.id.as_str())
                    .zip(routes.iter().map(Option::as_ref)),
            );
            if Some(format!("sha256:{fp}").as_str()) != f.get("routes").copied() {
                return Err("the recorded routes do not match their fingerprint".into());
            }
            routes
        } else {
            tracing::warn!(%day, "the release record names no routes (before 0.7): nominated to the portfolio's current routes");
            planned
                .pools
                .iter()
                .map(|p| self.plans.route(&p.id).map(RouteView::from))
                .collect()
        };
        Ok(Release {
            model: planned.model,
            risk: planned.risk,
            issued_at: planned.issued_at,
            at: record.body.at,
            by: record.body.who.clone().unwrap_or_default(),
            summary: summary(&planned.pools, planned.hours),
            digest,
            starts: planned.starts,
            hours: planned.hours,
            pools: planned.pools,
            routes,
            withdrawn: None,
            ida: None,
        })
    }

    /// Halts trading and withdraws released orders whose gate has not passed — one critical section.
    fn halt(&self, by: &str, reason: String) -> Result<(), Rejection> {
        let mut releases = lock(&self.releases);
        let halted = self
            .alarms
            .act(
                by,
                Action::Trading {
                    kind: Kind::Halted,
                    text: reason,
                },
            )
            .map_err(|e| rejected(&e))?;
        let Some(halted) = halted else { return Ok(()) };
        let now = self.plans.forecasts().now();
        for (day, r) in releases.iter_mut() {
            let open = self.plans.forecasts().gate(*day).is_some_and(|g| now < g);
            if open && r.withdrawn.is_none() {
                let text = format!(
                    "{day}: {} orders withdrawn by the halt (sha256:{})",
                    r.summary.orders, r.digest
                );
                self.alarms
                    .act(
                        by,
                        Action::Trading {
                            kind: Kind::Withdrawn,
                            text,
                        },
                    )
                    .map_err(|e| rejected(&e))?;
                r.withdrawn = Some((halted.body.at, by.to_owned()));
                self.traded
                    .write()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(day);
            } else if r.withdrawn.is_none() && self.withdraw_ida(*day, r, halted.body.at, by)? {
                self.traded
                    .write()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(*day, Arc::new(r.clone()));
            }
        }
        Ok(())
    }

    fn resume(&self, by: &str, reason: String) -> Result<(), Rejection> {
        let _releases = lock(&self.releases);
        if self.alarms.halt().is_none() {
            return Err(conflict("trading is not halted"));
        }
        self.alarms
            .act(
                by,
                Action::Trading {
                    kind: Kind::Resumed,
                    text: reason,
                },
            )
            .map_err(|e| rejected(&e))?;
        Ok(())
    }

    fn halt_view(&self) -> HaltView {
        match self.alarms.halt() {
            Some(h) => HaltView {
                halted: true,
                since: Some(unix(h.since)),
                by: Some(h.by),
                reason: Some(h.reason),
            },
            None => HaltView {
                halted: false,
                since: None,
                by: None,
                reason: None,
            },
        }
    }

    /// Positions from executing the released orders on paper (FR-007).
    fn positions(&self, r: &Release, prices: &[f64], ida: Option<&[f64]>) -> Vec<PositionView> {
        r.pools
            .iter()
            .zip(&r.routes)
            .zip(Self::ida_auction(r, prices, ida))
            .map(|((p, route), ida)| {
                let (fills, pnl) = execute(&p.plan.orders, &r.starts, prices, &p.storage, r.hours);
                let (mut bought, mut sold, mut filled) = (0.0, 0.0, 0);
                for (f, o) in fills.iter().zip(&p.plan.orders) {
                    if f.filled {
                        filled += 1;
                    }
                    match o.side {
                        Side::Buy => bought += f.mw * r.hours,
                        Side::Sell => sold += f.mw * r.hours,
                    }
                }
                let da = AuctionView {
                    auction: "da",
                    bought_mwh: r2(bought),
                    sold_mwh: r2(sold),
                    pnl: r2(pnl),
                    filled,
                    orders: p.plan.orders.len(),
                };
                let auctions: Vec<AuctionView> = std::iter::once(da).chain(ida).collect();
                let sum = |f: fn(&AuctionView) -> f64| r2(auctions.iter().map(f).sum());
                PositionView {
                    pool: p.id.clone(),
                    name: p.name.clone(),
                    bought_mwh: sum(|a| a.bought_mwh),
                    sold_mwh: sum(|a| a.sold_mwh),
                    pnl: sum(|a| a.pnl),
                    filled: auctions.iter().map(|a| a.filled).sum(),
                    orders: auctions.iter().map(|a| a.orders).sum(),
                    route: route.clone(),
                    next_route: self
                        .plans
                        .route(&p.id)
                        .map(RouteView::from)
                        .filter(|now| Some(now) != route.as_ref()),
                    auctions,
                }
            })
            .collect()
    }

    fn view(
        &self,
        day: Date,
        planned: Result<&Planned, String>,
        ida_plan: Option<Result<Arc<crate::plan::IdaPlanned>, String>>,
    ) -> BookView {
        let f = self.plans.forecasts();
        let now = f.now();
        let gate = f.gate(day);
        let published = f.published(day, now);
        let ida_prices = self.ida_prices(day, now);
        let settings = self.plans.settings();
        let release = lock(&self.releases).get(&day).cloned();
        let positions = match (&release, &published) {
            (Some(r), Some(prices)) if r.withdrawn.is_none() => {
                self.positions(r, prices, ida_prices.as_deref())
            }
            _ => Vec::new(),
        };
        let ida1 = self.ida_view(day, release.as_ref(), ida_plan);
        let (plan, checks, plan_problem) = match planned {
            Ok(p) => {
                let s = summary(&p.pools, p.hours);
                (
                    Some(PlanSummaryView {
                        model: p.model.clone(),
                        risk: p.risk.name().to_owned(),
                        issued_at: rfc3339(p.issued_at),
                        orders: s.orders,
                        mwh: r2(s.mwh),
                        buy_eur: r2(s.buy_eur),
                    }),
                    self.checks(p),
                    None,
                )
            }
            Err(e) => (None, Vec::new(), Some(e)),
        };
        BookView {
            day: day.to_string(),
            now: rfc3339(now),
            gate: gate.map(rfc3339),
            gate_passed: gate.is_some_and(|g| now >= g),
            published: published.is_some(),
            halt: self.halt_view(),
            limits: LimitsView {
                max_order_mw: settings.max_order_mw,
                max_day_buy_eur: settings.max_day_buy_eur,
            },
            can_release: plan.as_ref().is_some_and(|p| p.orders > 0)
                && checks.iter().all(|c| c.passed),
            plan,
            plan_problem,
            checks,
            release: release.map(|r| ReleaseView {
                model: r.model,
                risk: r.risk.name().to_owned(),
                issued_at: rfc3339(r.issued_at),
                at: unix(r.at),
                by: r.by,
                digest: r.digest,
                orders: r.summary.orders,
                mwh: r2(r.summary.mwh),
                buy_eur: r2(r.summary.buy_eur),
                withdrawn_at: r.withdrawn.as_ref().map(|w| unix(w.0)),
                withdrawn_by: r.withdrawn.map(|w| w.1),
            }),
            positions,
            ida1,
        }
    }

    /// The day's current release and its prices, or why there is nothing to schedule.
    fn traded_day(&self, day: Date) -> Result<Traded, Rejection> {
        let f = self.plans.forecasts();
        let Some(prices) = f.published(day, f.now()) else {
            return Err(Box::new(
                ClientError::new(
                    ErrorCode::NotYetKnown,
                    format!("prices for {day} are not published yet"),
                )
                .into_response(),
            ));
        };
        let Some(r) = lock(&self.releases)
            .get(&day)
            .cloned()
            .filter(|r| r.withdrawn.is_none())
        else {
            return Err(Box::new(
                ClientError::new(
                    ErrorCode::NotFound,
                    format!("nothing was released for {day}: nothing traded"),
                )
                .into_response(),
            ));
        };
        let ida = self.ida_prices(day, f.now());
        Ok((r, prices.to_vec(), ida))
    }

    /// Whole kW of every pool in every quarter of the Berlin day, sell positive, through the one
    /// quantisation boundary. The CSV and the nomination both print these, so they cannot disagree
    /// (fahrplan/SR-002).
    fn quarter_kw(
        r: &Release,
        prices: &[f64],
        ida: Option<&[f64]>,
        day: &BusinessDay,
    ) -> Result<Vec<Vec<i64>>, Rejection> {
        let step = time::Duration::minutes((r.hours * 60.0).round() as i64);
        Self::filled_kw(r, prices, ida)
            .iter()
            .map(|kw| {
                per_quarter(&r.starts, step, kw, day)
                    .into_iter()
                    .map(|kw| whole_kw(kw).map_err(|why| internal(&why)))
                    .collect()
            })
            .collect()
    }

    /// The Fahrplan CSV: pool and Berlin quarter, MW (sell positive), formula-neutral (book/SR-005).
    fn schedule(&self, day: Date) -> Result<String, Rejection> {
        let (r, prices, ida) = self.traded_day(day)?;
        let business = business_day(day)?;
        let mut out = String::from("pool,start_utc,end_utc,mw\n");
        for (p, kw) in r
            .pools
            .iter()
            .zip(Self::quarter_kw(&r, &prices, ida.as_deref(), &business)?)
        {
            for (q, kw) in business.quarters().zip(kw) {
                let _ = writeln!(
                    out,
                    "{},{},{},{}",
                    cell(&p.id),
                    rfc3339(q.start()),
                    rfc3339(q.end()),
                    Decimal::new(kw, 3)
                );
            }
        }
        Ok(out)
    }

    /// The day's nomination for mako: per pool its route and whole kW per quarter and direction
    /// (fahrplan/FR-003).
    fn nomination(&self, day: Date) -> Result<NominationView, Rejection> {
        let (r, prices, ida) = self.traded_day(day)?;
        let business = business_day(day)?;
        let mut pools = Vec::with_capacity(r.pools.len());
        for ((p, route), kw) in r.pools.iter().zip(&r.routes).zip(Self::quarter_kw(
            &r,
            &prices,
            ida.as_deref(),
            &business,
        )?) {
            let sell_kw = kw.iter().map(|k| (*k).max(0)).collect();
            let buy_kw = kw.iter().map(|k| (-*k).max(0)).collect();
            pools.push(PoolNominationView {
                pool: p.id.clone(),
                name: p.name.clone(),
                route: route.clone(),
                sell_kw,
                buy_kw,
            });
        }
        Ok(NominationView {
            revision: nomination_revision(day, business.len(), &pools),
            day: day.to_string(),
            start_utc: rfc3339(business.start()),
            end_utc: rfc3339(business.end()),
            resolution: "PT15M",
            quarters: business.len(),
            release: NominationRelease {
                digest: r.digest.clone(),
                at: unix(r.at),
            },
            pools,
        })
    }
}

/// `kw` per product (starting at `starts`, each `step` long) spread over the quarters of `day`:
/// a product fills every quarter it covers; a quarter no product covers is 0.
fn per_quarter(
    starts: &[OffsetDateTime],
    step: time::Duration,
    kw: &[f64],
    day: &BusinessDay,
) -> Vec<f64> {
    day.quarters()
        .map(|q| {
            starts
                .iter()
                .zip(kw)
                .find(|(s, _)| **s <= q.start() && q.start() < **s + step)
                .map_or(0.0, |(_, k)| *k)
        })
        .collect()
}

/// A planner kW as a whole market kW (nearest, ties to even), through the one quantisation boundary.
fn whole_kw(kw: f64) -> Result<i64, String> {
    use flexpool_core::quantize::{Granularity, RoundDirection, quantize};
    let step = Granularity::new(Decimal::ONE, RoundDirection::NearestHalfEven)
        .map_err(|e| e.to_string())?;
    quantize(kw, step)
        .map_err(|e| e.to_string())?
        .value
        .to_i64()
        .ok_or_else(|| format!("{kw} kW does not fit whole kW"))
}

fn business_day(day: Date) -> Result<BusinessDay, Rejection> {
    BusinessDay::new(day).map_err(|e| {
        Box::new(ClientError::new(ErrorCode::InvalidRequest, e.to_string()).into_response())
    })
}

fn internal(why: &str) -> Rejection {
    tracing::error!(why, "the nomination failed");
    Box::new(ClientError::new(ErrorCode::Internal, "the nomination failed").into_response())
}

/// A text cell, quoted, with a leading formula character neutralised (OWASP CSV injection).
pub fn cell(text: &str) -> String {
    let neutral = if text.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{text}")
    } else {
        text.to_owned()
    };
    format!("\"{}\"", neutral.replace('"', "\"\""))
}

// ── views ──────────────────────────────────────────────────────────────────────────────────────

/// The kill switch.
#[derive(Debug, Serialize, ToSchema)]
pub struct HaltView {
    /// Trading is halted.
    pub halted: bool,
    /// Since (RFC 3339).
    pub since: Option<String>,
    /// Who halted.
    pub by: Option<String>,
    /// Why.
    pub reason: Option<String>,
}

/// A pre-trade check.
#[derive(Debug, Serialize, ToSchema)]
pub struct CheckView {
    /// `order-size`, `day-buy`, `price-limits`, `units`, `gate` or `halt`.
    pub id: &'static str,
    /// Passed.
    pub passed: bool,
    /// The plan's value: MW (`order-size`), € (`day-buy`), orders (`price-limits`, `units`),
    /// seconds to the gate (`gate`), 1 if halted (`halt`).
    pub value: f64,
    /// The limit in the same unit; none for no limit (`order-size`: the rated power then).
    pub limit: Option<f64>,
    /// Context: the price range, the gate, the halt, or the pool over its rating.
    pub detail: Option<String>,
}

/// The plan offered for release.
#[derive(Debug, Serialize, ToSchema)]
pub struct PlanSummaryView {
    /// Forecast model.
    pub model: String,
    /// Risk setting.
    pub risk: String,
    /// Forecast issue time.
    pub issued_at: String,
    /// Orders.
    pub orders: usize,
    /// Energy of all orders, MWh.
    pub mwh: f64,
    /// Worst-case purchase, €.
    pub buy_eur: f64,
}

/// The release of a day.
#[derive(Debug, Serialize, ToSchema)]
pub struct ReleaseView {
    /// Forecast model.
    pub model: String,
    /// Risk setting.
    pub risk: String,
    /// Forecast issue time.
    pub issued_at: String,
    /// Released at.
    pub at: String,
    /// Released by.
    pub by: String,
    /// SHA-256 of the order set.
    pub digest: String,
    /// Orders.
    pub orders: usize,
    /// Energy of all orders, MWh.
    pub mwh: f64,
    /// Worst-case purchase, €.
    pub buy_eur: f64,
    /// Withdrawn by a halt at.
    pub withdrawn_at: Option<String>,
    /// Withdrawn by.
    pub withdrawn_by: Option<String>,
}

/// One pool's position after the auction (paper).
#[derive(Debug, Serialize, ToSchema)]
pub struct PositionView {
    /// Pool id.
    pub pool: String,
    /// Pool name.
    pub name: String,
    /// MWh bought.
    pub bought_mwh: f64,
    /// MWh sold.
    pub sold_mwh: f64,
    /// Paper P&L, € (energy left above the start at the day's mean price).
    pub pnl: f64,
    /// Orders filled.
    pub filled: usize,
    /// Orders released.
    pub orders: usize,
    /// Where its Fahrplan is nominated: the route frozen at release; none if the portfolio named
    /// none then.
    pub route: Option<RouteView>,
    /// The portfolio's route now, when it differs from the released one: it applies from the next
    /// release; this one stays nominated as released.
    pub next_route: Option<RouteView>,
    /// Per auction: the day-ahead, and IDA1 once its results are known (030). The totals above are
    /// their sums.
    pub auctions: Vec<AuctionView>,
}

/// A pool's Fahrplan route (ESS parties, area and the AS4 recipient).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct RouteView {
    /// The pool's Bilanzkreis (EIC): the sender, out when selling.
    pub balance_group: String,
    /// The other Bilanzkreis (EIC): in when selling, out when buying.
    pub counterparty: String,
    /// The control area (EIC, object type Y).
    pub control_area: String,
    /// The TSO, the receiver (EIC, object type X).
    pub tso: String,
    /// The TSO's market-partner id: the AS4 recipient.
    pub tso_mp_id: String,
}

impl From<flexpool_portfolio::FahrplanRoute> for RouteView {
    fn from(r: flexpool_portfolio::FahrplanRoute) -> Self {
        Self {
            balance_group: r.balance_group.to_string(),
            counterparty: r.counterparty.to_string(),
            control_area: r.control_area.to_string(),
            tso: r.tso.to_string(),
            tso_mp_id: r.tso_mp_id.to_string(),
        }
    }
}

/// `GET /api/v1/book/day-ahead/nomination`: what mako needs to nominate the day's Fahrplan.
#[derive(Debug, Serialize, ToSchema)]
pub struct NominationView {
    /// Delivery day (Berlin).
    pub day: String,
    /// Its first instant (RFC 3339, UTC).
    pub start_utc: String,
    /// Its end, exclusive (RFC 3339, UTC).
    pub end_utc: String,
    /// The value resolution (ISO 8601): `PT15M`.
    pub resolution: &'static str,
    /// Values per series: 92, 96 or 100.
    pub quarters: u16,
    /// `sha256:` over the day, the quarters and per pool its route and both series: equal on every
    /// read of one release, different when anything nominated changes. An equal revision is a
    /// retry, a new one a revision.
    pub revision: String,
    /// The release the values come from.
    pub release: NominationRelease,
    /// Per pool.
    pub pools: Vec<PoolNominationView>,
}

/// The release behind a nomination.
#[derive(Debug, Serialize, ToSchema)]
pub struct NominationRelease {
    /// SHA-256 of the released order set.
    pub digest: String,
    /// When it was released (RFC 3339).
    pub at: String,
}

/// One pool's nomination: two directed series of whole kW per quarter.
#[derive(Debug, Serialize, ToSchema)]
pub struct PoolNominationView {
    /// Pool id.
    pub pool: String,
    /// Pool name.
    pub name: String,
    /// The route frozen at release; none means the pool cannot be nominated.
    pub route: Option<RouteView>,
    /// Selling (out = the pool's Bilanzkreis), kW per quarter, ≥ 0.
    pub sell_kw: Vec<i64>,
    /// Buying (out = the counterparty), kW per quarter, ≥ 0.
    pub buy_kw: Vec<i64>,
}

/// One completed market time unit of a pool's delivery.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DeliveryUnitView {
    /// Start (RFC 3339).
    pub start: String,
    /// The Fahrplan, MW (sell positive).
    pub scheduled_mw: f64,
    /// The batteries' measured mean power, MW (feed-in positive); none if nothing was measured.
    pub measured_mw: Option<f64>,
    /// Share of the pool's battery power with good measurements, 0–1.
    pub share: f64,
    /// Measured minus the measured assets' share of the schedule, MWh (negative: short).
    pub deviation_mwh: Option<f64>,
    /// The unit's day-ahead price, €/MWh.
    pub price: f64,
}

/// A pool's delivery against its schedule.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PoolDeliveryView {
    /// Pool id.
    pub pool: String,
    /// Pool name.
    pub name: String,
    /// The batteries' rated power, MW.
    pub power_mw: f64,
    /// Units completed.
    pub completed: usize,
    /// Units of the day.
    pub of: usize,
    /// Scheduled energy so far (charge and discharge), MWh.
    pub scheduled_mwh: f64,
    /// Measured energy so far (charge and discharge), MWh.
    pub measured_mwh: f64,
    /// Delivered less than scheduled, MWh.
    pub short_mwh: f64,
    /// Delivered more than scheduled, MWh.
    pub long_mwh: f64,
    /// The deviation valued at the day-ahead price, € — an approximation of the imbalance price
    /// (reBAP), which the TSOs publish after delivery.
    pub value_eur: f64,
    /// The lowest measured share of a scheduled unit, 0–1.
    pub lowest_share: f64,
    /// The completed units.
    pub units: Vec<DeliveryUnitView>,
    /// During the delivery day: the running unit and the next hour.
    pub outlook: Option<OutlookView>,
}

/// A battery not following its setpoint now.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ImpairedView {
    /// Asset id.
    pub asset: String,
    /// Its share of the schedule now, MW (sell positive).
    pub setpoint_mw: f64,
    /// Its latest good power, MW; none: silent (unknown).
    pub measured_mw: Option<f64>,
    /// `good`, `stale`, `invalid` or `offline`.
    pub quality: &'static str,
}

/// A correction to trade in intraday — advice, never sent.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ProposalView {
    /// `buy` for a shortfall, `sell` for a surplus.
    pub side: &'static str,
    /// MW on the volume step, rounded toward zero.
    pub mw: String,
    /// The unit's day-ahead price, €/MWh — orientation only.
    pub price: f64,
}

/// One upcoming unit of the outlook.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct OutlookUnitView {
    /// Start (RFC 3339).
    pub start: String,
    /// Expected deviation from known impairments, MW (negative: short).
    pub expected_deviation_mw: f64,
    /// Scheduled MW of silent batteries: unknown, not short.
    pub unknown_mw: f64,
    /// The correction, if above the volume step.
    pub proposal: Option<ProposalView>,
}

/// The running unit and the next hour.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct OutlookView {
    /// The running unit's start.
    pub unit_start: String,
    /// Its projected deviation from good values, MWh (negative: short).
    pub projected_deviation_mwh: f64,
    /// Its scheduled MW of silent batteries.
    pub unknown_mw: f64,
    /// Batteries off their setpoint or silent now.
    pub impaired: Vec<ImpairedView>,
    /// The next four units.
    pub units: Vec<OutlookUnitView>,
}

/// A traded day's delivery.
#[derive(Debug, Serialize, ToSchema)]
pub struct DeliveryView {
    /// Delivery day.
    pub day: String,
    /// Now.
    pub now: String,
    /// The first unit's start.
    pub begins: String,
    /// The last unit's end.
    pub ends: String,
    /// Per pool.
    pub pools: Vec<PoolDeliveryView>,
}

/// The pre-trade limits in force.
#[derive(Debug, Serialize, ToSchema)]
pub struct LimitsView {
    /// Largest order, MW (0: rated power).
    pub max_order_mw: u32,
    /// Largest worst-case purchase per day, € (0: none).
    pub max_day_buy_eur: u64,
}

/// The book of a day.
#[derive(Debug, Serialize, ToSchema)]
pub struct BookView {
    /// Delivery day.
    pub day: String,
    /// Now (the test clock in the sandbox).
    pub now: String,
    /// The day-ahead gate.
    pub gate: Option<String>,
    /// The gate has passed.
    pub gate_passed: bool,
    /// Prices are published.
    pub published: bool,
    /// The kill switch.
    pub halt: HaltView,
    /// The limits.
    pub limits: LimitsView,
    /// The plan offered for release (model and risk as asked).
    pub plan: Option<PlanSummaryView>,
    /// Why there is no plan.
    pub plan_problem: Option<String>,
    /// The pre-trade checks of that plan now.
    pub checks: Vec<CheckView>,
    /// Every check passes and the plan has orders.
    pub can_release: bool,
    /// The release of the day.
    pub release: Option<ReleaseView>,
    /// After publication: positions from the released orders.
    pub positions: Vec<PositionView>,
    /// The first intraday auction (030); none without IDA1 rules for the day.
    pub ida1: Option<IdaView>,
}

// ── routes ─────────────────────────────────────────────────────────────────────────────────────

/// A release.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ReleaseRequest {
    /// Delivery day (default: the replayed day).
    pub day: Option<String>,
    /// Forecast model (default `blend`).
    pub model: Option<String>,
    /// `neutral`, `balanced` (default) or `cautious`.
    pub risk: Option<String>,
}

/// A halt or resume.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ReasonRequest {
    /// 1–500 characters, no control characters but newline.
    pub reason: String,
}

/// The book's day query.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DayParams {
    /// Delivery day `YYYY-MM-DD` (default: the replayed day).
    pub day: Option<String>,
}

async fn planned(
    b: &Arc<Book>,
    q: &PlanParams,
) -> Result<(Date, Result<Planned, String>), Rejection> {
    let (day, model, risk) =
        crate::plan::parse(b.plans.forecasts(), q).map_err(|e| Box::new(e.into_response()))?;
    let planned = b
        .plans
        .planned_now(day, model, risk)
        .await
        .map_err(|e| match e {
            Problem::NotFound(d) => d,
            Problem::Plan(e) => e.to_string(),
        });
    Ok((day, planned))
}

/// The book of a day: halt, checks of the chosen plan, release and positions.
#[utoipa::path(get, path = "/api/v1/book/day-ahead", tag = "book", params(PlanParams),
    responses((status = 200, description = "The book", body = BookView),
              (status = 400, description = "Bad day or risk", body = crate::ProblemSchema)),
    extensions(("x-mcp" = json!({"tool": "get_book", "level": "read"}))))]
async fn get_book(State(b): State<Arc<Book>>, Query(q): Query<PlanParams>) -> Response {
    b.ready().await;
    match planned(&b, &q).await {
        Ok((day, p)) => {
            let ida = b.ida_plan(day).await;
            Json(b.view(day, p.as_ref().map_err(Clone::clone), ida)).into_response()
        }
        Err(r) => *r,
    }
}

/// Releases the chosen plan's orders after every pre-trade check (book/SR-002).
#[utoipa::path(post, path = "/api/v1/book/day-ahead/release", tag = "book", request_body = ReleaseRequest,
    responses((status = 200, description = "Released and journaled", body = BookView),
              (status = 404, description = "No plan", body = crate::ProblemSchema),
              (status = 409, description = "Halted, gate passed or a check failed", body = crate::ProblemSchema),
              (status = 415, description = "Body is not JSON", body = crate::ProblemSchema)))]
async fn release(
    State(b): State<Arc<Book>>,
    identity: Option<Extension<Identity>>,
    Json(r): Json<ReleaseRequest>,
) -> Response {
    b.ready().await;
    let q = PlanParams {
        day: r.day,
        model: r.model,
        risk: r.risk,
    };
    let (day, planned) = match planned(&b, &q).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let planned = match planned {
        Ok(p) => p,
        Err(e) => return ClientError::new(ErrorCode::NotFound, e).into_response(),
    };
    let by = who(identity);
    let b2 = Arc::clone(&b);
    let done = tokio::task::spawn_blocking(move || b2.release(planned, &by)).await;
    match done {
        Ok(Ok(())) => {
            get_book(
                State(b),
                Query(PlanParams {
                    day: Some(day.to_string()),
                    model: q.model,
                    risk: q.risk,
                }),
            )
            .await
        }
        Ok(Err(r)) => *r,
        Err(_) => ClientError::new(ErrorCode::Internal, "the release failed").into_response(),
    }
}

/// The kill switch, light — for the banner on every view.
#[utoipa::path(get, path = "/api/v1/book/halt", tag = "book",
    responses((status = 200, description = "Halted or not", body = HaltView)))]
async fn get_halt(State(b): State<Arc<Book>>) -> Response {
    b.ready().await;
    Json(b.halt_view()).into_response()
}

/// Halts trading with a reason; withdraws released orders whose gate has not passed.
#[utoipa::path(post, path = "/api/v1/book/halt", tag = "book", request_body = ReasonRequest,
    responses((status = 200, description = "Halted and journaled", body = HaltView),
              (status = 400, description = "Bad reason", body = crate::ProblemSchema),
              (status = 415, description = "Body is not JSON", body = crate::ProblemSchema)))]
async fn halt(
    State(b): State<Arc<Book>>,
    identity: Option<Extension<Identity>>,
    Json(r): Json<ReasonRequest>,
) -> Response {
    b.ready().await;
    let by = who(identity);
    let b2 = Arc::clone(&b);
    match tokio::task::spawn_blocking(move || b2.halt(&by, r.reason)).await {
        Ok(Ok(())) => Json(b.halt_view()).into_response(),
        Ok(Err(r)) => *r,
        Err(_) => ClientError::new(ErrorCode::Internal, "the halt failed").into_response(),
    }
}

/// Resumes trading with a reason; withdrawn orders stay withdrawn.
#[utoipa::path(post, path = "/api/v1/book/resume", tag = "book", request_body = ReasonRequest,
    responses((status = 200, description = "Resumed and journaled", body = HaltView),
              (status = 400, description = "Bad reason", body = crate::ProblemSchema),
              (status = 409, description = "Not halted", body = crate::ProblemSchema)))]
async fn resume(
    State(b): State<Arc<Book>>,
    identity: Option<Extension<Identity>>,
    Json(r): Json<ReasonRequest>,
) -> Response {
    b.ready().await;
    let by = who(identity);
    let b2 = Arc::clone(&b);
    match tokio::task::spawn_blocking(move || b2.resume(&by, r.reason)).await {
        Ok(Ok(())) => Json(b.halt_view()).into_response(),
        Ok(Err(r)) => *r,
        Err(_) => ClientError::new(ErrorCode::Internal, "the resume failed").into_response(),
    }
}

/// The traded schedule (Fahrplan) as CSV: pool, start, end, MW — sell positive.
#[utoipa::path(get, path = "/api/v1/book/day-ahead/schedule.csv", tag = "book", params(DayParams),
    responses((status = 200, description = "Fahrplan", content_type = "text/csv", body = String),
              (status = 404, description = "Nothing released", body = crate::ProblemSchema),
              (status = 425, description = "Prices not published yet", body = crate::ProblemSchema)))]
async fn schedule(State(b): State<Arc<Book>>, Query(q): Query<DayParams>) -> Response {
    b.ready().await;
    let q = PlanParams {
        day: q.day,
        model: None,
        risk: None,
    };
    let day = match crate::plan::parse(b.plans.forecasts(), &q) {
        Ok((day, _, _)) => day,
        Err(e) => return e.into_response(),
    };
    match b.schedule(day) {
        Ok(csv) => (
            [
                (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_owned()),
                (
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"fahrplan-{day}.csv\""),
                ),
            ],
            csv,
        )
            .into_response(),
        Err(r) => *r,
    }
}

/// The day's Fahrplan nomination: per pool the route and whole kW per quarter and direction.
#[utoipa::path(get, path = "/api/v1/book/day-ahead/nomination", tag = "book", params(DayParams),
    responses((status = 200, description = "Nomination", body = NominationView),
              (status = 404, description = "Nothing released", body = crate::ProblemSchema),
              (status = 425, description = "Prices not published yet", body = crate::ProblemSchema)))]
async fn nomination(State(b): State<Arc<Book>>, Query(q): Query<DayParams>) -> Response {
    b.ready().await;
    let q = PlanParams {
        day: q.day,
        model: None,
        risk: None,
    };
    let day = match crate::plan::parse(b.plans.forecasts(), &q) {
        Ok((day, _, _)) => day,
        Err(e) => return e.into_response(),
    };
    match b.nomination(day) {
        Ok(n) => Json(n).into_response(),
        Err(r) => *r,
    }
}

/// Delivery against the Fahrplan per pool and completed unit.
#[utoipa::path(get, path = "/api/v1/book/day-ahead/delivery", tag = "book", params(DayParams),
    responses((status = 200, description = "Delivery so far", body = DeliveryView),
              (status = 404, description = "Nothing traded", body = crate::ProblemSchema),
              (status = 425, description = "Prices not published yet", body = crate::ProblemSchema)),
    extensions(("x-mcp" = json!({"tool": "get_delivery", "level": "read"}))))]
async fn delivery(State(b): State<Arc<Book>>, Query(q): Query<DayParams>) -> Response {
    b.ready().await;
    let q = PlanParams {
        day: q.day,
        model: None,
        risk: None,
    };
    let day = match crate::plan::parse(b.plans.forecasts(), &q) {
        Ok((day, _, _)) => day,
        Err(e) => return e.into_response(),
    };
    let b2 = Arc::clone(&b);
    match tokio::task::spawn_blocking(move || b2.delivery(day)).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(r)) => *r,
        Err(_) => ClientError::new(ErrorCode::Internal, "the delivery view failed").into_response(),
    }
}

/// The settings a decision record names.
#[derive(Debug, Serialize, ToSchema)]
pub struct RecordedSettingsView {
    /// Round-trip efficiency, percent.
    pub round_trip_percent: u8,
    /// Cycle cost, €/MWh.
    pub cycle_cost: u16,
    /// Largest order, MW (0: rated power).
    pub max_order_mw: u32,
}

/// A replayed decision record.
#[derive(Debug, Serialize, ToSchema)]
pub struct ReplayView {
    /// The record's sequence number in the journal.
    pub seq: u64,
    /// Recorded at (RFC 3339).
    pub at: String,
    /// Released by.
    pub by: String,
    /// Delivery day.
    pub day: String,
    /// Forecast model.
    pub model: String,
    /// Risk setting.
    pub risk: String,
    /// The forecast's issue time the decision used.
    pub issued_at: String,
    /// The settings in force then.
    pub settings: RecordedSettingsView,
    /// The rule pack's fingerprint then.
    pub rules_recorded: String,
    /// The rule pack's fingerprint now.
    pub rules_now: String,
    /// The order set's fingerprint then.
    pub digest_recorded: String,
    /// Recomputed from the record's inputs, if they still can be.
    pub digest_recomputed: Option<String>,
    /// The orders are the same.
    pub identical: bool,
    /// The routes' fingerprint recorded at release (none in a record from before 0.7).
    pub routes_recorded: Option<String>,
    /// The fingerprint of the portfolio's routes now, for the same pools.
    pub routes_current: Option<String>,
    /// Whether the portfolio still names the released routes. A difference is no failed replay:
    /// the release stays nominated as released, a change applies from the next one.
    pub routes_current_match: bool,
    /// The controls' fingerprint recorded at release (none in a record from before 0.7).
    pub controls_recorded: Option<String>,
    /// The controls' fingerprint now.
    pub controls_current: String,
    /// Whether the controls in force now are the recorded ones. A difference is no failed
    /// replay: it says the documentation of that day differs from today's (029-trading-controls/SR-003).
    pub controls_current_match: bool,
    /// The IDA1 release correcting this day-ahead release, recomputed (030-intraday-auction/SR-003).
    pub ida1: Option<IdaReplayView>,
    /// What differs: `rules`, `forecast` (with the reason) or `orders`.
    pub differences: Vec<String>,
}

/// Which record to replay.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ReplayParams {
    /// Delivery day `YYYY-MM-DD` (default: the replayed day).
    pub day: Option<String>,
    /// A record's sequence number (default: the day's latest release).
    pub seq: Option<u64>,
}

/// Recomputes a release from its journal record alone and compares the orders.
#[utoipa::path(get, path = "/api/v1/book/day-ahead/replay", tag = "book", params(ReplayParams),
    responses((status = 200, description = "The verdict with both fingerprints", body = ReplayView),
              (status = 404, description = "No release for the day", body = crate::ProblemSchema)))]
async fn replay(State(b): State<Arc<Book>>, Query(q): Query<ReplayParams>) -> Response {
    let pq = PlanParams {
        day: q.day,
        model: None,
        risk: None,
    };
    let day = match crate::plan::parse(b.plans.forecasts(), &pq) {
        Ok((day, _, _)) => day,
        Err(e) => return e.into_response(),
    };
    let wanted = format!("day={day}");
    let record = b.alarms.records_of(Kind::Released).into_iter().rfind(|r| {
        q.seq.is_none_or(|s| r.seq == s)
            && r.body
                .text
                .as_deref()
                .is_some_and(|t| t.split_whitespace().any(|f| f == wanted))
    });
    let Some(record) = record else {
        return ClientError::new(
            ErrorCode::NotFound,
            format!("no release for {day} in the journal"),
        )
        .into_response();
    };
    let text = record.body.text.clone().unwrap_or_default();
    let f = fields(&text);
    let get = |k: &str| f.get(k).copied().unwrap_or_default();
    let model = get("model").to_owned();
    let risk = flexpool_plan::Risk::parse(get("risk"));
    let issued = OffsetDateTime::parse(get("issued"), &Rfc3339).ok();
    let settings = crate::plan::Settings {
        round_trip_percent: get("round_trip").parse().unwrap_or(0),
        cycle_cost: get("cycle_cost").parse().unwrap_or(0),
        max_order_mw: get("max_order_mw").parse().unwrap_or(0),
        // Not an input of the orders: a release check only.
        max_day_buy_eur: 0,
        // Not an input of the day-ahead orders.
        ida_min_gain_eur: 0,
    };
    let strip = |v: &str| v.trim_start_matches("sha256:").to_owned();
    let (rules_recorded, digest_recorded) = (strip(get("rules")), strip(get("digest")));
    let rules_now = rules_fingerprint().to_owned();
    let mut differences = Vec::new();
    if rules_recorded != rules_now {
        differences.push("rules: the rule pack changed since the release".to_owned());
    }
    let mut digest_recomputed = None;
    let routes_recorded = f.get("routes").map(|v| strip(v));
    let controls_recorded = f.get("controls").map(|v| (*v).to_owned());
    let controls_current = b.controls(day).fingerprint;
    let mut routes_current = None;
    let mut ida1 = None;
    match (risk, issued, settings.round_trip_percent) {
        (Some(risk), Some(at), 50..=100) => {
            // The record's inputs only — never today's settings or forecast (begruendung/SR-003).
            match b
                .plans
                .planned_at_now(day, model.clone(), risk, at, settings)
                .await
            {
                Ok(planned) => {
                    let current: Vec<(&str, Option<RouteView>)> = planned
                        .pools
                        .iter()
                        .map(|p| (p.id.as_str(), b.plans.route(&p.id).map(RouteView::from)))
                        .collect();
                    routes_current = Some(routes_fingerprint(
                        current.iter().map(|(id, r)| (*id, r.as_ref())),
                    ));
                    let d = digest(&planned.pools);
                    if d != digest_recorded {
                        differences.push("orders: the recomputed orders differ".to_owned());
                    }
                    ida1 = b.replay_ida(day, &planned, &digest_recorded).await;
                    digest_recomputed = Some(d);
                }
                Err(Problem::NotFound(e)) => differences.push(format!("forecast: {e}")),
                Err(Problem::Plan(e)) => differences.push(format!("forecast: {e}")),
            }
        }
        _ => differences.push("orders: the record does not name every input".to_owned()),
    }
    Json(ReplayView {
        seq: record.seq,
        at: unix(record.body.at),
        by: record.body.who.clone().unwrap_or_default(),
        day: day.to_string(),
        model,
        risk: get("risk").to_owned(),
        issued_at: get("issued").to_owned(),
        settings: RecordedSettingsView {
            round_trip_percent: settings.round_trip_percent,
            cycle_cost: settings.cycle_cost,
            max_order_mw: settings.max_order_mw,
        },
        rules_recorded,
        rules_now,
        identical: differences.is_empty()
            && digest_recomputed.as_deref() == Some(digest_recorded.as_str()),
        digest_recorded,
        digest_recomputed,
        differences,
        routes_current_match: routes_recorded.is_some() && routes_recorded == routes_current,
        routes_recorded,
        routes_current,
        controls_current_match: controls_recorded.as_deref() == Some(controls_current.as_str()),
        controls_recorded,
        controls_current,
        ida1,
    })
    .into_response()
}

/// Every control between the plan and the market, gaps first, with the tests that prove them and
/// their fingerprint (029, REMIT Art. 5a). Read only: no operation changes a control.
#[utoipa::path(get, path = "/api/v1/book/controls", tag = "book", params(DayParams),
    responses((status = 200, description = "The controls", body = crate::controls::ControlsView),
              (status = 400, description = "Bad day", body = crate::ProblemSchema)),
    extensions(("x-mcp" = json!({"tool": "get_trading_controls", "level": "read"}))))]
async fn get_controls(State(b): State<Arc<Book>>, Query(q): Query<DayParams>) -> Response {
    let q = PlanParams {
        day: q.day,
        model: None,
        risk: None,
    };
    match crate::plan::parse(b.plans.forecasts(), &q) {
        Ok((day, _, _)) => Json(b.controls(day)).into_response(),
        Err(e) => e.into_response(),
    }
}

/// The routes.
pub fn routes(book: Arc<Book>) -> Router {
    Router::new()
        .route("/api/v1/book/day-ahead", get(get_book))
        .route("/api/v1/book/day-ahead/release", post(release))
        .route(
            "/api/v1/book/intraday/release",
            post(intraday::release_ida1),
        )
        .route("/api/v1/book/day-ahead/schedule.csv", get(schedule))
        .route("/api/v1/book/day-ahead/nomination", get(nomination))
        .route("/api/v1/book/day-ahead/delivery", get(delivery))
        .route("/api/v1/book/day-ahead/replay", get(replay))
        .route("/api/v1/book/controls", get(get_controls))
        .route("/api/v1/book/halt", get(get_halt).post(halt))
        .route("/api/v1/book/resume", post(resume))
        .with_state(book)
}

#[derive(utoipa::OpenApi)]
#[openapi(paths(get_book, release, intraday::release_ida1, get_halt, halt, resume, schedule, nomination, delivery, replay, get_controls),
    components(schemas(OutlookView, OutlookUnitView, ProposalView, ImpairedView, ReplayView, RecordedSettingsView, DeliveryView, PoolDeliveryView, DeliveryUnitView, BookView, HaltView, CheckView, PlanSummaryView, ReleaseView, PositionView, RouteView, NominationView, NominationRelease, PoolNominationView, LimitsView, ReleaseRequest, ReasonRequest, IdaView, IdaState, IdaPoolView, GainView, IdaReleaseView, AuctionView, IdaReplayView, IdaReleaseRequest, crate::controls::ControlsView, crate::controls::ControlView, crate::controls::AlgorithmView, crate::controls::SettingView, crate::controls::ControlGroup, crate::controls::ControlStatus)),
    tags((name = "book", description = "Release of the day-ahead orders after pre-trade checks, the kill switch, positions and the Fahrplan. Paper only.")))]
pub(crate) struct BookDoc;

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests fail loudly")]
mod tests {
    use time::macros::date;

    /// fahrplan/SR-002: a nomination has one value per Berlin quarter, also on clock-change days.
    #[test]
    fn the_nomination_follows_the_berlin_day() {
        let len = |d| super::business_day(d).map(|b| b.len()).unwrap_or_default();
        assert_eq!(
            (
                len(date!(2025 - 03 - 30)),
                len(date!(2025 - 10 - 02)),
                len(date!(2025 - 10 - 26))
            ),
            (92, 96, 100)
        );
    }

    /// fahrplan/SR-002: an hourly product fills its four quarters; an uncovered quarter is 0.
    #[test]
    fn an_hourly_product_fills_four_quarters() {
        let day = super::business_day(date!(2025 - 10 - 02)).unwrap();
        let starts = [day.start(), day.start() + time::Duration::HOUR];
        let kw = super::per_quarter(&starts, time::Duration::HOUR, &[1234.56, -400.0], &day);
        assert_eq!(kw.len(), 96);
        assert_eq!(
            &kw[..9],
            &[
                1234.56, 1234.56, 1234.56, 1234.56, -400.0, -400.0, -400.0, -400.0, 0.0
            ]
        );
    }

    /// fahrplan/US1 scenario 2: 1.23456 MW is 1235 kW; ties go to even.
    #[test]
    fn whole_kw_rounds_to_nearest_even() {
        let w = |kw| super::whole_kw(kw).unwrap();
        assert_eq!(
            (w(1234.56), w(1234.5), w(1235.5), w(-400.4)),
            (1235, 1234, 1236, -400)
        );
    }
}
