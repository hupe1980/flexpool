//! Forecasts: built-in day-ahead price forecasts, the forecast board, and external submissions.
//!
//! Built-ins read the sandbox's bitemporal prices at the test clock — never ahead of it
//! (forecast/SR-001). Submissions are validated against the rules (forecast/SR-002), stamped with
//! the server's clock and the caller's identity, owned by their first submitter (SR-003) and bounded
//! (SR-004). Only a forecast issued before its day's gate is ever scored.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Json, Router};
use flexpool_core::BusinessDay;
use flexpool_forecast::probcast::Archive;
use flexpool_forecast::{
    Board, CUTOFF_BEFORE_GATE, ENSEMBLE, Forecast, Forecaster as _, Interval, LEVELS, Means, Model,
    Models, PROTOCOL, REFERENCE, error_lag1,
};
use flexpool_rules::{Ida, RuleBook};
use flexpool_service::auth::Identity;
use flexpool_service::problem::{ClientError, ErrorCode};
use rust_decimal::prelude::ToPrimitive;
use serde::{Deserialize, Serialize};
use time::format_description::well_known::Rfc3339;
use time::{Date, OffsetDateTime};
use utoipa::{IntoParams, ToSchema};

use crate::sandbox::Sandbox;

/// External models kept at most (forecast/SR-004).
pub const MAX_MODELS: usize = 20;
/// External models one submitter may hold (040-energybench/SR-002): with the five built-in
/// models in every ensemble, no submitter is a majority of its median, and none fills the store.
pub const MAX_MODELS_PER_SUBMITTER: usize = 3;
/// Versions kept per model and day.
pub const MAX_VERSIONS: usize = 5;
/// Days accepted before and after today.
pub const DAY_WINDOW: i64 = 7;

#[derive(Debug)]
struct Submitted {
    forecast: Forecast,
    submitter: String,
}

#[derive(Debug, Default)]
struct External {
    owner: String,
    by_day: BTreeMap<Date, VecDeque<Submitted>>,
}

/// The forecast service.
#[derive(Debug)]
pub struct Forecasts {
    sandbox: Option<Arc<Sandbox>>,
    rules: RuleBook,
    external: Mutex<BTreeMap<String, External>>,
    /// Submissions accepted so far: a board computed before the latest one is out of date.
    submissions: AtomicU64,
    /// The last board per window, with what it was computed from (044 SR-004).
    boards: Mutex<BTreeMap<usize, (BoardKey, Arc<Board>)>>,
}

/// What a board depends on: the days with published prices, and the submissions.
type BoardKey = (Vec<Date>, u64);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn rfc3339(t: OffsetDateTime) -> String {
    t.format(&Rfc3339).unwrap_or_default()
}

fn bad(detail: impl Into<String>) -> Response {
    ClientError::new(ErrorCode::InvalidRequest, detail.into()).into_response()
}

impl Forecasts {
    /// The forecast service; with a sandbox, built-ins read its replay.
    ///
    /// # Errors
    /// The bundled rules do not load.
    pub fn new(sandbox: Option<Arc<Sandbox>>) -> Result<Arc<Self>, String> {
        let rules = RuleBook::bundled().map_err(|ps| {
            ps.iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        })?;
        Ok(Arc::new(Self {
            sandbox,
            rules,
            external: Mutex::new(BTreeMap::new()),
            submissions: AtomicU64::new(0),
            boards: Mutex::new(BTreeMap::new()),
        }))
    }

    /// The bundled rules.
    pub(crate) const fn rules(&self) -> &RuleBook {
        &self.rules
    }

    /// Every submitted model, as the trait sees it.
    fn submitted(&self) -> Vec<Archive> {
        lock(&self.external)
            .iter()
            .map(|(m, e)| {
                let sent = e.by_day.values().flatten().map(|s| &s.forecast);
                flexpool_forecast::submitted(m, sent)
            })
            .collect()
    }

    /// Whether `name` is computed here: a built-in model or the median ensemble.
    pub(crate) fn is_builtin(name: &str) -> bool {
        Model::parse(name).is_some() || name == ENSEMBLE
    }

    /// The forecast `model` for `day` as it stood at `at`, with the lag-1 correlation of its errors
    /// (the blend's for a model without its own): a built-in or the ensemble computed from the
    /// prices known at `at`, a submitted model's latest version issued at or before `at`
    /// (plan/SR-003). Every model answers through the one trait.
    pub(crate) fn as_of(
        &self,
        day: Date,
        model: &str,
        at: OffsetDateTime,
    ) -> Result<(Forecast, f64), String> {
        let sandbox = self
            .sandbox
            .as_ref()
            .ok_or("no price history is known: plans need market data (a scenario)")?;
        let bd = BusinessDay::new(day).map_err(|e| e.to_string())?;
        let (minutes, _) = self.rules.da_mtu(day).map_err(|e| e.to_string())?;
        let submitted = self.submitted();
        sandbox.with_replay(|r| {
            let view = r.series().at(at);
            let forecast = Models::new(&submitted)
                .forecast(model, &view, &bd, minutes)
                .map_err(|e| {
                    if Self::is_builtin(model) || !submitted.iter().any(|s| s.name() == model) {
                        e.to_string()
                    } else {
                        format!(
                            "no forecast of model {model:?} for {day} issued by {}",
                            rfc3339(at)
                        )
                    }
                })?;
            Ok((forecast, error_lag1(model, &view, &bd, minutes)))
        })
    }

    /// The board over the last `window` days with published prices at `now`. Computed once per set
    /// of days and submissions, one at a time (044 SR-004).
    fn board(&self, sandbox: &Sandbox, now: OffsetDateTime, window: usize) -> Arc<Board> {
        let mut boards = lock(&self.boards);
        // Read before the submissions themselves: one that arrives in between recomputes.
        let revision = self.submissions.load(Ordering::Acquire);
        let submitted = self.submitted();
        sandbox.with_replay(|r| {
            let key = (Board::days(r.series(), now, window), revision);
            if let Some((k, board)) = boards.get(&window)
                && *k == key
            {
                return Arc::clone(board);
            }
            let models = Models::new(&submitted);
            let board = Arc::new(Board::compute(
                r.series(),
                &self.rules,
                now,
                window,
                &models,
            ));
            boards.insert(window, (key, Arc::clone(&board)));
            board
        })
    }

    /// The published prices of `day` at `at`, one per market time unit — `None` before publication.
    pub(crate) fn published(&self, day: Date, at: OffsetDateTime) -> Option<Vec<f64>> {
        let bd = BusinessDay::new(day).ok()?;
        let (minutes, _) = self.rules.da_mtu(day).ok()?;
        let units = usize::from(bd.len()) * 15 / usize::from(minutes.max(1));
        self.sandbox.as_ref()?.with_replay(|r| {
            let prices: Vec<f64> = r
                .series()
                .at(at)
                .range(bd.start(), bd.end())
                .into_iter()
                .filter_map(|o| o.value.value().to_f64())
                .collect();
            (prices.len() == units).then_some(prices)
        })
    }

    /// The results of an intraday `auction` of `day` at `at`, one per unit it trades — `None` before
    /// their publication, and for good when it was cancelled (045).
    pub(crate) fn intraday_published(
        &self,
        day: Date,
        auction: Ida,
        at: OffsetDateTime,
    ) -> Option<Vec<f64>> {
        let end = BusinessDay::new(day).ok()?.end();
        let from = self.rules.ida(auction, day).ok()?.from;
        let units = usize::try_from((end - from).whole_minutes() / 15).ok()?;
        self.sandbox.as_ref()?.with_replay(|r| {
            let prices: Vec<f64> = r
                .auctions()
                .ida(auction)
                .at(at)
                .range(from, end)
                .into_iter()
                .filter_map(|o| o.value.value().to_f64())
                .collect();
            (prices.len() == units).then_some(prices)
        })
    }

    /// The balancing capacity clearing prices of `day` known at `at`, per product (FCR, aFRR⁺,
    /// aFRR⁻) one per block — `None` for a product before its results (031).
    pub(crate) fn capacity_published(
        &self,
        day: Date,
        at: OffsetDateTime,
    ) -> [Option<Vec<f64>>; 3] {
        let Ok(bd) = BusinessDay::new(day) else {
            return [None, None, None];
        };
        let blocks = flexpool_sim::synthetic::blocks(&bd).len();
        self.sandbox.as_ref().map_or([None, None, None], |s| {
            s.with_replay(|r| {
                r.capacity_series().each_ref().map(|series| {
                    let v: Vec<f64> = series
                        .at(at)
                        .range(bd.start(), bd.end())
                        .into_iter()
                        .filter_map(|o| o.value.value().to_f64())
                        .collect();
                    (v.len() == blocks && blocks > 0).then_some(v)
                })
            })
        })
    }

    /// The past clearing prices per block and product the balancing plan of `day` may know at
    /// `at`: the days before it, never `day` itself (031).
    ///
    /// # Errors
    /// Why there are none: no balancing prices in the scenario, no history known.
    pub(crate) fn capacity_as_of(
        &self,
        day: Date,
        at: OffsetDateTime,
    ) -> Result<flexpool_plan::Capacity, String> {
        let sandbox = self.sandbox.as_ref().ok_or("no market data")?;
        let bd = BusinessDay::new(day).map_err(|e| e.to_string())?;
        let blocks = flexpool_sim::synthetic::blocks(&bd).len();
        sandbox.with_replay(|r| {
            if r.capacity_series()[0].is_empty() {
                return Err("this scenario has no balancing prices".to_owned());
            }
            let mut history: Vec<[Vec<f64>; 3]> = vec![Default::default(); blocks];
            let mut date = day;
            for _ in 0..flexpool_forecast::WINDOW_DAYS {
                let Some(earlier) = date.previous_day() else {
                    break;
                };
                date = earlier;
                let Ok(d) = BusinessDay::new(date) else { break };
                for (k, series) in r.capacity_series().iter().enumerate() {
                    let v = series.at(at).range(d.start(), d.end());
                    // The b-th block of each day: clock-change days line up by position.
                    for (b, o) in v.iter().enumerate().take(blocks) {
                        if let Some(p) = o.value.value().to_f64() {
                            history[b][k].push(p);
                        }
                    }
                }
            }
            if history.iter().all(|h| h.iter().all(Vec::is_empty)) {
                return Err(format!("no balancing results before {day} are known yet"));
            }
            Ok(flexpool_plan::Capacity { history })
        })
    }

    /// Whether the scenario has `auction` at all; a data file holds the ones it names (045).
    pub(crate) fn offers(&self, auction: Ida) -> bool {
        self.sandbox
            .as_ref()
            .is_some_and(|s| s.with_replay(|r| r.offers(auction)))
    }

    /// An intraday `auction` of `day` ready to re-plan in, from what was known when the auction
    /// before it had its results (045-intraday-auctions/SR-005).
    ///
    /// # Errors
    /// Why there is none: no day-ahead prices yet, not in the scenario, an hourly day.
    pub(crate) fn auction(
        &self,
        day: Date,
        auction: Ida,
    ) -> Result<flexpool_plan::Auction, String> {
        if !self.offers(auction) {
            return Err(format!("this scenario has no {} prices", auction.label()));
        }
        // The book's units are the day-ahead's.
        if self.rules.da_mtu(day).is_ok_and(|(m, _)| m != 15) {
            return Err(format!("the day-ahead of {day} is not quarter-hourly"));
        }
        let sandbox = self.sandbox.as_ref().ok_or("no market data")?;
        sandbox.with_replay(|r| {
            flexpool_plan::Auction::prepare(r.auctions(), &self.rules, auction, day).map_err(|e| {
                match e {
                    flexpool_plan::PlanError::Forecast(why) => why,
                    e => e.to_string(),
                }
            })
        })
    }

    /// The past days among the `back` before `day` whose every result is known at `now`, latest
    /// first (045-intraday-auctions/SR-005).
    pub(crate) fn settled(&self, day: Date, back: i64, now: OffsetDateTime) -> Vec<Date> {
        (1..=back)
            .filter_map(|b| day.checked_sub(time::Duration::days(b)))
            .filter(|d| {
                self.rules
                    .ida(Ida::Third, *d)
                    .is_ok_and(|t| t.results <= now)
                    && self.published(*d, now).is_some()
            })
            .collect()
    }

    /// `days` traded on paper, each from what was known then: the day-ahead on `model`, then every
    /// intraday auction. A day the model had no forecast for is left out.
    ///
    /// # Errors
    /// The first day that could not be planned.
    pub(crate) fn track(
        &self,
        days: &[Date],
        storages: &[flexpool_plan::Storage],
        model: &str,
        risk: flexpool_plan::Risk,
        min_gain: f64,
    ) -> Result<Vec<flexpool_plan::DayTrack>, flexpool_plan::PlanError> {
        let Some(sandbox) = &self.sandbox else {
            return Ok(Vec::new());
        };
        // Copied out: the replay answers others while this is planned.
        let auctions = sandbox.with_replay(|r| r.auctions().clone());
        let submitted = self.submitted();
        let terms = flexpool_plan::Terms {
            models: Models::new(&submitted),
            model,
            risk,
            min_gain,
        };
        days.iter()
            .filter_map(|d| {
                match flexpool_plan::track(&auctions, &self.rules, *d, storages, &terms) {
                    Err(flexpool_plan::PlanError::Forecast(_)) => None,
                    other => Some(other),
                }
            })
            .collect()
    }

    /// Now: the test clock in scenario mode (submissions are stamped with it), else the wall clock.
    pub(crate) fn now(&self) -> OffsetDateTime {
        self.sandbox
            .as_ref()
            .map_or_else(OffsetDateTime::now_utc, |s| {
                OffsetDateTime::from_unix_timestamp(s.now())
                    .unwrap_or_else(|_| OffsetDateTime::now_utc())
            })
    }

    pub(crate) fn default_day(&self) -> Date {
        match &self.sandbox {
            Some(s) => s.scenario().day,
            None => flexpool_core::calendar::to_berlin(self.now())
                .date()
                .next_day()
                .unwrap_or(Date::MIN),
        }
    }

    pub(crate) fn gate(&self, day: Date) -> Option<OffsetDateTime> {
        self.rules.gate("da.gate", day).ok().map(|(g, _)| g)
    }

    pub(crate) fn model_names(&self) -> Vec<String> {
        Models::new(&self.submitted()).names()
    }

    /// The board's cut-off for `day`: 30 minutes before the day-ahead gate (EnergyBench's 11:30).
    pub(crate) fn cutoff(&self, day: Date) -> Option<OffsetDateTime> {
        self.gate(day).map(|g| g - CUTOFF_BEFORE_GATE)
    }
}

// ── views ──────────────────────────────────────────────────────────────────────────────────────

/// One market time unit.
#[derive(Debug, Serialize, ToSchema)]
pub struct IntervalView {
    /// Start (RFC 3339).
    pub start: String,
    /// The deciles q10…q90, €/MWh.
    pub q: [f64; 9],
}

/// A forecast.
#[derive(Debug, Serialize, ToSchema)]
pub struct ForecastView {
    /// Delivery day (YYYY-MM-DD).
    pub day: String,
    /// Model.
    pub model: String,
    /// A built-in model.
    pub builtin: bool,
    /// Issue time (RFC 3339): what it could know.
    pub issued_at: String,
    /// Who submitted it (external models).
    pub submitter: Option<String>,
    /// Versions kept for this model and day (external models; at most 5).
    pub versions: Option<usize>,
    /// Market time unit, minutes.
    pub minutes: u16,
    /// The day's day-ahead gate (RFC 3339).
    pub gate: Option<String>,
    /// The board's cut-off, 30 minutes before the gate (RFC 3339).
    pub cutoff: Option<String>,
    /// Issued after the cut-off: shown, never scored.
    pub late: bool,
    /// Quantile levels: the nine deciles.
    pub levels: [f64; 9],
    /// One entry per market time unit.
    pub intervals: Vec<IntervalView>,
    /// Every model that can be asked for.
    pub models: Vec<String>,
}

impl Forecasts {
    fn view(&self, f: &Forecast, builtin: bool, submitter: Option<String>) -> ForecastView {
        let versions = (!builtin).then(|| {
            lock(&self.external)
                .get(&f.model)
                .and_then(|e| e.by_day.get(&f.day))
                .map_or(0, VecDeque::len)
        });
        let gate = self.gate(f.day);
        let cutoff = self.cutoff(f.day);
        ForecastView {
            day: f.day.to_string(),
            model: f.model.clone(),
            builtin,
            issued_at: rfc3339(f.issued_at),
            submitter,
            versions,
            minutes: f.minutes,
            gate: gate.map(rfc3339),
            cutoff: cutoff.map(rfc3339),
            late: cutoff.is_some_and(|c| f.issued_at > c),
            levels: LEVELS,
            intervals: f
                .intervals
                .iter()
                .map(|i| IntervalView {
                    start: rfc3339(i.start),
                    q: i.q.map(|v| (v * 100.0).round() / 100.0),
                })
                .collect(),
            models: self.model_names(),
        }
    }
}

/// Which forecast.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ForecastParams {
    /// Delivery day `YYYY-MM-DD` (default: the scenario's day, or tomorrow).
    pub day: Option<String>,
    /// Model (default `ensemble`).
    pub model: Option<String>,
}

fn parse_day(s: &str) -> Option<Date> {
    Date::parse(s, time::macros::format_description!("[year]-[month]-[day]")).ok()
}

/// A day-ahead price forecast as of now: a built-in computed from what is known now, or an external
/// model's latest submission.
#[utoipa::path(get, path = "/api/v1/forecasts/day-ahead", tag = "forecast", params(ForecastParams),
    responses((status = 200, description = "The forecast", body = ForecastView),
              (status = 400, description = "Invalid day", body = crate::ProblemSchema),
              (status = 404, description = "Unknown model, no submission, or no price history", body = crate::ProblemSchema)),
    extensions(("x-mcp" = json!({"tool": "get_price_forecast", "level": "read"}))))]
async fn get_forecast(
    State(f): State<Arc<Forecasts>>,
    Query(q): Query<ForecastParams>,
) -> Response {
    let day = match q.day.as_deref() {
        None => f.default_day(),
        Some(s) => match parse_day(s) {
            Some(d) => d,
            None => return bad("day must be a date like 2025-10-02"),
        },
    };
    let model = q
        .model
        .unwrap_or_else(|| flexpool_forecast::DEFAULT_MODEL.to_owned());
    if Forecasts::is_builtin(&model) {
        if f.sandbox.is_none() {
            return ClientError::new(
                ErrorCode::NotFound,
                "no price history is known: built-in forecasts need market data (a scenario)",
            )
            .into_response();
        }
        // Once the cut-off has passed, the forecast that counts is the one made at the cut-off:
        // the same one the board scores, so the screen and the score agree.
        let now = f.now();
        let at = f.cutoff(day).map_or(now, |c| now.min(c));
        return match f.as_of(day, &model, at) {
            Ok((forecast, _)) => Json(f.view(&forecast, true, None)).into_response(),
            Err(e) => ClientError::new(ErrorCode::NotFound, e).into_response(),
        };
    }
    let latest = lock(&f.external)
        .get(&model)
        .and_then(|e| e.by_day.get(&day))
        .and_then(|v| v.back())
        .map(|s| (s.forecast.clone(), s.submitter.clone()));
    match latest {
        Some((forecast, submitter)) => {
            Json(f.view(&forecast, false, Some(submitter))).into_response()
        }
        None => ClientError::new(
            ErrorCode::NotFound,
            format!("no forecast of model {model:?} for {day}"),
        )
        .into_response(),
    }
}

/// A submission.
#[derive(Debug, Deserialize, ToSchema)]
pub struct SubmitRequest {
    /// Delivery day `YYYY-MM-DD`, within 7 days of today.
    pub day: String,
    /// Model name: lower-case letters, digits and `-`, up to 32; not a built-in's.
    pub model: String,
    /// One `[q10, q20, …, q90]` (nine deciles) per market time unit of the day, €/MWh,
    /// non-decreasing.
    pub quantiles: Vec<Vec<f64>>,
}

fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Submits an external model's forecast; the issue time is the server's. It is scored when issued
/// by the cut-off, 30 minutes before the gate, and joins that day's median ensemble.
#[utoipa::path(post, path = "/api/v1/forecasts/day-ahead", tag = "forecast", request_body = SubmitRequest,
    responses((status = 200, description = "Stored; `late` when issued after the gate", body = ForecastView),
              (status = 400, description = "Invalid: names the first bad interval", body = crate::ProblemSchema),
              (status = 415, description = "Body is not JSON", body = crate::ProblemSchema)))]
async fn submit(
    State(f): State<Arc<Forecasts>>,
    identity: Option<Extension<Identity>>,
    Json(r): Json<SubmitRequest>,
) -> Response {
    let who = identity.map_or_else(|| "unknown".to_owned(), |Extension(Identity(i))| i);
    if Forecasts::is_builtin(&r.model) {
        return bad(format!(
            "{:?} is a built-in model; submit under your own name",
            r.model
        ));
    }
    if !valid_name(&r.model) {
        return bad(
            "model must be 1–32 lower-case letters, digits or -, starting with a letter or digit",
        );
    }
    let Some(day) = parse_day(&r.day) else {
        return bad("day must be a date like 2025-10-02");
    };
    let now = f.now();
    let today = flexpool_core::calendar::to_berlin(now).date();
    if (day - today).whole_days().abs() > DAY_WINDOW {
        return bad(format!(
            "day {day} is more than {DAY_WINDOW} days from {today}"
        ));
    }
    let (Ok(bd), Ok((minutes, _)), Ok((lo, hi, _))) = (
        BusinessDay::new(day),
        f.rules.da_mtu(day),
        f.rules.da_price_limits(day),
    ) else {
        return bad(format!("no day-ahead rules for {day}"));
    };
    let expected = usize::from(bd.len()) * 15 / usize::from(minutes.max(1));
    if r.quantiles.len() != expected {
        return bad(format!(
            "{day} has {expected} intervals of {minutes} min; got {}",
            r.quantiles.len()
        ));
    }
    let (lo, hi) = (
        lo.value().to_f64().unwrap_or(f64::MIN),
        hi.value().to_f64().unwrap_or(f64::MAX),
    );
    let step = time::Duration::minutes(i64::from(minutes));
    let mut intervals = Vec::with_capacity(expected);
    for (k, q) in r.quantiles.iter().enumerate() {
        let start = bd.start() + step * i32::try_from(k).unwrap_or(i32::MAX);
        let problem = if q.len() != LEVELS.len() {
            Some("give the nine deciles q10, q20, …, q90")
        } else if q.iter().any(|v| !v.is_finite()) {
            Some("a value is not a finite number")
        } else if q.windows(2).any(|w| w[0] > w[1]) {
            Some("quantiles must not decrease")
        } else if q.iter().any(|v| *v < lo || *v > hi) {
            Some("a value is outside the day-ahead price limits")
        } else {
            None
        };
        if let Some(p) = problem {
            return bad(format!("interval {k} ({}): {p}", rfc3339(start)));
        }
        let mut deciles = [0.0; 9];
        deciles.copy_from_slice(q);
        intervals.push(Interval { start, q: deciles });
    }
    let forecast = Forecast {
        day,
        model: r.model.clone(),
        issued_at: now,
        minutes,
        intervals,
    };
    let mut ext = lock(&f.external);
    if let Some(e) = ext.get(&r.model)
        && e.owner != who
    {
        return bad(format!(
            "model {:?} belongs to {}; submit under another name",
            r.model, e.owner
        ));
    }
    if !ext.contains_key(&r.model) {
        if ext.values().filter(|e| e.owner == who).count() >= MAX_MODELS_PER_SUBMITTER {
            return bad(format!(
                "at most {MAX_MODELS_PER_SUBMITTER} models per submitter; submit a new version of one of yours"
            ));
        }
        if ext.len() >= MAX_MODELS {
            return bad(format!("at most {MAX_MODELS} external models are kept"));
        }
    }
    let e = ext.entry(r.model.clone()).or_insert_with(|| External {
        owner: who.clone(),
        by_day: BTreeMap::new(),
    });
    let versions = e.by_day.entry(day).or_default();
    if versions.len() >= MAX_VERSIONS {
        versions.pop_front();
    }
    versions.push_back(Submitted {
        forecast: forecast.clone(),
        submitter: who.clone(),
    });
    // Days older than the window are not scored any more: keep memory bounded.
    e.by_day
        .retain(|d, _| (*d - today).whole_days() >= -(DAY_WINDOW + 30));
    drop(ext);
    f.submissions.fetch_add(1, Ordering::Release);
    Json(f.view(&forecast, false, Some(who))).into_response()
}

/// The board's window.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct BoardParams {
    /// Delivery days scored, 1–28 (default 14).
    pub days: Option<usize>,
}

/// Mean scores over every price scored.
#[derive(Debug, Serialize, ToSchema)]
pub struct ScoresView {
    /// Mean absolute error of the median, €/MWh.
    pub mae: f64,
    /// Root mean squared error of the median, €/MWh.
    pub rmse: f64,
    /// Mean error of the median, €/MWh; positive when too high.
    pub bias: f64,
    /// Mean weighted interval score over the deciles, €/MWh.
    pub wis: f64,
    /// Mean Winkler score of the 80 % interval, €/MWh.
    pub winkler80: f64,
    /// Share of prices inside the 80 % interval.
    pub coverage80: f64,
}

impl From<Means> for ScoresView {
    fn from(m: Means) -> Self {
        Self {
            mae: r3(m.mae),
            rmse: r3(m.rmse),
            bias: r3(m.bias),
            wis: r3(m.wis),
            winkler80: r3(m.winkler80),
            coverage80: r3(m.coverage80),
        }
    }
}

/// One model on one day.
#[derive(Debug, Serialize, ToSchema)]
pub struct DayScoreView {
    /// Delivery day.
    pub day: String,
    /// Its scores.
    #[serde(flatten)]
    pub scores: ScoresView,
}

/// A ratio to the reference with its 95 % interval; below 1 beats the reference.
#[derive(Debug, Serialize, ToSchema)]
pub struct RatioView {
    /// The ratio of the sums over the days both were scored.
    pub value: f64,
    /// 2.5th percentile over resampled days; absent when too few days resample.
    pub low: Option<f64>,
    /// 97.5th percentile; absent when too few days resample.
    pub high: Option<f64>,
}

fn ratio(e: Option<flexpool_forecast::probcast::Estimate>) -> Option<RatioView> {
    e.map(|e| RatioView {
        value: r3(e.value),
        low: e.low.map(r3),
        high: e.high.map(r3),
    })
}

/// A rating on the Elo scale.
#[derive(Debug, Serialize, ToSchema)]
pub struct EloView {
    /// Bradley–Terry rating, 1000 = the geometric mean of all models.
    pub rating: f64,
    /// 2.5th percentile of the refits on resampled days.
    pub low: f64,
    /// 97.5th percentile.
    pub high: f64,
    /// Races: days scored beside at least one other model.
    pub races: usize,
    /// Fewer races than min(12, a fifth of the most races): read with care.
    pub provisional: bool,
}

/// One model.
#[derive(Debug, Serialize, ToSchema)]
pub struct BoardRowView {
    /// Model.
    pub model: String,
    /// Computed here: a built-in model or the ensemble.
    pub builtin: bool,
    /// Days scored.
    pub days: usize,
    /// In the 90 % model confidence set: these days cannot tell it from the most accurate model.
    /// With more than one such model, none of them is the best.
    pub best: bool,
    /// Its model confidence set p-value on daily MAE (Hansen, Lunde & Nason 2011); absent for a
    /// model not scored on every day.
    pub mcs: Option<f64>,
    /// Diebold–Mariano p-value of its daily MAE against the reference's; absent for the reference
    /// and with too few days.
    pub p_value: Option<f64>,
    /// Relative MAE.
    pub rel_mae: Option<RatioView>,
    /// Relative RMSE.
    pub rel_rmse: Option<RatioView>,
    /// Relative weighted interval score.
    pub rel_wis: Option<RatioView>,
    /// Mean gap between each decile's coverage and its level: 0 is perfectly calibrated.
    pub calibration: Option<f64>,
    /// Mean scores; absent without a scored day.
    pub scores: Option<ScoresView>,
    /// The rating; absent without a race.
    pub elo: Option<EloView>,
    /// Per day, oldest first.
    pub daily: Vec<DayScoreView>,
}

/// `GET /api/v1/forecasts/day-ahead/board`.
#[derive(Debug, Serialize, ToSchema)]
pub struct BoardView {
    /// As of (RFC 3339).
    pub at: String,
    /// The protocol: EnergyBench's, run offline on flexpool's prices.
    pub protocol: String,
    /// The reference model of the relative scores.
    pub reference: String,
    /// Forecasts are taken this many minutes before the day-ahead gate.
    pub cutoff_minutes: i64,
    /// Delivery days scored.
    pub days: Vec<String>,
    /// By relative MAE.
    pub rows: Vec<BoardRowView>,
}

/// Rounded to thousandths, never `-0.0`.
fn r3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0 + 0.0
}

/// The forecast board, on EnergyBench's terms: every model (the built-ins, the median ensemble and
/// the submitted ones) forecast each day at the cut-off, 30 minutes before the gate, and scored
/// once its prices are published. Each relative score carries its 95 % interval, and `best` marks
/// the models these days cannot tell apart.
#[utoipa::path(get, path = "/api/v1/forecasts/day-ahead/board", tag = "forecast", params(BoardParams),
    responses((status = 200, description = "The board", body = BoardView),
              (status = 400, description = "Days outside 1–28", body = crate::ProblemSchema),
              (status = 404, description = "No price history", body = crate::ProblemSchema)),
    extensions(("x-mcp" = json!({"tool": "get_forecast_board", "level": "read"}))))]
async fn board(State(f): State<Arc<Forecasts>>, Query(q): Query<BoardParams>) -> Response {
    let window = q.days.unwrap_or(14);
    if !(1..=28).contains(&window) {
        return bad("days must be 1–28");
    }
    let Some(sandbox) = f.sandbox.clone() else {
        return ClientError::new(
            ErrorCode::NotFound,
            "no price history is known: the board needs market data (a scenario)",
        )
        .into_response();
    };
    let now = f.now();
    let b = tokio::task::spawn_blocking(move || f.board(&sandbox, now, window)).await;
    let Ok(b) = b else {
        return ClientError::new(ErrorCode::Internal, "the board failed").into_response();
    };
    Json(BoardView {
        at: rfc3339(now),
        protocol: PROTOCOL.to_owned(),
        reference: REFERENCE.name().to_owned(),
        cutoff_minutes: CUTOFF_BEFORE_GATE.whole_minutes(),
        days: b.days.iter().map(ToString::to_string).collect(),
        rows: b.rows.iter().map(BoardRowView::from).collect(),
    })
    .into_response()
}

impl From<&flexpool_forecast::Row> for BoardRowView {
    fn from(r: &flexpool_forecast::Row) -> Self {
        Self {
            model: r.model.clone(),
            builtin: r.builtin,
            days: r.scores.len(),
            best: r.best(),
            mcs: r.mcs.map(r3),
            p_value: r.p_value.map(r3),
            rel_mae: ratio(r.rel_mae),
            rel_rmse: ratio(r.rel_rmse),
            rel_wis: ratio(r.rel_wis),
            calibration: r.calibration.map(r3),
            scores: (!r.scores.is_empty()).then(|| r.means.into()),
            elo: r.elo.map(|e| EloView {
                rating: e.elo.round(),
                low: e.low.round(),
                high: e.high.round(),
                races: e.races,
                provisional: e.provisional,
            }),
            daily: r
                .scores
                .iter()
                .map(|s| DayScoreView {
                    day: s.day.to_string(),
                    scores: Means::of([&s.scores]).into(),
                })
                .collect(),
        }
    }
}

/// The routes.
pub fn routes(forecasts: Arc<Forecasts>) -> Router {
    Router::new()
        .route(
            "/api/v1/forecasts/day-ahead",
            get(get_forecast).post(submit),
        )
        .route("/api/v1/forecasts/day-ahead/board", get(board))
        .with_state(forecasts)
}

#[derive(utoipa::OpenApi)]
#[openapi(paths(get_forecast, submit, board),
    components(schemas(ForecastView, IntervalView, SubmitRequest, BoardView, BoardRowView, RatioView, ScoresView, DayScoreView, EloView)),
    tags((name = "forecast", description = "Probabilistic day-ahead price forecasts (nine deciles): the built-in models, the median ensemble, submitted models, and the board on EnergyBench's terms, run offline. Never ahead of the clock.")))]
pub(crate) struct ForecastDoc;

#[cfg(test)]
mod tests {
    use super::*;
    use flexpool_sim::{Replay, Scenario};

    /// 044-real-price-forecasts/SR-004: the board is computed once per set of published days and
    /// submissions: asking again, later the same morning, answers from memory.
    #[test]
    fn sr_004_an_unchanged_board_is_not_computed_again() {
        let text =
            "name = \"t\"\nday = \"2025-10-02\"\n[market]\nsource = \"synthetic\"\nseed = 7\n";
        let scenario = Scenario::parse(text).expect("a scenario");
        let replay = Replay::new(
            scenario,
            RuleBook::bundled().expect("rules"),
            &flexpool_sim::Files::default(),
        );
        let sandbox = Sandbox::new(replay.expect("a replay"));
        let f = Forecasts::new(Some(Arc::clone(&sandbox))).expect("forecasts");
        let morning = time::macros::datetime!(2025-10-01 08:00 UTC);
        let first = f.board(&sandbox, morning, 7);
        let later = morning + time::Duration::hours(1);
        assert!(Arc::ptr_eq(&first, &f.board(&sandbox, later, 7)));
        // Another window, the day's prices and a submission each make a new one.
        assert_eq!(f.board(&sandbox, later, 5).days.len(), 5);
        let published = morning + time::Duration::hours(6);
        let next = f.board(&sandbox, published, 7);
        assert!(!Arc::ptr_eq(&first, &next));
        assert_eq!(next.days.last(), Some(&time::macros::date!(2025 - 10 - 02)));
        f.submissions.fetch_add(1, Ordering::Release);
        assert!(!Arc::ptr_eq(&next, &f.board(&sandbox, published, 7)));
    }
}
