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
use flexpool_forecast::{Forecast, Interval, LEVELS, Ladder, Model, builtin, error_lag1};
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

    /// The forecast `model` for `day` as it stood at `at`, with the lag-1 correlation of its errors
    /// (the blend's for an external model): a built-in computed from the prices known at `at`, an
    /// external model's latest version issued at or before `at` (plan/SR-003).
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
        let external = if Model::parse(model).is_some() {
            None
        } else {
            let ext = lock(&self.external);
            let latest = ext
                .get(model)
                .and_then(|e| e.by_day.get(&day))
                .and_then(|v| v.iter().rev().find(|s| s.forecast.issued_at <= at))
                .map(|s| s.forecast.clone());
            Some(latest.ok_or_else(|| {
                format!(
                    "no forecast of model {model:?} for {day} issued by {}",
                    rfc3339(at)
                )
            })?)
        };
        sandbox.with_replay(|r| {
            let view = r.series().at(at);
            let rho = error_lag1(Model::Blend, &view, &bd, minutes).unwrap_or(0.9);
            let forecast = match external {
                Some(f) => f,
                None => builtin(
                    Model::parse(model).unwrap_or(Model::Blend),
                    &view,
                    &bd,
                    minutes,
                )
                .map_err(|e| e.to_string())?,
            };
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
            .chain(lock(&self.external).keys().cloned())
            .collect()
    }
}

// ── views ──────────────────────────────────────────────────────────────────────────────────────

/// One market time unit.
#[derive(Debug, Serialize, ToSchema)]
pub struct IntervalView {
    /// Start (RFC 3339).
    pub start: String,
    /// The 10, 25, 50, 75 and 90 % quantiles, €/MWh.
    pub q: [f64; 5],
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
    /// Issued after the gate: shown, never scored.
    pub late: bool,
    /// Quantile levels.
    pub levels: [f64; 5],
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
        ForecastView {
            day: f.day.to_string(),
            model: f.model.clone(),
            builtin,
            issued_at: rfc3339(f.issued_at),
            submitter,
            versions,
            minutes: f.minutes,
            gate: gate.map(rfc3339),
            late: gate.is_some_and(|g| f.issued_at > g),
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
    if let Some(m) = Model::parse(&model) {
        let (Some(sandbox), Ok(bd), Ok((minutes, _))) =
            (&f.sandbox, BusinessDay::new(day), f.rules.da_mtu(day))
        else {
            return ClientError::new(
                ErrorCode::NotFound,
                "no price history is known: built-in forecasts need market data (a scenario)",
            )
            .into_response();
        };
        // Once the gate has passed, the forecast that counts is the one made at the gate:
        // the same one the ladder scores, so the screen and the score agree.
        let now = f.now();
        let at = f.gate(day).map_or(now, |g| now.min(g));
        return match sandbox.with_replay(|r| builtin(m, &r.series().at(at), &bd, minutes)) {
            Ok(forecast) => Json(f.view(&forecast, true, None)).into_response(),
            Err(e) => ClientError::new(ErrorCode::NotFound, e.to_string()).into_response(),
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
    /// One `[q10, q25, q50, q75, q90]` per market time unit of the day, €/MWh, non-decreasing.
    pub quantiles: Vec<[f64; 5]>,
}

fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Submits an external model's forecast; the issue time is the server's.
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
    if Model::parse(&r.model).is_some() {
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
        let problem = if q.iter().any(|v| !v.is_finite()) {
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
        intervals.push(Interval { start, q: *q });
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
    if !ext.contains_key(&r.model) && ext.len() >= MAX_MODELS {
        return bad(format!("at most {MAX_MODELS} external models are kept"));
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
    /// Quantile score, €/MWh.
    pub quantile_score: f64,
    /// 80 % coverage.
    pub coverage80: f64,
    /// 50 % coverage.
    pub coverage50: f64,
    /// Median absolute error, €/MWh.
    pub mae: f64,
}

/// One model.
#[derive(Debug, Serialize, ToSchema)]
pub struct LadderRowView {
    /// Model.
    pub model: String,
    /// Built-in.
    pub builtin: bool,
    /// Days scored.
    pub days: usize,
    /// Mean quantile score (mean pinball loss), €/MWh; lower is better.
    pub quantile_score: f64,
    /// 1 − score / reference score on the same days.
    pub skill: Option<f64>,
    /// Mean 80 % coverage.
    pub coverage80: f64,
    /// Mean 50 % coverage.
    pub coverage50: f64,
    /// Mean absolute error of the median, €/MWh.
    pub mae: f64,
    /// Per day, oldest first.
    pub scores: Vec<DayScoreView>,
}

/// `GET /api/v1/forecasts/day-ahead/ladder`.
#[derive(Debug, Serialize, ToSchema)]
pub struct LadderView {
    /// As of (RFC 3339).
    pub at: String,
    /// The reference model.
    pub reference: String,
    /// Delivery days scored.
    pub days: Vec<String>,
    /// Best first.
    pub rows: Vec<LadderRowView>,
}

/// Rounded to thousandths, never `-0.0`.
fn r2(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0 + 0.0
}

/// Every model ranked by quantile score over the last delivery days with known prices: built-ins
/// backtested as of each day's gate, external models on their gate-valid submissions.
#[utoipa::path(get, path = "/api/v1/forecasts/day-ahead/ladder", tag = "forecast", params(LadderParams),
    responses((status = 200, description = "The ladder", body = LadderView),
              (status = 400, description = "Days outside 1–28", body = crate::ProblemSchema),
              (status = 404, description = "No price history", body = crate::ProblemSchema)))]
async fn ladder(State(f): State<Arc<Forecasts>>, Query(q): Query<LadderParams>) -> Response {
    let window = q.days.unwrap_or(14);
    if !(1..=28).contains(&window) {
        return bad("days must be 1–28");
    }
    let Some(sandbox) = f.sandbox.clone() else {
        return ClientError::new(
            ErrorCode::NotFound,
            "no price history is known: the ladder needs market data (a scenario)",
        )
        .into_response();
    };
    let now = f.now();
    let external: Vec<(String, Vec<Forecast>)> = lock(&f.external)
        .iter()
        .map(|(m, e)| {
            (
                m.clone(),
                e.by_day
                    .values()
                    .flatten()
                    .map(|s| s.forecast.clone())
                    .collect(),
            )
        })
        .collect();
    let f2 = Arc::clone(&f);
    let l = tokio::task::spawn_blocking(move || {
        sandbox.with_replay(|r| Ladder::compute(r.series(), &f2.rules, now, window, &external))
    })
    .await;
    let Ok(l) = l else {
        return ClientError::new(ErrorCode::Internal, "the ladder failed").into_response();
    };
    Json(LadderView {
        at: rfc3339(now),
        reference: l.reference,
        days: l.days.iter().map(ToString::to_string).collect(),
        rows: l
            .rows
            .into_iter()
            .map(|r| LadderRowView {
                model: r.model,
                builtin: r.builtin,
                days: r.days,
                quantile_score: r2(r.quantile_score),
                skill: r.skill.map(r2),
                coverage80: r2(r.coverage80),
                coverage50: r2(r.coverage50),
                mae: r2(r.mae),
                scores: r
                    .scores
                    .into_iter()
                    .map(|s| DayScoreView {
                        day: s.day.to_string(),
                        quantile_score: r2(s.quantile_score),
                        coverage80: r2(s.coverage80),
                        coverage50: r2(s.coverage50),
                        mae: r2(s.mae),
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
    components(schemas(ForecastView, IntervalView, SubmitRequest, LadderView, LadderRowView, DayScoreView)),
    tags((name = "forecast", description = "Probabilistic day-ahead price forecasts: built-in conformalized baselines, external submissions and the benchmark ladder. Never ahead of the clock.")))]
pub(crate) struct ForecastDoc;
