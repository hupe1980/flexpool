//! Forecasts: built-in day-ahead price forecasts, the benchmark ladder, and external
//! submissions.
//!
//! Built-ins read the sandbox's bitemporal prices at the test clock — never ahead of it
//! (forecast/SR-001). Submissions are validated against the rules (forecast/SR-002), stamped with
//! the server's clock and the caller's identity, owned by their first submitter (SR-003) and bounded
//! (SR-004). Only a forecast issued before its day's gate is ever scored.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Json, Router};
use flexpool_core::BusinessDay;
use flexpool_forecast::{
    CUTOFF_BEFORE_GATE, ENSEMBLE, Ensemble, Forecast, Forecaster, Interval, LEVELS, Ladder, Model,
    error_lag1,
};
use flexpool_rules::RuleBook;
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
/// External models one submitter may hold (040-energybench/SR-002): with the four built-in
/// baselines in every ensemble, no submitter is a majority of its median, and none fills the store.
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
}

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
        }))
    }

    /// The bundled rules.
    pub(crate) const fn rules(&self) -> &RuleBook {
        &self.rules
    }

    /// Every submitted model, as the trait sees it.
    fn submitted(&self) -> Vec<flexpool_forecast::Submitted> {
        lock(&self.external)
            .iter()
            .map(|(m, e)| flexpool_forecast::Submitted {
                name: m.clone(),
                versions: e
                    .by_day
                    .values()
                    .flatten()
                    .map(|s| s.forecast.clone())
                    .collect(),
            })
            .collect()
    }

    /// Whether `name` is computed here: a baseline or the median ensemble.
    pub(crate) fn is_builtin(name: &str) -> bool {
        Model::parse(name).is_some() || name == ENSEMBLE
    }

    /// The forecast `model` for `day` as it stood at `at`, with the lag-1 correlation of its errors
    /// (the blend's for a model without its own): a baseline or the ensemble computed from the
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
        let baselines = Model::ALL;
        let mut models: Vec<&dyn Forecaster> =
            baselines.iter().map(|m| m as &dyn Forecaster).collect();
        models.extend(submitted.iter().map(|s| s as &dyn Forecaster));
        let ensemble = Ensemble::new(models.clone());
        models.push(&ensemble);
        let chosen = models
            .into_iter()
            .find(|m| m.name() == model)
            .ok_or_else(|| format!("unknown forecast model {model:?}"))?;
        sandbox.with_replay(|r| {
            let view = r.series().at(at);
            let own = Model::parse(model).filter(|m| *m != Model::Climatology);
            let rho = own
                .and_then(|m| error_lag1(m, &view, &bd, minutes))
                .or_else(|| error_lag1(Model::Blend, &view, &bd, minutes))
                .unwrap_or(0.9);
            let forecast = chosen.forecast(&view, &bd, minutes).map_err(|e| {
                if chosen.builtin() {
                    e.to_string()
                } else {
                    format!(
                        "no forecast of model {model:?} for {day} issued by {}",
                        rfc3339(at)
                    )
                }
            })?;
            Ok((forecast, rho))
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

    /// The IDA1 results of `day` at `at`, one per market time unit — `None` before their
    /// publication or without IDA1 prices (a data file) (030).
    pub(crate) fn ida1_published(&self, day: Date, at: OffsetDateTime) -> Option<Vec<f64>> {
        let bd = BusinessDay::new(day).ok()?;
        let (minutes, _) = self.rules.da_mtu(day).ok()?;
        let units = usize::from(bd.len()) * 15 / usize::from(minutes.max(1));
        self.sandbox.as_ref()?.with_replay(|r| {
            let prices: Vec<f64> = r
                .ida1_series()
                .at(at)
                .range(bd.start(), bd.end())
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

    /// Whether the scenario has IDA1 prices at all (a data file has none) (030).
    pub(crate) fn has_ida1(&self) -> bool {
        self.sandbox
            .as_ref()
            .is_some_and(|s| s.with_replay(|r| !r.ida1_series().is_empty()))
    }

    /// The IDA1 forecast for `day` as it stood at `at`: centred on the published day-ahead prices,
    /// spread by the IDA1 − day-ahead differences of the past days known at `at` (030 R2).
    ///
    /// # Errors
    /// Why there is none: no day-ahead prices yet, no IDA1 in the scenario, an hourly day.
    pub(crate) fn ida1_as_of(
        &self,
        day: Date,
        at: OffsetDateTime,
    ) -> Result<(Forecast, f64), String> {
        let bd = BusinessDay::new(day).map_err(|e| e.to_string())?;
        let (minutes, _) = self.rules.da_mtu(day).map_err(|e| e.to_string())?;
        if minutes != 15 {
            return Err(format!("the day-ahead of {day} is not quarter-hourly"));
        }
        if !self.has_ida1() {
            return Err("this scenario has no IDA1 prices".into());
        }
        let sandbox = self.sandbox.as_ref().ok_or("no market data")?;
        sandbox.with_replay(|r| {
            let da = r.series().at(at);
            let ida = r.ida1_series().at(at);
            let centre: Vec<(OffsetDateTime, f64)> = da
                .range(bd.start(), bd.end())
                .into_iter()
                .filter_map(|o| Some((o.start, o.value.value().to_f64()?)))
                .collect();
            if centre.len() != usize::from(bd.len()) {
                return Err(format!(
                    "the day-ahead prices of {day} are not published yet"
                ));
            }
            let mut history = Vec::new();
            let mut date = day;
            for _ in 0..flexpool_forecast::WINDOW_DAYS {
                let Some(earlier) = date.previous_day() else {
                    break;
                };
                date = earlier;
                let Ok(d) = BusinessDay::new(date) else { break };
                let (a, b) = (da.range(d.start(), d.end()), ida.range(d.start(), d.end()));
                if a.is_empty() || a.len() != b.len() {
                    continue;
                }
                history.push(
                    a.iter()
                        .zip(&b)
                        .filter_map(|(x, y)| {
                            Some((
                                x.start,
                                y.value.value().to_f64()? - x.value.value().to_f64()?,
                            ))
                        })
                        .collect(),
                );
            }
            Ok(flexpool_forecast::relative(
                day, "ida1", at, minutes, &centre, &history,
            ))
        })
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
        Model::ALL
            .iter()
            .map(|m| m.name().to_owned())
            .chain(std::iter::once(ENSEMBLE.to_owned()))
            .chain(lock(&self.external).keys().cloned())
            .collect()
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
    /// Model (default `blend`).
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
    let model = q.model.unwrap_or_else(|| Model::Blend.name().to_owned());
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
    Json(f.view(&forecast, false, Some(who))).into_response()
}

/// The ladder's window.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct LadderParams {
    /// Delivery days scored, 1–28 (default 14).
    pub days: Option<usize>,
}

/// One model on one day.
#[derive(Debug, Serialize, ToSchema)]
pub struct DayScoreView {
    /// Delivery day.
    pub day: String,
    /// Mean absolute error of the median, €/MWh.
    pub mae: f64,
    /// Root mean squared error of the median, €/MWh.
    pub rmse: f64,
    /// Mean error of the median, €/MWh; positive when too high.
    pub bias: f64,
    /// Mean weighted interval score, €/MWh.
    pub wis: f64,
    /// Mean Winkler score of the 80 % interval, €/MWh.
    pub winkler80: f64,
    /// Share inside the 80 % interval.
    pub coverage80: f64,
}

/// A rating on the Elo scale.
#[derive(Debug, Serialize, ToSchema)]
pub struct EloView {
    /// Bradley–Terry rating, 1000 = the geometric mean of all models.
    pub rating: f64,
    /// 2.5th percentile of 200 refits on resampled days.
    pub low: f64,
    /// 97.5th percentile.
    pub high: f64,
    /// Fewer races than min(12, a fifth of the most races): read with care.
    pub provisional: bool,
}

/// One model.
#[derive(Debug, Serialize, ToSchema)]
pub struct LadderRowView {
    /// Model.
    pub model: String,
    /// A baseline or the ensemble, computed here.
    pub builtin: bool,
    /// Days scored.
    pub days: usize,
    /// Races: days scored beside at least one other model.
    pub races: usize,
    /// Relative MAE: Σ|error| ÷ the reference's on the shared days; below 1 beats it.
    pub rel_mae: Option<f64>,
    /// Relative RMSE.
    pub rel_rmse: Option<f64>,
    /// Relative weighted interval score.
    pub rel_wis: Option<f64>,
    /// Mean absolute error of the median, €/MWh.
    pub mae: f64,
    /// Root mean squared error, €/MWh.
    pub rmse: f64,
    /// Mean error, €/MWh; positive when too high.
    pub bias: f64,
    /// Mean weighted interval score over the deciles, €/MWh.
    pub wis: f64,
    /// Mean Winkler score of the 80 % interval, €/MWh.
    pub winkler80: f64,
    /// Share of prices inside the 80 % interval.
    pub coverage80: f64,
    /// The rating; absent without a race.
    pub elo: Option<EloView>,
    /// Per day, oldest first.
    pub scores: Vec<DayScoreView>,
}

/// `GET /api/v1/forecasts/day-ahead/ladder`.
#[derive(Debug, Serialize, ToSchema)]
pub struct LadderView {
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
    pub rows: Vec<LadderRowView>,
}

/// Rounded to thousandths, never `-0.0`.
fn r2(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0 + 0.0
}

/// The forecast board, on EnergyBench's terms: every model (the baselines, the median ensemble and
/// the submitted ones) forecast each day at the cut-off, 30 minutes before the gate, and scored
/// once its prices are published.
#[utoipa::path(get, path = "/api/v1/forecasts/day-ahead/ladder", tag = "forecast", params(LadderParams),
    responses((status = 200, description = "The board", body = LadderView),
              (status = 400, description = "Days outside 1–28", body = crate::ProblemSchema),
              (status = 404, description = "No price history", body = crate::ProblemSchema)),
    extensions(("x-mcp" = json!({"tool": "get_forecast_board", "level": "read"}))))]
async fn ladder(State(f): State<Arc<Forecasts>>, Query(q): Query<LadderParams>) -> Response {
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
    let submitted = f.submitted();
    let f2 = Arc::clone(&f);
    let l = tokio::task::spawn_blocking(move || {
        let baselines = Model::ALL;
        let mut models: Vec<&dyn Forecaster> =
            baselines.iter().map(|m| m as &dyn Forecaster).collect();
        models.extend(submitted.iter().map(|s| s as &dyn Forecaster));
        let ensemble = Ensemble::new(models.clone());
        models.push(&ensemble);
        sandbox.with_replay(|r| Ladder::compute(r.series(), &f2.rules, now, window, &models))
    })
    .await;
    let Ok(l) = l else {
        return ClientError::new(ErrorCode::Internal, "the board failed").into_response();
    };
    Json(LadderView {
        at: rfc3339(now),
        protocol: l.protocol,
        reference: l.reference,
        cutoff_minutes: l.cutoff_minutes,
        days: l.days.iter().map(ToString::to_string).collect(),
        rows: l
            .rows
            .into_iter()
            .map(|r| LadderRowView {
                model: r.model,
                builtin: r.builtin,
                days: r.days,
                races: r.races,
                rel_mae: r.rel_mae.map(r2),
                rel_rmse: r.rel_rmse.map(r2),
                rel_wis: r.rel_wis.map(r2),
                mae: r2(r.mae),
                rmse: r2(r.rmse),
                bias: r2(r.bias),
                wis: r2(r.wis),
                winkler80: r2(r.winkler80),
                coverage80: r2(r.coverage80),
                elo: r.elo.map(|e| EloView {
                    rating: e.rating.round(),
                    low: e.low.round(),
                    high: e.high.round(),
                    provisional: e.provisional,
                }),
                scores: r
                    .scores
                    .into_iter()
                    .map(|s| {
                        let n = f64::from(s.n.max(1));
                        DayScoreView {
                            day: s.day.to_string(),
                            mae: r2(s.abs / n),
                            rmse: r2((s.sq / n).sqrt()),
                            bias: r2(s.err / n),
                            wis: r2(s.wis / n),
                            winkler80: r2(s.winkler80 / n),
                            coverage80: r2(f64::from(s.covered80) / n),
                        }
                    })
                    .collect(),
            })
            .collect(),
    })
    .into_response()
}

/// The routes.
pub fn routes(forecasts: Arc<Forecasts>) -> Router {
    Router::new()
        .route(
            "/api/v1/forecasts/day-ahead",
            get(get_forecast).post(submit),
        )
        .route("/api/v1/forecasts/day-ahead/ladder", get(ladder))
        .with_state(forecasts)
}

#[derive(utoipa::OpenApi)]
#[openapi(paths(get_forecast, submit, ladder),
    components(schemas(ForecastView, IntervalView, SubmitRequest, LadderView, LadderRowView, DayScoreView, EloView)),
    tags((name = "forecast", description = "Probabilistic day-ahead price forecasts (nine deciles): built-in baselines, the median ensemble, submitted models, and the board on EnergyBench's terms, run offline. Never ahead of the clock.")))]
pub(crate) struct ForecastDoc;
