//! The day-ahead plan: per battery pool a schedule, water values and protective limit
//! orders from the forecast, committed at the gate, judged on paper once prices are published.
//!
//! Paper only — no order leaves flexpool. Work is bounded (plan/SR-002): three risk settings, a
//! cache keyed by day, model, risk and the forecast's issue time, one solve at a time. From the gate
//! on, the plan is the gate's (plan/SR-003); every plan is checked against its limits (plan/SR-004).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use flexpool_core::BusinessDay;
use flexpool_plan::{Market, PlanError, PoolPlan, Risk, Side, Storage, draw, evaluate, plan};
use flexpool_portfolio::{AssetKind, Portfolio};
use flexpool_rules::Ida;
use flexpool_service::problem::{ClientError, ErrorCode};
use serde::{Deserialize, Serialize};
use time::format_description::well_known::Rfc3339;
use time::{Date, OffsetDateTime};
use tokio::sync::Semaphore;
use utoipa::{IntoParams, ToSchema};

use crate::forecast::Forecasts;

mod heat;
mod reserve;

pub use heat::HeatFiles;

pub(crate) use reserve::{BalancingPlanned, BalancingPool, Held, held_line, parse_held};

/// Plans kept in the cache (plan/SR-002).
pub const CACHE: usize = 64;
/// One model's backtest so far: per pool (paper, perfect), and the days covered.
type Totals = (Vec<(f64, f64)>, Vec<String>);

/// Days the backtest looks back.
pub const BACKTEST_DAYS: i64 = 14;

/// Storage settings from the configuration (FR-009).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// Round-trip efficiency, percent (50–100).
    pub round_trip_percent: u8,
    /// Cost per MWh discharged, €/MWh (0–1000).
    pub cycle_cost: u16,
    /// The largest order, MW — a hard power limit for the plan (book/SR-004); 0: none.
    pub max_order_mw: u32,
    /// The largest worst-case purchase per day, € — checked at release; 0: none.
    pub max_day_buy_eur: u64,
    /// The least expected gain per pool for an intraday re-plan to trade, € (030).
    pub ida_min_gain_eur: u32,
    /// Reserve per direction at most the reserve group's power without its largest battery (031).
    pub reserve_n_minus_1: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            round_trip_percent: 88,
            cycle_cost: 0,
            max_order_mw: 0,
            max_day_buy_eur: 0,
            ida_min_gain_eur: 50,
            reserve_n_minus_1: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Key {
    Plan(Date, String, Risk, i64, bool, String),
    /// Model-independent: the chosen model is marked on the cached answer.
    Backtest(Date, Risk, i64),
    /// The days it covers never change: kept until another day is complete (045 SR-008).
    Intraday(Vec<Date>, String, Risk),
    /// The heat site's day: model and the forecast's issue time (0 once prices are published, 047).
    Heat(Date, String, i64),
}

/// The plan service.
#[derive(Debug)]
pub struct Plans {
    forecasts: Arc<Forecasts>,
    portfolio: Arc<Portfolio>,
    settings: Settings,
    cache: Mutex<VecDeque<(Key, Arc<serde_json::Value>)>>,
    /// Members checks by pool, round trip and schedule: a replay re-checks the plan it replays (048).
    followed: Mutex<VecDeque<(FollowKey, MembersView)>>,
    solving: Semaphore,
    /// The reserve each day's plans hold — set by the book, which knows the balancing awards (031).
    holding: reserve::Holding,
    /// The heat site, if one is configured (047).
    heat: Option<Arc<HeatFiles>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn rfc3339(t: OffsetDateTime) -> String {
    t.format(&Rfc3339).unwrap_or_default()
}

/// A members check's inputs besides the portfolio, which a `Plans` never changes.
#[derive(Debug, PartialEq, Eq)]
struct FollowKey {
    pool: String,
    round_trip: u8,
    hours: u64,
    net: Vec<u64>,
}

/// The market's volume step, MW: the batteries follow a plan they miss by less (no order can
/// express it; delivery absorbs it).
const MEMBER_STEP_MW: f64 = 0.1;

/// Rounded to cents (or hundredths), never `-0.0`.
fn r2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0 + 0.0
}

/// A share, rounded to hundredths of a percent.
fn r4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0 + 0.0
}

/// A pool's batteries as one storage.
struct PoolStorage {
    id: String,
    name: String,
    rated_mw: f64,
    storage: Option<Storage>,
}

/// One pool's plan, typed.
#[derive(Debug, Clone)]
pub(crate) struct PlannedPool {
    pub id: String,
    pub name: String,
    /// The batteries' rated power, before any order-size limit.
    pub rated_mw: f64,
    pub storage: Storage,
    pub plan: PoolPlan,
    /// The balancing reserve the plan holds (031).
    pub reserve: Option<flexpool_plan::Reserve>,
    /// Whether the pool's batteries can follow the schedule together (048).
    pub members: MembersView,
}

/// The plan of a day, typed.
#[derive(Debug, Clone)]
pub(crate) struct Planned {
    pub day: Date,
    pub model: String,
    pub risk: Risk,
    pub issued_at: OffsetDateTime,
    pub gate: OffsetDateTime,
    pub minutes: u16,
    pub scenarios: usize,
    pub rho: f64,
    pub starts: Vec<OffsetDateTime>,
    pub hours: f64,
    /// The scenario draws the plan was solved on, shared: a what-if solves on the same (036).
    pub draws: Arc<Vec<Vec<f64>>>,
    /// The forecast's quantiles per unit (011: why).
    pub quantiles: Vec<[f64; 9]>,
    /// The settings the plan was made with (011: the decision record).
    pub settings: Settings,
    pub market: Market,
    pub pools: Vec<PlannedPool>,
    pub skipped: Vec<SkippedView>,
    /// The balancing reserve held per pool (031).
    pub held: Held,
}

/// One pool's re-plan in an intraday auction, typed (030, 045).
#[derive(Debug, Clone)]
pub(crate) struct IdaPool {
    pub id: String,
    pub name: String,
    /// The whole day's position it starts from, net MW per unit, sell positive.
    pub position: Vec<f64>,
    pub change: flexpool_plan::Change,
}

/// The re-plan of a day in one intraday auction, typed: decided as of the results of the auction
/// before it, when every input is known and nothing new arrives before its gate.
#[derive(Debug, Clone)]
pub(crate) struct IdaPlanned {
    pub day: Date,
    pub auction: flexpool_plan::Auction,
    pub min_gain: u32,
    pub pools: Vec<IdaPool>,
}

/// A pool's position an intraday re-plan starts from: id, name, storage, net MW per unit and the
/// balancing reserve it holds.
pub(crate) type Position = (
    String,
    String,
    Storage,
    Vec<f64>,
    Option<flexpool_plan::Reserve>,
);

impl Plans {
    /// The re-plan of `day` in `auction` from `positions`, with `risk` and `min_gain` €.
    fn intraday(
        &self,
        day: Date,
        auction: Ida,
        risk: Risk,
        positions: Vec<Position>,
        min_gain: u32,
    ) -> Result<IdaPlanned, Problem> {
        let mut auction = self
            .forecasts
            .auction(day, auction)
            .map_err(Problem::NotFound)?;
        let pools = positions
            .into_iter()
            .map(|(id, name, storage, position, reserve)| {
                let change = auction
                    .rebalance(
                        &storage,
                        &position,
                        risk,
                        f64::from(min_gain),
                        reserve.as_ref(),
                    )
                    .map_err(|e| match e {
                        PlanError::Limits(why) => {
                            Problem::Plan(PlanError::Limits(format!("{name}: {why}")))
                        }
                        e => Problem::Plan(e),
                    })?;
                Ok(IdaPool {
                    id,
                    name,
                    position,
                    change,
                })
            })
            .collect::<Result<Vec<_>, Problem>>()?;
        // Solved on and done with: the plan is kept for the day, its draws are not.
        auction.scenarios = Vec::new();
        Ok(IdaPlanned {
            day,
            auction,
            min_gain,
            pools,
        })
    }

    /// [`Plans::intraday`] off the async runtime, one solve at a time (plan/SR-002).
    pub(crate) async fn intraday_now(
        self: &Arc<Self>,
        day: Date,
        auction: Ida,
        risk: Risk,
        positions: Vec<Position>,
        min_gain: u32,
    ) -> Result<IdaPlanned, Problem> {
        let Ok(_permit) = self.solving.acquire().await else {
            return Err(Problem::NotFound("the planner is shutting down".into()));
        };
        let p = Arc::clone(self);
        tokio::task::spawn_blocking(move || p.intraday(day, auction, risk, positions, min_gain))
            .await
            .unwrap_or_else(|_| {
                Err(Problem::Plan(PlanError::Solver(
                    "the planner failed".into(),
                )))
            })
    }

    /// What each intraday auction's re-plans earned on `days` (045 US3), with the installation's
    /// batteries and settings and without a balancing reserve.
    fn intraday_backtest(
        &self,
        days: &[Date],
        model: &str,
        risk: Risk,
    ) -> Result<IntradayBacktestView, Problem> {
        let storages: Vec<Storage> = self
            .pools(self.settings)
            .into_iter()
            .filter_map(|p| p.storage)
            .collect();
        let mut tracks = self
            .forecasts
            .track(
                days,
                &storages,
                model,
                risk,
                f64::from(self.settings.ida_min_gain_eur),
            )
            .map_err(Problem::Plan)?;
        tracks.sort_by_key(|t| t.day);
        let auctions = Ida::ALL
            .into_iter()
            .filter(|a| self.forecasts.offers(*a))
            .map(|a| {
                let mut v = AuctionBacktestView {
                    auction: a.name(),
                    held: 0,
                    cancelled: 0,
                    traded: 0,
                    expected: 0.0,
                    earned: 0.0,
                    won: 0,
                    lost: 0,
                };
                for t in &tracks {
                    let Some(t) = t.intraday[a.index()] else {
                        v.cancelled += 1;
                        continue;
                    };
                    v.held += 1;
                    v.traded += usize::from(t.orders > 0);
                    v.expected += t.expected;
                    v.earned += t.earned;
                    v.won += usize::from(t.earned > 0.0);
                    v.lost += usize::from(t.earned < 0.0);
                }
                v.expected = r2(v.expected);
                v.earned = r2(v.earned);
                v
            })
            .collect();
        Ok(IntradayBacktestView {
            model: model.to_owned(),
            risk,
            days: tracks.iter().map(|t| t.day.to_string()).collect(),
            auctions,
        })
    }
}

impl Plans {
    /// The plan service over `forecasts` and `portfolio`.
    #[must_use]
    pub fn new(
        forecasts: Arc<Forecasts>,
        portfolio: Arc<Portfolio>,
        settings: Settings,
        heat: Option<Arc<HeatFiles>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            forecasts,
            portfolio,
            settings,
            cache: Mutex::new(VecDeque::new()),
            followed: Mutex::new(VecDeque::new()),
            solving: Semaphore::new(1),
            holding: reserve::Holding::default(),
            heat,
        })
    }

    fn pools(&self, settings: Settings) -> Vec<PoolStorage> {
        let round_trip = f64::from(settings.round_trip_percent) / 100.0;
        self.portfolio
            .pools()
            .map(|pool| {
                let list = flexpool_plan::members_of(&self.portfolio, pool.id.as_str());
                let members = flexpool_plan::Members::new(&list, round_trip).ok();
                let total = members.as_ref().map(flexpool_plan::Members::total);
                // The plan plans on the battery every member can carry its share of (048).
                let shared = members.as_ref().and_then(flexpool_plan::Members::shared);
                PoolStorage {
                    id: pool.id.as_str().to_owned(),
                    name: pool.name.clone(),
                    rated_mw: total.map_or(0.0, |t| t.power_mw),
                    storage: shared.map(|b| Storage {
                        // The book's order-size limit is a hard limit of the plan.
                        power_mw: match settings.max_order_mw {
                            0 => b.power_mw,
                            cap => b.power_mw.min(f64::from(cap)),
                        },
                        energy_mwh: b.energy_mwh,
                        round_trip,
                        cycle_cost: f64::from(settings.cycle_cost),
                    }),
                }
            })
            .collect()
    }

    /// Whether `pool`'s batteries can follow `plan` together (048).
    fn members(
        &self,
        pool: &str,
        rated_mw: f64,
        settings: Settings,
        plan: &PoolPlan,
        starts: &[OffsetDateTime],
        hours: f64,
    ) -> Result<MembersView, Problem> {
        let list = flexpool_plan::members_of(&self.portfolio, pool);
        let members =
            flexpool_plan::Members::new(&list, f64::from(settings.round_trip_percent) / 100.0)
                .map_err(Problem::Plan)?;
        let net: Vec<f64> = plan
            .steps
            .iter()
            .map(|s| s.discharge_mw - s.charge_mw)
            .collect();
        let key = FollowKey {
            pool: pool.to_owned(),
            round_trip: settings.round_trip_percent,
            hours: hours.to_bits(),
            net: net.iter().map(|v| v.to_bits()).collect(),
        };
        if let Some((_, v)) = lock(&self.followed).iter().find(|(k, _)| *k == key) {
            return Ok(v.clone());
        }
        let shared = members.shared().map_or(0.0, |b| b.power_mw);
        let follow = match members.follow(&net, hours) {
            Ok(follow) => follow,
            // Unproven is not followable: the pool's plan still shows, the release is refused.
            Err(e) => {
                return Ok(MembersView {
                    held_back_mw: r2(rated_mw - shared),
                    batteries: list.len(),
                    kinds: members.kinds(),
                    follows: false,
                    short_mw: 0.0,
                    first_short: None,
                    unproven: Some(e.to_string()),
                });
            }
        };
        let follows = follow.worst_mw() < MEMBER_STEP_MW;
        let view = MembersView {
            held_back_mw: r2(rated_mw - shared),
            batteries: list.len(),
            kinds: members.kinds(),
            follows,
            short_mw: r2(follow.worst_mw()),
            first_short: (!follows)
                .then(|| follow.first_over(MEMBER_STEP_MW))
                .flatten()
                .and_then(|t| starts.get(t))
                .map(|t| rfc3339(*t)),
            unproven: None,
        };
        let mut followed = lock(&self.followed);
        if followed.len() >= CACHE {
            followed.pop_front();
        }
        followed.push_back((key, view.clone()));
        Ok(view)
    }

    fn cached(&self, key: &Key) -> Option<Arc<serde_json::Value>> {
        lock(&self.cache)
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| Arc::clone(v))
    }

    fn remember(&self, key: Key, value: Arc<serde_json::Value>) {
        let mut c = lock(&self.cache);
        if c.len() >= CACHE {
            c.pop_front();
        }
        c.push_back((key, value));
    }

    /// The plan of every battery pool for `day` as of now — before the gate from the latest
    /// forecast, from the gate on the gate's (plan/SR-003) — typed, shared by the plan view and the
    /// book.
    pub(crate) fn planned(&self, day: Date, model: &str, risk: Risk) -> Result<Planned, Problem> {
        let now = self.forecasts.now();
        let gate = self
            .forecasts
            .gate(day)
            .ok_or(Problem::NotFound(format!("no day-ahead gate for {day}")))?;
        self.planned_at(
            day,
            model,
            risk,
            now.min(gate),
            self.settings,
            &self.held(day),
        )
    }

    /// The plan as it was made at `at` with `settings`, holding `held` — the replay of a decision
    /// record.
    pub(crate) fn planned_at(
        &self,
        day: Date,
        model: &str,
        risk: Risk,
        at: OffsetDateTime,
        settings: Settings,
        held: &Held,
    ) -> Result<Planned, Problem> {
        let gate = self
            .forecasts
            .gate(day)
            .ok_or(Problem::NotFound(format!("no day-ahead gate for {day}")))?;
        let rules = self.forecasts.rules();
        let (forecast, rho) = self
            .forecasts
            .as_of(day, model, at)
            .map_err(Problem::NotFound)?;
        let market =
            Market::from_rules(rules, day).map_err(|e| Problem::NotFound(e.to_string()))?;
        let seed = u64::try_from(day.to_julian_day()).unwrap_or(0);
        let scenarios = draw(&forecast, rho, seed, market.lo, market.hi).map_err(Problem::Plan)?;
        let starts: Vec<OffsetDateTime> = forecast.intervals.iter().map(|i| i.start).collect();
        let hours = f64::from(forecast.minutes) / 60.0;
        let mut pools = Vec::new();
        let mut skipped = Vec::new();
        for p in self.pools(settings) {
            let Some(storage) = p.storage else {
                skipped.push(SkippedView {
                    pool: p.id,
                    name: p.name,
                    reason: "no-batteries".into(),
                });
                continue;
            };
            let reserve = self.reserve(day, &starts, held.get(&p.id))?;
            let plan = plan(
                &storage,
                &scenarios,
                &starts,
                hours,
                risk,
                &market,
                reserve.as_ref(),
            )
            .map_err(Problem::Plan)?;
            let members = self.members(&p.id, p.rated_mw, settings, &plan, &starts, hours)?;
            pools.push(PlannedPool {
                id: p.id,
                name: p.name,
                rated_mw: p.rated_mw,
                storage,
                plan,
                reserve,
                members,
            });
        }
        Ok(Planned {
            day,
            model: forecast.model.clone(),
            risk,
            issued_at: forecast.issued_at,
            gate,
            minutes: forecast.minutes,
            scenarios: scenarios.len(),
            rho,
            quantiles: forecast.intervals.iter().map(|i| i.q).collect(),
            settings,
            starts,
            hours,
            draws: Arc::new(scenarios),
            market,
            pools,
            skipped,
            held: held.clone(),
        })
    }

    /// [`Plans::planned`] off the async runtime, one solve at a time (plan/SR-002).
    pub(crate) async fn planned_now(
        self: &Arc<Self>,
        day: Date,
        model: String,
        risk: Risk,
    ) -> Result<Planned, Problem> {
        let Ok(_permit) = self.solving.acquire().await else {
            return Err(Problem::NotFound("the planner is shutting down".into()));
        };
        let p = Arc::clone(self);
        tokio::task::spawn_blocking(move || p.planned(day, &model, risk))
            .await
            .unwrap_or_else(|_| {
                Err(Problem::Plan(PlanError::Solver(
                    "the planner failed".into(),
                )))
            })
    }

    /// The Fahrplan route of `pool`, if the portfolio names one (014).
    pub(crate) fn route(&self, pool: &str) -> Option<flexpool_portfolio::FahrplanRoute> {
        self.portfolio
            .pools()
            .find(|p| p.id.as_str() == pool)
            .and_then(|p| p.fahrplan.clone())
    }

    /// The battery assets of `pool`; [`Plans::shares`] gives each one's part of the schedule.
    pub(crate) fn batteries(&self, pool: &str) -> Vec<flexpool_portfolio::Asset> {
        self.portfolio
            .assets()
            .filter(|a| {
                a.kind == AssetKind::Battery
                    && self
                        .portfolio
                        .pool_of(a)
                        .is_some_and(|p| p.as_str() == pool)
            })
            .cloned()
            .collect()
    }

    /// The pool's batteries, each with its share of the shared battery the plan is made on (048):
    /// a schedule split by these shares asks no battery for more than its power or energy.
    pub(crate) fn shares(&self, pool: &str) -> Vec<(flexpool_portfolio::Asset, f64)> {
        let batteries = self.batteries(pool);
        let members: Vec<flexpool_plan::Member> = batteries
            .iter()
            .map(|a| flexpool_plan::Member {
                power_mw: flexpool_telemetry::rated_kw(a) / 1000.0,
                energy_mwh: flexpool_telemetry::energy_kwh(a).unwrap_or(0.0) / 1000.0,
            })
            .collect();
        batteries
            .into_iter()
            .zip(flexpool_plan::shares(&members))
            .collect()
    }

    /// [`Plans::planned_at`] off the async runtime, through the same one-at-a-time bound
    /// (begruendung/SR-002).
    pub(crate) async fn planned_at_now(
        self: &Arc<Self>,
        day: Date,
        model: String,
        risk: Risk,
        at: OffsetDateTime,
        settings: Settings,
        held: Held,
    ) -> Result<Planned, Problem> {
        let Ok(_permit) = self.solving.acquire().await else {
            return Err(Problem::NotFound("the planner is shutting down".into()));
        };
        let p = Arc::clone(self);
        tokio::task::spawn_blocking(move || p.planned_at(day, &model, risk, at, settings, &held))
            .await
            .unwrap_or_else(|_| {
                Err(Problem::Plan(PlanError::Solver(
                    "the planner failed".into(),
                )))
            })
    }

    pub(crate) fn settings(&self) -> Settings {
        self.settings
    }

    pub(crate) fn forecasts(&self) -> &Forecasts {
        &self.forecasts
    }

    fn compute(&self, day: Date, model: &str, risk: Risk) -> Result<PlanView, Problem> {
        let planned = self.planned(day, model, risk)?;
        let now = self.forecasts.now();
        let published = self.forecasts.published(day, now);
        let mut pools = Vec::new();
        for p in &planned.pools {
            let outcome = published
                .as_ref()
                .map(|prices| {
                    evaluate(
                        &p.plan,
                        &p.storage,
                        &planned.starts,
                        prices,
                        planned.hours,
                        p.reserve.as_ref(),
                    )
                })
                .transpose()
                .map_err(Problem::Plan)?;
            let mut view = pool_view(
                p.id.clone(),
                p.name.clone(),
                &p.storage,
                &p.plan,
                outcome.as_ref(),
                published.as_deref(),
            );
            view.reserve = reserve::views(day, planned.held.get(&p.id));
            view.members = Some(p.members.clone());
            view.what_ifs = offered(&planned, p).into_iter().map(Change::name).collect();
            pools.push(view);
        }
        let (forecast_model, issued, gate, minutes, n, rho, skipped) = (
            planned.model,
            planned.issued_at,
            planned.gate,
            planned.minutes,
            planned.scenarios,
            planned.rho,
            planned.skipped,
        );
        Ok(PlanView {
            day: day.to_string(),
            model: forecast_model,
            risk,
            beta: risk.beta(),
            issued_at: rfc3339(issued),
            gate: rfc3339(gate),
            committed: now >= gate,
            published: published.is_some(),
            minutes,
            scenarios: n,
            correlation: r2(rho),
            settings: SettingsView {
                round_trip_percent: self.settings.round_trip_percent,
                cycle_cost: self.settings.cycle_cost,
            },
            pools,
            skipped,
            models: self.forecasts.model_names(),
        })
    }

    /// The forecast's effect on the bid (040): for every model, the last 14 days with published
    /// prices before `day`, each planned at its own gate on that model's forecast, its orders
    /// executed on paper and compared with perfect foresight. A model without a forecast on a day
    /// is left out of that day; its row names the days it covers. Best capture first.
    fn backtest(&self, day: Date, risk: Risk) -> Result<BacktestView, Problem> {
        let now = self.forecasts.now();
        let rules = self.forecasts.rules();
        let pools: Vec<PoolStorage> = self
            .pools(self.settings)
            .into_iter()
            .filter(|p| p.storage.is_some())
            .collect();
        let names = self.forecasts.model_names();
        // Per model: per pool (paper, perfect), and the days covered.
        let mut totals: Vec<Totals> =
            vec![(vec![(0.0, 0.0); pools.len()], Vec::new()); names.len()];
        let mut days = Vec::new();
        for back in 1..=BACKTEST_DAYS {
            let Some(d) = day.checked_sub(time::Duration::days(back)) else {
                break;
            };
            let (Some(gate), Some(prices)) =
                (self.forecasts.gate(d), self.forecasts.published(d, now))
            else {
                continue;
            };
            let market =
                Market::from_rules(rules, d).map_err(|e| Problem::NotFound(e.to_string()))?;
            let seed = u64::try_from(d.to_julian_day()).unwrap_or(0);
            let mut any = false;
            for (m, name) in names.iter().enumerate() {
                let Ok((forecast, rho)) = self.forecasts.as_of(d, name, gate) else {
                    continue;
                };
                let scenarios =
                    draw(&forecast, rho, seed, market.lo, market.hi).map_err(Problem::Plan)?;
                let starts: Vec<OffsetDateTime> =
                    forecast.intervals.iter().map(|i| i.start).collect();
                let hours = f64::from(forecast.minutes) / 60.0;
                for (k, p) in pools.iter().enumerate() {
                    let Some(storage) = p.storage else { continue };
                    let planned = plan(&storage, &scenarios, &starts, hours, risk, &market, None)
                        .map_err(Problem::Plan)?;
                    let o = evaluate(&planned, &storage, &starts, &prices, hours, None)
                        .map_err(Problem::Plan)?;
                    totals[m].0[k].0 += o.paper;
                    totals[m].0[k].1 += o.perfect;
                }
                totals[m].1.push(d.to_string());
                any = true;
            }
            if any {
                days.push(d.to_string());
            }
        }
        days.reverse();
        let capture = |paper: f64, perfect: f64| (perfect > 1e-6).then(|| r4(paper / perfect));
        let mut models: Vec<BacktestModelView> = names
            .into_iter()
            .zip(totals)
            .filter(|(_, (_, covered))| !covered.is_empty())
            .map(|(name, (per_pool, mut covered))| {
                covered.reverse();
                let paper: f64 = per_pool.iter().map(|x| x.0).sum();
                let perfect: f64 = per_pool.iter().map(|x| x.1).sum();
                BacktestModelView {
                    builtin: Forecasts::is_builtin(&name),
                    current: false, // marked per request (get_backtest)
                    model: name,
                    days: covered,
                    paper: r2(paper),
                    perfect: r2(perfect),
                    capture: capture(paper, perfect),
                    pools: pools
                        .iter()
                        .zip(per_pool)
                        .map(|(p, (paper, perfect))| BacktestPoolView {
                            pool: p.id.clone(),
                            name: p.name.clone(),
                            paper: r2(paper),
                            perfect: r2(perfect),
                            capture: capture(paper, perfect),
                        })
                        .collect(),
                }
            })
            .collect();
        models.sort_by(|a, b| {
            b.capture
                .unwrap_or(f64::NEG_INFINITY)
                .total_cmp(&a.capture.unwrap_or(f64::NEG_INFINITY))
                .then(a.model.cmp(&b.model))
        });
        Ok(BacktestView {
            model: String::new(), // set per request (get_backtest)
            risk,
            days,
            models,
        })
    }
}

pub(crate) enum Problem {
    NotFound(String),
    Plan(PlanError),
}

impl From<Problem> for ClientError {
    fn from(p: Problem) -> Self {
        match p {
            Problem::NotFound(d) => ClientError::new(ErrorCode::NotFound, d),
            // A failed or out-of-limits solution is never shown (plan/SR-004).
            Problem::Plan(e) => ClientError::new(heat::code(&e), e.to_string()),
        }
    }
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        ClientError::from(self).into_response()
    }
}

fn pool_view(
    id: String,
    name: String,
    storage: &Storage,
    p: &PoolPlan,
    outcome: Option<&flexpool_plan::Outcome>,
    prices: Option<&[f64]>,
) -> PoolPlanView {
    PoolPlanView {
        pool: id,
        name,
        power_mw: r2(storage.power_mw),
        energy_mwh: r2(storage.energy_mwh),
        idle: p.idle,
        revenue: RevenueView {
            expected: r2(p.revenue.expected),
            p10: r2(p.revenue.p10),
            p90: r2(p.revenue.p90),
            cvar10: r2(p.revenue.cvar10),
        },
        steps: p
            .steps
            .iter()
            .enumerate()
            .map(|(t, s)| StepView {
                start: rfc3339(s.start),
                charge_mw: r2(s.charge_mw),
                discharge_mw: r2(s.discharge_mw),
                soc_percent: r2(s.soc_mwh / storage.energy_mwh * 100.0),
                water_value: r2(s.water_value),
                expected_price: r2(s.expected_price),
                price: prices.and_then(|ps| ps.get(t)).copied(),
            })
            .collect(),
        orders: p
            .orders
            .iter()
            .map(|o| {
                let fill = outcome.and_then(|r| r.fills.iter().find(|f| f.start == o.start));
                OrderView {
                    start: rfc3339(o.start),
                    side: match o.side {
                        Side::Buy => "buy",
                        Side::Sell => "sell",
                    },
                    mw: o.mw.to_string(),
                    limit: o.limit.to_string(),
                    expected_price: r2(o.expected_price),
                    water_value: r2(o.water_value),
                    filled: fill.map(|f| f.filled),
                    filled_mw: fill.map(|f| r2(f.mw)),
                    price: fill.map(|f| f.price),
                }
            })
            .collect(),
        result: outcome.map(|o| ResultView {
            paper: r2(o.paper),
            perfect: r2(o.perfect),
            capture: o.capture.map(r4),
        }),
        reserve: Vec::new(),
        members: None,
        what_ifs: Vec::new(),
    }
}

// ── views ──────────────────────────────────────────────────────────────────────────────────────

/// The settings a plan was made with.
#[derive(Debug, Serialize, ToSchema)]
pub struct SettingsView {
    /// Round-trip efficiency, percent.
    pub round_trip_percent: u8,
    /// Cost per MWh discharged, €/MWh.
    pub cycle_cost: u16,
}

/// One market time unit.
#[derive(Debug, Serialize, ToSchema)]
pub struct StepView {
    /// Start (RFC 3339).
    pub start: String,
    /// Charge, MW.
    pub charge_mw: f64,
    /// Discharge, MW.
    pub discharge_mw: f64,
    /// State of charge at the end, percent of usable energy.
    pub soc_percent: f64,
    /// Value of one more MWh stored, €/MWh.
    pub water_value: f64,
    /// Mean scenario price, €/MWh.
    pub expected_price: f64,
    /// The published price, once known.
    pub price: Option<f64>,
}

/// A protective limit order.
#[derive(Debug, Serialize, ToSchema)]
pub struct OrderView {
    /// Market time unit start.
    pub start: String,
    /// `buy` (charge) or `sell` (discharge).
    pub side: &'static str,
    /// MW, on the volume granularity.
    pub mw: String,
    /// Limit price, €/MWh: a sell at or above, a buy at or below.
    pub limit: String,
    /// Expected price, €/MWh.
    pub expected_price: f64,
    /// Water value, €/MWh.
    pub water_value: f64,
    /// After publication: whether the price met the limit.
    pub filled: Option<bool>,
    /// After publication: MW delivered.
    pub filled_mw: Option<f64>,
    /// After publication: the price.
    pub price: Option<f64>,
}

/// Revenue across scenarios, €.
#[derive(Debug, Serialize, ToSchema)]
pub struct RevenueView {
    /// Mean.
    pub expected: f64,
    /// 10 % quantile.
    pub p10: f64,
    /// 90 % quantile.
    pub p90: f64,
    /// Mean of the worst 10 %.
    pub cvar10: f64,
}

/// The paper result after publication, €.
#[derive(Debug, Serialize, ToSchema)]
pub struct ResultView {
    /// The orders executed on paper.
    pub paper: f64,
    /// The best schedule had the prices been known.
    pub perfect: f64,
    /// paper ÷ perfect.
    pub capture: Option<f64>,
}

/// One pool's plan.
#[derive(Debug, Serialize, ToSchema)]
pub struct PoolPlanView {
    /// Pool id.
    pub pool: String,
    /// Pool name.
    pub name: String,
    /// The power the plan plans on, MW: what every battery can carry its share of (048), at
    /// most the order-size limit.
    pub power_mw: f64,
    /// The energy the plan plans on, MWh.
    pub energy_mwh: f64,
    /// Nothing to earn after losses.
    pub idle: bool,
    /// Revenue across scenarios.
    pub revenue: RevenueView,
    /// One per market time unit.
    pub steps: Vec<StepView>,
    /// The orders.
    pub orders: Vec<OrderView>,
    /// After publication.
    pub result: Option<ResultView>,
    /// The balancing reserve the schedule keeps, per block with any (031).
    pub reserve: Vec<reserve::ReserveView>,
    /// The what-ifs offered for this pool (036's template), for `/api/v1/plan/day-ahead/what-if`.
    pub what_ifs: Vec<String>,
    /// Whether the pool's batteries can follow the schedule together (048); absent on a what-if.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub members: Option<MembersView>,
}

/// Whether a pool's batteries, each within its own power and energy, can follow the pool's
/// schedule (048). Their sum would promise more than they deliver; the plan plans on the battery
/// each can carry its share of, and this proves the split.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct MembersView {
    /// Batteries in the pool.
    pub batteries: usize,
    /// Kinds of battery (equal power and energy).
    pub kinds: usize,
    /// Every interval can be split among them, short by less than the market's volume step
    /// (0.1 MW).
    pub follows: bool,
    /// The largest shortfall the best split leaves, MW.
    pub short_mw: f64,
    /// Power the plan leaves out so every battery can carry its share, MW: the rated power less
    /// the shared battery's.
    pub held_back_mw: f64,
    /// The first interval no split can follow, RFC 3339.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_short: Option<String>,
    /// Why the check could not be decided (the optimiser stopped): the pool counts as not
    /// following.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unproven: Option<String>,
}

/// A pool that is not planned.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SkippedView {
    /// Pool id.
    pub pool: String,
    /// Pool name.
    pub name: String,
    /// `no-batteries`.
    pub reason: String,
}

/// The day-ahead plan.
#[derive(Debug, Serialize, ToSchema)]
pub struct PlanView {
    /// Delivery day.
    pub day: String,
    /// Forecast model.
    pub model: String,
    /// Risk setting.
    #[schema(value_type = String)]
    pub risk: Risk,
    /// CVaR weight β.
    pub beta: f64,
    /// When the forecast was issued — the gate once it has passed.
    pub issued_at: String,
    /// The day-ahead gate.
    pub gate: String,
    /// The gate has passed: this is the committed plan.
    pub committed: bool,
    /// Prices are published: pools carry their result.
    pub published: bool,
    /// Market time unit, minutes.
    pub minutes: u16,
    /// Scenarios drawn.
    pub scenarios: usize,
    /// Lag-1 correlation of the forecast errors used.
    pub correlation: f64,
    /// Storage settings.
    pub settings: SettingsView,
    /// Planned pools.
    pub pools: Vec<PoolPlanView>,
    /// Pools not planned.
    pub skipped: Vec<SkippedView>,
    /// Forecast models to choose from.
    pub models: Vec<String>,
}

/// One pool's backtest.
#[derive(Debug, Serialize, ToSchema)]
pub struct BacktestPoolView {
    /// Pool id.
    pub pool: String,
    /// Pool name.
    pub name: String,
    /// Paper revenue over the days, €.
    pub paper: f64,
    /// Perfect-foresight revenue over the days, €.
    pub perfect: f64,
    /// paper ÷ perfect.
    pub capture: Option<f64>,
}

/// One forecast model's bids over the backtest.
#[derive(Debug, Serialize, ToSchema)]
pub struct BacktestModelView {
    /// Forecast model.
    pub model: String,
    /// A baseline or the ensemble.
    pub builtin: bool,
    /// The model the request named (the plan's).
    pub current: bool,
    /// Days this model had a forecast for, oldest first.
    pub days: Vec<String>,
    /// Paper revenue of its bids over those days, all pools, €.
    pub paper: f64,
    /// Perfect-foresight revenue over the same days, €.
    pub perfect: f64,
    /// paper ÷ perfect: the forecast's effect on the bid.
    pub capture: Option<f64>,
    /// Per pool.
    pub pools: Vec<BacktestPoolView>,
}

/// Every forecast model's bids over the last 14 days with published prices, best capture first.
#[derive(Debug, Serialize, ToSchema)]
pub struct BacktestView {
    /// The model the request named (the plan's).
    pub model: String,
    /// Risk setting.
    #[schema(value_type = String)]
    pub risk: Risk,
    /// Days planned for at least one model, oldest first.
    pub days: Vec<String>,
    /// One row per model with a forecast on at least one day, best capture first.
    pub models: Vec<BacktestModelView>,
}

/// One intraday auction over the backtest's days, all pools.
#[derive(Debug, Serialize, ToSchema)]
pub struct AuctionBacktestView {
    /// `ida1`, `ida2` or `ida3`.
    pub auction: &'static str,
    /// Days it took place.
    pub held: usize,
    /// Days it was cancelled.
    pub cancelled: usize,
    /// Days at least one pool traded; on the others every pool kept its position.
    pub traded: usize,
    /// The gain the re-plans expected, €.
    pub expected: f64,
    /// What the orders earned on top of the position before them, €.
    pub earned: f64,
    /// Days it earned money.
    pub won: usize,
    /// Days it lost money.
    pub lost: usize,
}

/// What re-planning in each intraday auction was worth on the last 14 days.
#[derive(Debug, Serialize, ToSchema)]
pub struct IntradayBacktestView {
    /// The day-ahead forecast model.
    pub model: String,
    /// Risk setting.
    #[schema(value_type = String)]
    pub risk: Risk,
    /// The days traded on paper, oldest first.
    pub days: Vec<String>,
    /// Per auction the scenario has.
    pub auctions: Vec<AuctionBacktestView>,
}

// ── handlers ───────────────────────────────────────────────────────────────────────────────────

/// Query of the plan routes.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PlanParams {
    /// Delivery day `YYYY-MM-DD` (default: the replayed day).
    pub day: Option<String>,
    /// Forecast model (default `ensemble`).
    pub model: Option<String>,
    /// `neutral`, `balanced` (default) or `cautious`.
    pub risk: Option<String>,
}

pub(crate) fn parse(f: &Forecasts, q: &PlanParams) -> Result<(Date, String, Risk), ClientError> {
    let bad = |d: String| ClientError::new(ErrorCode::InvalidRequest, d);
    let risk = match q.risk.as_deref() {
        None => Risk::Balanced,
        Some(r) => Risk::parse(r).ok_or_else(|| {
            bad(format!(
                "risk must be neutral, balanced or cautious; got {r:?}"
            ))
        })?,
    };
    let day = match q.day.as_deref() {
        None => f.default_day(),
        Some(s) => Date::parse(s, time::macros::format_description!("[year]-[month]-[day]"))
            .ok()
            .filter(|d| BusinessDay::new(*d).is_ok())
            .ok_or_else(|| bad("day must be a date like 2025-10-02".to_owned()))?,
    };
    let today = flexpool_core::calendar::to_berlin(f.now()).date();
    if (day - today).whole_days().abs() > crate::forecast::DAY_WINDOW {
        return Err(bad(format!(
            "day {day} is more than {} days from {today}",
            crate::forecast::DAY_WINDOW
        )));
    }
    let model = q
        .model
        .clone()
        .unwrap_or_else(|| flexpool_forecast::DEFAULT_MODEL.to_owned());
    if !f.model_names().contains(&model) {
        return Err(ClientError::new(
            ErrorCode::NotFound,
            format!("no forecast model {model:?}"),
        ));
    }
    Ok((day, model, risk))
}

/// `x-flexpool-cache: hit` or `miss` — whether the answer was solved for this request.
pub const CACHE_HEADER: &str = "x-flexpool-cache";

fn answer(v: &serde_json::Value, hit: bool) -> Response {
    let mut r = Json(v).into_response();
    r.headers_mut().insert(
        CACHE_HEADER,
        http::HeaderValue::from_static(if hit { "hit" } else { "miss" }),
    );
    r
}

/// Solves once per key, one solve at a time (plan/SR-002): the answer and whether it was cached.
async fn solve(
    p: Arc<Plans>,
    key: Key,
    work: impl FnOnce(&Plans) -> Result<serde_json::Value, Problem> + Send + 'static,
) -> Result<(Arc<serde_json::Value>, bool), ClientError> {
    if let Some(v) = p.cached(&key) {
        return Ok((v, true));
    }
    let Ok(_permit) = p.solving.acquire().await else {
        return Err(ClientError::new(
            ErrorCode::Overloaded,
            "the planner is shutting down",
        ));
    };
    // Another request may have solved it while this one waited.
    if let Some(v) = p.cached(&key) {
        return Ok((v, true));
    }
    let p2 = Arc::clone(&p);
    match tokio::task::spawn_blocking(move || work(&p2)).await {
        Ok(Ok(v)) => {
            let v = Arc::new(v);
            p.remember(key, Arc::clone(&v));
            Ok((v, false))
        }
        Ok(Err(e)) => Err(e.into()),
        Err(_) => Err(ClientError::new(ErrorCode::Internal, "the planner failed")),
    }
}

async fn serve(
    p: Arc<Plans>,
    key: Key,
    work: impl FnOnce(&Plans) -> Result<serde_json::Value, Problem> + Send + 'static,
) -> Response {
    match solve(p, key, work).await {
        Ok((v, hit)) => answer(&v, hit),
        Err(e) => e.into_response(),
    }
}

/// The day-ahead plan of every battery pool.
#[utoipa::path(get, path = "/api/v1/plan/day-ahead", tag = "plan", params(PlanParams),
    responses((status = 200, description = "The plan; `committed` from the gate on, `result` per pool once prices are published", body = PlanView),
              (status = 400, description = "Unknown risk or a bad day", body = crate::ProblemSchema),
              (status = 404, description = "No forecast for the day and model", body = crate::ProblemSchema),
              (status = 500, description = "The optimiser found no checked solution: no plan is shown", body = crate::ProblemSchema)),
    extensions(("x-mcp" = json!({"tool": "get_day_ahead_plan", "level": "read"}))))]
async fn get_plan(State(p): State<Arc<Plans>>, Query(q): Query<PlanParams>) -> Response {
    let (day, model, risk) = match parse(&p.forecasts, &q) {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    // The key needs the forecast's issue time: the gate once passed, else the clock.
    let now = p.forecasts.now();
    let at = p.forecasts.gate(day).map_or(now, |g| now.min(g));
    let published = p.forecasts.published(day, now).is_some();
    let held = held_line(&p.held(day));
    let key = Key::Plan(
        day,
        model.clone(),
        risk,
        at.unix_timestamp(),
        published,
        held,
    );
    serve(p, key, move |p| {
        p.compute(day, &model, risk)
            .map(|v| serde_json::to_value(v).unwrap_or_default())
    })
    .await
}

/// The forecast's effect on the bid: every model's bids over the last 14 days with published prices,
/// each day planned at its own gate on that model's forecast and executed on paper.
#[utoipa::path(get, path = "/api/v1/plan/day-ahead/backtest", tag = "plan", params(PlanParams),
    responses((status = 200, description = "Paper revenue, perfect foresight and capture per model and pool", body = BacktestView),
              (status = 400, description = "Unknown risk or a bad day", body = crate::ProblemSchema),
              (status = 404, description = "No such forecast model", body = crate::ProblemSchema)),
    extensions(("x-mcp" = json!({"tool": "get_plan_backtest", "level": "read"}))))]
async fn get_backtest(State(p): State<Arc<Plans>>, Query(q): Query<PlanParams>) -> Response {
    let (day, model, risk) = match parse(&p.forecasts, &q) {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    // Every model is planned once per day, risk and clock instant; choosing another model only
    // moves the mark.
    let key = Key::Backtest(day, risk, p.forecasts.now().unix_timestamp());
    match solve(p, key, move |p| {
        p.backtest(day, risk)
            .map(|v| serde_json::to_value(v).unwrap_or_default())
    })
    .await
    {
        Ok((v, hit)) => {
            let mut v = (*v).clone();
            v["model"] = serde_json::Value::from(model.as_str());
            if let Some(rows) = v["models"].as_array_mut() {
                for row in rows {
                    let current = row["model"] == model.as_str();
                    row["current"] = serde_json::Value::Bool(current);
                }
            }
            answer(&v, hit)
        }
        Err(e) => e.into_response(),
    }
}

/// What each intraday auction was worth: the last 14 days with every result known, traded on paper
/// with this installation's batteries and settings, the gain expected next to the gain earned. Each
/// decision reads only what was published when it was due; no balancing reserve is held.
#[utoipa::path(get, path = "/api/v1/plan/intraday/backtest", tag = "plan", params(PlanParams),
    responses((status = 200, description = "Expected and earned per auction", body = IntradayBacktestView),
              (status = 400, description = "Unknown risk or a bad day", body = crate::ProblemSchema),
              (status = 404, description = "No such forecast model", body = crate::ProblemSchema)),
    extensions(("x-mcp" = json!({"tool": "get_intraday_backtest", "level": "read"}))))]
async fn get_intraday_backtest(
    State(p): State<Arc<Plans>>,
    Query(q): Query<PlanParams>,
) -> Response {
    let (day, model, risk) = match parse(&p.forecasts, &q) {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    let days = p.forecasts.settled(day, BACKTEST_DAYS, p.forecasts.now());
    serve(
        p,
        Key::Intraday(days.clone(), model.clone(), risk),
        move |p| {
            p.intraday_backtest(&days, &model, risk)
                .map(|v| serde_json::to_value(v).unwrap_or_default())
        },
    )
    .await
}

/// One applied rule with its source.
#[derive(Debug, Serialize, ToSchema)]
pub struct RuleView {
    /// Rule id.
    pub id: String,
    /// What the source says.
    pub clause: String,
    /// The source's title.
    pub source: String,
    /// The source's URL.
    pub url: String,
}

/// The order behind a unit, if any.
#[derive(Debug, Serialize, ToSchema)]
pub struct WhyOrderView {
    /// `buy` or `sell`.
    pub side: &'static str,
    /// MW.
    pub mw: String,
    /// Protective limit, €/MWh.
    pub limit: String,
}

/// Why a pool does what it does in one market time unit — facts, never prose.
#[derive(Debug, Serialize, ToSchema)]
pub struct WhyView {
    /// Delivery day.
    pub day: String,
    /// Pool id.
    pub pool: String,
    /// Pool name.
    pub name: String,
    /// Unit start (RFC 3339).
    pub start: String,
    /// Unit length, minutes.
    pub minutes: u16,
    /// The order, or none: idle.
    pub order: Option<WhyOrderView>,
    /// The forecast's deciles q10…q90, €/MWh.
    pub quantiles: [f64; 9],
    /// Lowest and highest scenario price, €/MWh (the protective limits).
    pub low: f64,
    /// Highest scenario price, €/MWh.
    pub high: f64,
    /// Mean scenario price, €/MWh.
    pub expected_price: f64,
    /// Value of one more MWh stored after the unit, €/MWh.
    pub water_value: f64,
    /// Charge efficiency.
    pub eta_charge: f64,
    /// Discharge efficiency.
    pub eta_discharge: f64,
    /// Cycle cost, €/MWh discharged.
    pub cycle_cost: f64,
    /// State of charge before and after, percent.
    pub soc_before_pct: f64,
    /// After.
    pub soc_after_pct: f64,
    /// Charge, MW.
    pub charge_mw: f64,
    /// Discharge, MW.
    pub discharge_mw: f64,
    /// The pool's power for the plan, MW.
    pub power_mw: f64,
    /// The what-ifs offered for this pool, in a fixed order (036): `risk:<name>`, `no-reserve`,
    /// `no-order-limit`, `no-cycle-cost`.
    pub what_ifs: Vec<String>,
    /// Limits that bind: `soc-max`, `soc-min`, `power`, `end-level`.
    pub binding: Vec<&'static str>,
    /// The market rules applied, with their sources.
    pub rules: Vec<RuleView>,
    /// Forecast model.
    pub model: String,
    /// Risk setting.
    #[schema(value_type = String)]
    pub risk: Risk,
    /// The forecast's issue time.
    pub issued_at: String,
}

/// Which unit of which pool.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct WhyParams {
    /// Delivery day (default: the replayed day).
    pub day: Option<String>,
    /// Forecast model (default `ensemble`).
    pub model: Option<String>,
    /// Risk (default `balanced`).
    pub risk: Option<String>,
    /// Pool id.
    pub pool: String,
    /// Unit start (RFC 3339).
    pub start: String,
}

impl Plans {
    /// The facts behind one unit of one pool's plan.
    fn why(
        &self,
        planned: &Planned,
        pool: &str,
        start: OffsetDateTime,
    ) -> Result<WhyView, ClientError> {
        let (p, t) = unit_of(planned, pool, start)?;
        let step = &p.plan.steps[t];
        let st = &p.storage;
        let e = st.energy_mwh;
        let before = if t == 0 {
            st.start_mwh()
        } else {
            p.plan.steps[t - 1].soc_mwh
        };
        let eps = 1e-3;
        let mut binding = Vec::new();
        if step.soc_mwh >= flexpool_plan::SOC_MAX * e - eps * e {
            binding.push("soc-max");
        }
        if step.soc_mwh <= flexpool_plan::SOC_MIN * e + eps * e {
            binding.push("soc-min");
        }
        if step.charge_mw + step.discharge_mw >= st.power_mw * (1.0 - eps) {
            binding.push("power");
        }
        if t + 1 == planned.starts.len() && step.soc_mwh <= st.start_mwh() + eps * e {
            binding.push("end-level");
        }
        let rules = self.forecasts.rules();
        let cite = |id: &str| {
            let entry = rules
                .entries()
                .find(|en| en.id == id && en.applies(planned.day))?;
            let src = rules.source_of(entry)?;
            Some(RuleView {
                id: id.to_owned(),
                clause: entry.clause.clone(),
                source: src.title.clone(),
                url: src.url.clone(),
            })
        };
        let order = p
            .plan
            .orders
            .iter()
            .find(|o| o.start == start)
            .map(|o| WhyOrderView {
                side: if o.side == Side::Buy { "buy" } else { "sell" },
                mw: o.mw.to_string(),
                limit: o.limit.to_string(),
            });
        Ok(WhyView {
            day: planned.day.to_string(),
            pool: p.id.clone(),
            name: p.name.clone(),
            start: rfc3339(start),
            minutes: planned.minutes,
            order,
            quantiles: planned.quantiles[t].map(r2),
            low: r2(step.low),
            high: r2(step.high),
            expected_price: r2(step.expected_price),
            water_value: r2(step.water_value),
            eta_charge: r4(st.eta_charge()),
            eta_discharge: r4(st.eta_discharge()),
            cycle_cost: st.cycle_cost,
            soc_before_pct: r2(before / e * 100.0),
            soc_after_pct: r2(step.soc_mwh / e * 100.0),
            charge_mw: r2(step.charge_mw),
            discharge_mw: r2(step.discharge_mw),
            power_mw: r2(st.power_mw),
            what_ifs: offered(planned, p).iter().map(|c| c.name()).collect(),
            binding,
            rules: [
                "da.mtu",
                "da.gate",
                "da.price-limits",
                "da.volume-granularity",
                "da.price-granularity",
            ]
            .iter()
            .filter_map(|id| cite(id))
            .collect(),
            model: planned.model.clone(),
            risk: planned.risk,
            issued_at: rfc3339(planned.issued_at),
        })
    }
}

/// The planned pool `pool`.
fn pool_of<'a>(planned: &'a Planned, pool: &str) -> Result<&'a PlannedPool, ClientError> {
    planned
        .pools
        .iter()
        .find(|p| p.id == pool)
        .ok_or_else(|| ClientError::new(ErrorCode::NotFound, format!("no planned pool {pool:?}")))
}

/// The pool and the index of the unit starting at `start` in `planned`.
fn unit_of<'a>(
    planned: &'a Planned,
    pool: &str,
    start: OffsetDateTime,
) -> Result<(&'a PlannedPool, usize), ClientError> {
    let p = pool_of(planned, pool)?;
    let t = planned
        .starts
        .iter()
        .position(|s| *s == start)
        .ok_or_else(|| {
            ClientError::new(
                ErrorCode::InvalidRequest,
                format!(
                    "{} is not a market time unit of {}",
                    rfc3339(start),
                    planned.day
                ),
            )
        })?;
    Ok((p, t))
}

/// One setting a what-if changes (036): only settings the operator controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    /// Another risk setting.
    Risk(Risk),
    /// No balancing reserve held.
    NoReserve,
    /// No order-size limit: the pool's rated power.
    NoOrderLimit,
    /// No cycle cost.
    NoCycleCost,
}

impl Change {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "no-reserve" => Some(Self::NoReserve),
            "no-order-limit" => Some(Self::NoOrderLimit),
            "no-cycle-cost" => Some(Self::NoCycleCost),
            _ => s
                .strip_prefix("risk:")
                .and_then(Risk::parse)
                .map(Self::Risk),
        }
    }

    fn name(self) -> String {
        match self {
            Self::Risk(r) => format!("risk:{}", r.name()),
            Self::NoReserve => "no-reserve".into(),
            Self::NoOrderLimit => "no-order-limit".into(),
            Self::NoCycleCost => "no-cycle-cost".into(),
        }
    }
}

/// The what-ifs that can matter for `p` (036/FR-001), by template from its facts.
fn offered(planned: &Planned, p: &PlannedPool) -> Vec<Change> {
    let mut out: Vec<Change> = Risk::ALL
        .into_iter()
        .filter(|r| *r != planned.risk)
        .map(Change::Risk)
        .collect();
    if p.reserve.is_some() {
        out.push(Change::NoReserve);
    }
    if planned.settings.max_order_mw > 0 && p.storage.power_mw < p.rated_mw - 1e-9 {
        out.push(Change::NoOrderLimit);
    }
    if planned.settings.cycle_cost > 0 {
        out.push(Change::NoCycleCost);
    }
    out
}

/// A pool's revenue across the scenarios, €.
#[derive(Debug, Serialize, ToSchema)]
pub struct WhatIfRevenueView {
    /// Mean.
    pub expected: f64,
    /// Mean of the worst 10 %.
    pub cvar10: f64,
}

/// One unit of a what-if: the net position of the plan and of the variant.
#[derive(Debug, Serialize, ToSchema)]
pub struct WhatIfUnitView {
    /// Unit start (RFC 3339).
    pub start: String,
    /// The plan's net position, MW (sell positive).
    pub plan_mw: f64,
    /// The variant's net position, MW (sell positive).
    pub variant_mw: f64,
}

/// What one pool's plan would be with one setting changed (036): a question, never a plan.
#[derive(Debug, Serialize, ToSchema)]
pub struct WhatIfView {
    /// Delivery day.
    pub day: String,
    /// Pool id.
    pub pool: String,
    /// Pool name.
    pub name: String,
    /// The change asked.
    pub change: String,
    /// The plan's risk setting.
    #[schema(value_type = String)]
    pub risk: Risk,
    /// The asked unit; without one, the unit whose position changes most (042).
    pub at: WhatIfUnitView,
    /// The plan's revenue.
    pub plan: WhatIfRevenueView,
    /// The variant's revenue.
    pub variant: WhatIfRevenueView,
    /// Every unit of the day.
    pub units: Vec<WhatIfUnitView>,
}

/// Which unit of which pool, and the change.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct WhatIfParams {
    /// Delivery day (default: the replayed day).
    pub day: Option<String>,
    /// Forecast model (default `ensemble`).
    pub model: Option<String>,
    /// Risk (default `balanced`).
    pub risk: Option<String>,
    /// Pool id.
    pub pool: String,
    /// Unit start (RFC 3339). Without it the answer names the unit that changes most (042).
    pub start: Option<String>,
    /// `risk:<neutral|balanced|cautious>`, `no-reserve`, `no-order-limit` or `no-cycle-cost`, as
    /// offered by *Warum?*.
    pub change: String,
}

impl Plans {
    /// The what-if (036): `pool`'s plan solved again on the plan's own scenarios with `change`,
    /// on copies — the plan, its cache, the settings and the held reserve are not touched
    /// (036-what-if/SR-001), and nothing is journaled.
    fn what_if(
        &self,
        planned: &Planned,
        pool: &str,
        start: Option<OffsetDateTime>,
        change: &str,
    ) -> Result<WhatIfView, Box<Response>> {
        let (p, asked) = match start {
            Some(start) => unit_of(planned, pool, start)
                .map(|(p, t)| (p, Some(t)))
                .map_err(|e| Box::new(e.into_response()))?,
            None => (
                pool_of(planned, pool).map_err(|e| Box::new(e.into_response()))?,
                None,
            ),
        };
        let offer = offered(planned, p);
        let Some(change) = Change::parse(change).filter(|c| offer.contains(c)) else {
            let names: Vec<String> = offer.iter().map(|c| c.name()).collect();
            return Err(Box::new(
                ClientError::new(
                    ErrorCode::InvalidRequest,
                    format!(
                        "{change:?} is not a what-if for pool {pool}; offered: {}",
                        names.join(", ")
                    ),
                )
                .into_response(),
            ));
        };
        let mut storage = p.storage;
        let mut reserve = p.reserve.clone();
        let mut risk = planned.risk;
        match change {
            Change::Risk(r) => risk = r,
            Change::NoReserve => reserve = None,
            Change::NoOrderLimit => storage.power_mw = p.rated_mw,
            Change::NoCycleCost => storage.cycle_cost = 0.0,
        }
        let variant = plan(
            &storage,
            &planned.draws,
            &planned.starts,
            planned.hours,
            risk,
            &planned.market,
            reserve.as_ref(),
        )
        .map_err(|e| Box::new(Problem::Plan(e).into_response()))?;
        let net = |s: &flexpool_plan::Step| r2(s.discharge_mw - s.charge_mw) + 0.0;
        let unit = |i: usize| WhatIfUnitView {
            start: rfc3339(planned.starts[i]),
            plan_mw: net(&p.plan.steps[i]),
            variant_mw: net(&variant.steps[i]),
        };
        // Without a unit: the one whose position changes most, the first on a tie or none (042).
        let t = asked.unwrap_or_else(|| {
            (0..planned.starts.len()).fold(0, |best, i| {
                let d = |k: usize| (net(&variant.steps[k]) - net(&p.plan.steps[k])).abs();
                if d(i) > d(best) + 1e-9 { i } else { best }
            })
        });
        let revenue = |r: &flexpool_plan::Revenue| WhatIfRevenueView {
            expected: r2(r.expected),
            cvar10: r2(r.cvar10),
        };
        Ok(WhatIfView {
            day: planned.day.to_string(),
            pool: p.id.clone(),
            name: p.name.clone(),
            change: change.name(),
            risk: planned.risk,
            at: unit(t),
            plan: revenue(&p.plan.revenue),
            variant: revenue(&variant.revenue),
            units: (0..planned.starts.len()).map(unit).collect(),
        })
    }
}

/// What one pool's plan would be with one setting changed: the plan's and the variant's position
/// per unit and their revenue, on the plan's own scenarios. A question, never a plan: nothing is
/// stored, journaled or released.
#[utoipa::path(get, path = "/api/v1/plan/day-ahead/what-if", tag = "plan", params(WhatIfParams),
    responses((status = 200, description = "The plan and the variant", body = WhatIfView),
              (status = 400, description = "Not a unit of the day, or a change not offered for the pool", body = crate::ProblemSchema),
              (status = 404, description = "No such pool or plan", body = crate::ProblemSchema)),
    extensions(("x-mcp" = json!({"tool": "what_if_plan_step", "level": "read"}))))]
async fn get_what_if(State(p): State<Arc<Plans>>, Query(q): Query<WhatIfParams>) -> Response {
    let pq = PlanParams {
        day: q.day,
        model: q.model,
        risk: q.risk,
    };
    let (day, model, risk) = match parse(&p.forecasts, &pq) {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    let start = match q
        .start
        .as_deref()
        .map(|s| OffsetDateTime::parse(s, &Rfc3339))
    {
        None => None,
        Some(Ok(t)) => Some(t),
        Some(Err(_)) => {
            return ClientError::new(
                ErrorCode::InvalidRequest,
                "start must be an RFC 3339 instant",
            )
            .into_response();
        }
    };
    // The plan and the variant under one permit of the one-solve bound (036-what-if/SR-002).
    let Ok(_permit) = p.solving.acquire().await else {
        return Problem::NotFound("the planner is shutting down".into()).into_response();
    };
    let plans = Arc::clone(&p);
    let answer = tokio::task::spawn_blocking(move || {
        let planned = plans
            .planned(day, &model, risk)
            .map_err(|e| Box::new(e.into_response()))?;
        plans.what_if(&planned, &q.pool, start, &q.change)
    })
    .await;
    match answer {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(r)) => *r,
        Err(_) => Problem::Plan(PlanError::Solver("the planner failed".into())).into_response(),
    }
}

/// Why one pool does what it does in one market time unit: the facts, the binding limits and the
/// rules with their sources.
#[utoipa::path(get, path = "/api/v1/plan/day-ahead/why", tag = "plan", params(WhyParams),
    responses((status = 200, description = "The facts", body = WhyView),
              (status = 400, description = "Not a unit of the day, or a bad choice", body = crate::ProblemSchema),
              (status = 404, description = "No such pool or plan", body = crate::ProblemSchema)),
    extensions(("x-mcp" = json!({"tool": "explain_plan_step", "level": "read"}))))]
async fn get_why(State(p): State<Arc<Plans>>, Query(q): Query<WhyParams>) -> Response {
    let pq = PlanParams {
        day: q.day,
        model: q.model,
        risk: q.risk,
    };
    let (day, model, risk) = match parse(&p.forecasts, &pq) {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    let Ok(start) = OffsetDateTime::parse(&q.start, &Rfc3339) else {
        return ClientError::new(
            ErrorCode::InvalidRequest,
            "start must be an RFC 3339 instant",
        )
        .into_response();
    };
    let planned = match p.planned_now(day, model, risk).await {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    match p.why(&planned, &q.pool, start) {
        Ok(v) => Json(v).into_response(),
        Err(e) => e.into_response(),
    }
}

/// The routes.
pub fn routes(plans: Arc<Plans>) -> Router {
    Router::new()
        .route("/api/v1/plan/day-ahead", get(get_plan))
        .route("/api/v1/plan/day-ahead/backtest", get(get_backtest))
        .route("/api/v1/plan/intraday/backtest", get(get_intraday_backtest))
        .route("/api/v1/plan/day-ahead/why", get(get_why))
        .route("/api/v1/plan/day-ahead/what-if", get(get_what_if))
        .route("/api/v1/plan/heat", get(heat::get_heat))
        .with_state(plans)
}

#[derive(utoipa::OpenApi)]
#[openapi(paths(get_plan, get_backtest, get_intraday_backtest, get_why, get_what_if, heat::get_heat),
    components(schemas(MembersView, heat::HeatPlanView, heat::HeatUnitView, heat::HeatCostView, heat::HeatIntervalView, BacktestModelView, WhyView, WhyOrderView, WhatIfView, WhatIfUnitView, WhatIfRevenueView, RuleView, PlanView, PoolPlanView, StepView, OrderView, RevenueView, ResultView, SettingsView, SkippedView, BacktestView, BacktestPoolView, IntradayBacktestView, AuctionBacktestView)),
    tags((name = "plan", description = "The day-ahead plan per battery pool: schedule, water values, protective limit orders and the paper result. Paper only.")))]
pub(crate) struct PlanDoc;

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests fail loudly")]
mod tests {
    use super::*;

    /// 042-zeitstrahl-lanes/SR-001: a what-if without a unit waits for the planner's one-solve
    /// permit like any other solve, and answers once the permit is free.
    #[tokio::test]
    async fn zeitstrahl_sr_001_a_what_if_without_a_unit_holds_the_one_solve_permit() {
        let examples = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
        let portfolio = Arc::new(
            crate::portfolio::load(std::path::Path::new(&format!("{examples}/portfolios/demo")))
                .unwrap()
                .0,
        );
        let sandbox = crate::sandbox::Sandbox::new(
            crate::sandbox::load(std::path::Path::new(&format!(
                "{examples}/scenarios/demo.toml"
            )))
            .unwrap(),
        );
        let forecasts = Forecasts::new(Some(sandbox)).unwrap();
        let plans = Plans::new(forecasts, portfolio, Settings::default(), None);
        let ask = |plans: &Arc<Plans>| {
            tokio::spawn(get_what_if(
                State(Arc::clone(plans)),
                Query(WhatIfParams {
                    day: None,
                    model: None,
                    risk: None,
                    pool: "nord".into(),
                    start: None,
                    change: "risk:neutral".into(),
                }),
            ))
        };
        let held = plans.solving.acquire().await.unwrap();
        let waiting = ask(&plans);
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(!waiting.is_finished(), "solved beside another solve");
        drop(held);
        let answer = waiting.await.unwrap();
        assert_eq!(answer.status(), axum::http::StatusCode::OK);
    }
}
