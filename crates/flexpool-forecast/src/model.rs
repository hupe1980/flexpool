//! The one trait every model implements, the built-in baselines (conformalized seasonal naive
//! forecasts and climatology), submitted models and the median ensemble.

use std::collections::BTreeMap;

use flexpool_core::BusinessDay;
use flexpool_sim::View;
use rust_decimal::prelude::ToPrimitive;
use serde::Serialize;
use time::{Date, Duration, OffsetDateTime, Time};

/// The quantile levels every forecast carries: the nine deciles, as EnergyBench scores them.
pub const LEVELS: [f64; 9] = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9];
/// The index of the median in [`LEVELS`].
pub const MEDIAN: usize = 4;
/// The index of the 80 % interval's ends in [`LEVELS`] (q10 and q90).
pub const LOW80: usize = 0;
/// See [`LOW80`].
pub const HIGH80: usize = 8;
/// Days of errors the intervals are calibrated on.
pub const WINDOW_DAYS: i64 = 28;
/// Below this many errors in an hour, the hour borrows all hours' errors.
const MIN_PER_HOUR: usize = 5;

/// One market time unit's quantiles.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Interval {
    /// Start (UTC).
    #[serde(with = "time::serde::rfc3339")]
    pub start: OffsetDateTime,
    /// The deciles q10…q90 ([`LEVELS`]), €/MWh, non-decreasing.
    pub q: [f64; 9],
}

/// A probabilistic forecast for one delivery day.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Forecast {
    /// The delivery day.
    pub day: Date,
    /// The model.
    pub model: String,
    /// When it was issued — the instant of the view it read (or the server clock for submissions).
    #[serde(with = "time::serde::rfc3339")]
    pub issued_at: OffsetDateTime,
    /// The market time unit, minutes.
    pub minutes: u16,
    /// One entry per market time unit of the day.
    pub intervals: Vec<Interval>,
}

/// The one trait every forecast model implements: a built-in baseline, a submitted model or the
/// median ensemble. A model reads only what `view` knew at its instant, the issue time.
pub trait Forecaster {
    /// The model's name.
    fn name(&self) -> &str;

    /// Whether flexpool computes it (a baseline or the ensemble) rather than receiving it.
    fn builtin(&self) -> bool {
        true
    }

    /// The forecast for `day` with market time unit `minutes`, from what `view` knew.
    ///
    /// # Errors
    /// [`NoForecast`] when the model has nothing to say for the day as of the view's instant.
    fn forecast(
        &self,
        view: &View<'_>,
        day: &BusinessDay,
        minutes: u16,
    ) -> Result<Forecast, NoForecast>;
}

/// A built-in baseline. Each needs nothing but published prices, so one is always on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Model {
    /// The price at the same Berlin time one day earlier.
    NaiveDay,
    /// … seven days earlier: the reference of every relative score.
    NaiveWeek,
    /// The mean of the two.
    Blend,
    /// The empirical deciles of the same Berlin time over the previous 28 days.
    Climatology,
}

impl Model {
    /// Every built-in baseline.
    pub const ALL: [Self; 4] = [
        Self::Blend,
        Self::Climatology,
        Self::NaiveDay,
        Self::NaiveWeek,
    ];

    /// Its name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::NaiveDay => "naive-day",
            Self::NaiveWeek => "naive-week",
            Self::Blend => "blend",
            Self::Climatology => "climatology",
        }
    }

    /// Parses a built-in model name.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.name() == s)
    }

    /// The point forecast for `t`, from prices known in `view`.
    fn point(self, view: &View<'_>, t: OffsetDateTime) -> Option<f64> {
        let back = |days| same_local_time(t, days).and_then(|s| price(view, s));
        match self {
            Self::NaiveDay => back(1),
            Self::NaiveWeek => back(7),
            Self::Blend => Some(0.5 * (back(1)? + back(7)?)),
            Self::Climatology => None,
        }
    }
}

impl Forecaster for Model {
    fn name(&self) -> &str {
        Model::name(*self)
    }

    fn forecast(
        &self,
        view: &View<'_>,
        day: &BusinessDay,
        minutes: u16,
    ) -> Result<Forecast, NoForecast> {
        builtin(*self, view, day, minutes)
    }
}

/// Why no forecast can be made.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NoForecast {
    /// The prices it needs are not known at the issue time.
    #[error("not enough price history known at the issue time to forecast {0}")]
    NoHistory(Date),
}

fn price(view: &View<'_>, t: OffsetDateTime) -> Option<f64> {
    view.containing(t)
        .ok()
        .flatten()
        .and_then(|o| o.value.value().to_f64())
}

/// The instant `days` days before `t` at the same Berlin wall-clock time. Across a DST switch the
/// elapsed offset is corrected; a local time that does not exist (the skipped spring hour) falls
/// back one hour.
#[must_use]
pub fn same_local_time(t: OffsetDateTime, days: i64) -> Option<OffsetDateTime> {
    let local = flexpool_core::calendar::to_berlin(t);
    let date = local.date().checked_sub(Duration::days(days))?;
    let wanted = local.time();
    let start = BusinessDay::new(date).ok()?.start();
    let mut candidate = start + (wanted - Time::MIDNIGHT);
    for _ in 0..2 {
        let got = flexpool_core::calendar::to_berlin(candidate);
        if got.date() == date && got.time() == wanted {
            return Some(candidate);
        }
        candidate += (wanted - got.time()) + Duration::days((date - got.date()).whole_days());
    }
    // The skipped hour: one hour earlier exists.
    Some(start + (wanted - Time::MIDNIGHT) - Duration::hours(1))
}

fn local_hour(t: OffsetDateTime) -> u8 {
    flexpool_core::calendar::to_berlin(t).hour()
}

/// The empirical `level` quantile of sorted `xs` (linear interpolation, type 7).
fn quantile(xs: &[f64], level: f64) -> f64 {
    if xs.is_empty() {
        return 0.0;
    }
    #[expect(clippy::cast_precision_loss, reason = "a few thousand errors at most")]
    let pos = level * (xs.len() - 1) as f64;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a non-negative index within the slice"
    )]
    let (lo, hi) = (pos.floor() as usize, pos.ceil() as usize);
    xs[lo] + (xs[hi] - xs[lo]) * (pos - pos.floor())
}

/// The lag-1 autocorrelation of `model`'s errors over its calibration window before `day`, as known
/// in `view`, converted to a step of `minutes` (for an AR(1) process ρ per step scales as ρ^(step ÷
/// observed step), so hourly history serves quarter-hour days). Clipped to [0, 0.99]; `None` without
/// enough history.
#[must_use]
pub fn error_lag1(model: Model, view: &View<'_>, day: &BusinessDay, minutes: u16) -> Option<f64> {
    let mut errors: Vec<(OffsetDateTime, u16, f64)> = Vec::new();
    let mut date = day.date();
    for _ in 0..WINDOW_DAYS {
        date = date.previous_day()?;
        let Ok(past) = BusinessDay::new(date) else {
            break;
        };
        for o in view.range(past.start(), past.end()) {
            if let (Some(y), Some(p)) = (o.value.value().to_f64(), model.point(view, o.start)) {
                errors.push((o.start, o.minutes, y - p));
            }
        }
    }
    errors.sort_by_key(|e| e.0);
    // Adjacent pairs only, grouped by their step so that hourly and quarter-hourly history mix.
    let mut pairs: BTreeMap<u16, Vec<(f64, f64)>> = BTreeMap::new();
    for w in errors.windows(2) {
        if w[0].0 + Duration::minutes(i64::from(w[0].1)) == w[1].0 && w[0].1 == w[1].1 {
            pairs.entry(w[0].1).or_default().push((w[0].2, w[1].2));
        }
    }
    let (step, xy) = pairs.into_iter().max_by_key(|(_, v)| v.len())?;
    if xy.len() < 24 {
        return None;
    }
    #[expect(clippy::cast_precision_loss, reason = "a few thousand pairs at most")]
    let n = xy.len() as f64;
    let (mx, my) = (
        xy.iter().map(|p| p.0).sum::<f64>() / n,
        xy.iter().map(|p| p.1).sum::<f64>() / n,
    );
    let cov: f64 = xy.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    let vx: f64 = xy.iter().map(|p| (p.0 - mx).powi(2)).sum();
    let vy: f64 = xy.iter().map(|p| (p.1 - my).powi(2)).sum();
    if vx <= 0.0 || vy <= 0.0 {
        return None;
    }
    let r = (cov / (vx * vy).sqrt()).clamp(0.0, 0.99);
    Some(
        r.powf(f64::from(minutes) / f64::from(step))
            .clamp(0.0, 0.99),
    )
}

/// The built-in `model`'s forecast for `day` with market time unit `minutes`, from prices known in
/// `view` (its instant is the issue time).
///
/// # Errors
/// [`NoForecast::NoHistory`] when the prices a point or the calibration needs are not known.
pub fn builtin(
    model: Model,
    view: &View<'_>,
    day: &BusinessDay,
    minutes: u16,
) -> Result<Forecast, NoForecast> {
    if model == Model::Climatology {
        return climatology(view, day, minutes);
    }
    // Errors of the model over the previous days, as known at the issue time, per local hour.
    let mut by_hour: BTreeMap<u8, Vec<f64>> = BTreeMap::new();
    let mut date = day.date();
    for _ in 0..WINDOW_DAYS {
        let Some(earlier) = date.previous_day() else {
            break;
        };
        date = earlier;
        let Ok(past) = BusinessDay::new(date) else {
            break;
        };
        for o in view.range(past.start(), past.end()) {
            let (Some(y), Some(p)) = (o.value.value().to_f64(), model.point(view, o.start)) else {
                continue;
            };
            by_hour.entry(local_hour(o.start)).or_default().push(y - p);
        }
    }
    let mut pooled: Vec<f64> = by_hour.values().flatten().copied().collect();
    if pooled.len() < 24 {
        return Err(NoForecast::NoHistory(day.date()));
    }
    pooled.sort_by(f64::total_cmp);
    for errors in by_hour.values_mut() {
        errors.sort_by(f64::total_cmp);
    }
    let step = Duration::minutes(i64::from(minutes));
    let mut intervals = Vec::new();
    let mut start = day.start();
    while start < day.end() {
        let point = model
            .point(view, start)
            .ok_or(NoForecast::NoHistory(day.date()))?;
        let errors = by_hour
            .get(&local_hour(start))
            .filter(|e| e.len() >= MIN_PER_HOUR)
            .map_or(pooled.as_slice(), Vec::as_slice);
        let q = LEVELS.map(|level| point + quantile(errors, level));
        intervals.push(Interval { start, q });
        start += step;
    }
    Ok(Forecast {
        day: day.date(),
        model: model.name().to_owned(),
        issued_at: view.instant(),
        minutes,
        intervals,
    })
}

/// The climatology: per market time unit, the empirical deciles of the prices at the same Berlin
/// time on each of the previous [`WINDOW_DAYS`] days known in `view`.
fn climatology(view: &View<'_>, day: &BusinessDay, minutes: u16) -> Result<Forecast, NoForecast> {
    let step = Duration::minutes(i64::from(minutes));
    let mut intervals = Vec::new();
    let mut start = day.start();
    while start < day.end() {
        let mut seen: Vec<f64> = (1..=WINDOW_DAYS)
            .filter_map(|d| same_local_time(start, d).and_then(|s| price(view, s)))
            .collect();
        if seen.len() < 7 {
            return Err(NoForecast::NoHistory(day.date()));
        }
        seen.sort_by(f64::total_cmp);
        intervals.push(Interval {
            start,
            q: LEVELS.map(|l| quantile(&seen, l)),
        });
        start += step;
    }
    Ok(Forecast {
        day: day.date(),
        model: Model::Climatology.name().to_owned(),
        issued_at: view.instant(),
        minutes,
        intervals,
    })
}

/// The name of the median ensemble.
pub const ENSEMBLE: &str = "ensemble";

/// The quarter-hourly median of `members`, each decile on its own (EnergyBench's ensemble). Members
/// must cover the same intervals; `None` with fewer than two.
#[must_use]
pub fn median_of(members: &[Forecast]) -> Option<Forecast> {
    let first = members.first()?;
    if members.len() < 2
        || members.iter().any(|m| {
            m.day != first.day
                || m.minutes != first.minutes
                || m.intervals.len() != first.intervals.len()
                || m.intervals
                    .iter()
                    .zip(&first.intervals)
                    .any(|(a, b)| a.start != b.start)
        })
    {
        return None;
    }
    let intervals = first
        .intervals
        .iter()
        .enumerate()
        .map(|(t, i)| {
            let mut q = [0.0; 9];
            for (k, slot) in q.iter_mut().enumerate() {
                let mut xs: Vec<f64> = members.iter().map(|m| m.intervals[t].q[k]).collect();
                xs.sort_by(f64::total_cmp);
                *slot = quantile(&xs, 0.5);
            }
            // Medians of non-decreasing deciles are non-decreasing; the guard keeps it so in floats.
            for k in 1..q.len() {
                q[k] = q[k].max(q[k - 1]);
            }
            Interval { start: i.start, q }
        })
        .collect();
    Some(Forecast {
        day: first.day,
        model: ENSEMBLE.to_owned(),
        issued_at: members.iter().map(|m| m.issued_at).max()?,
        minutes: first.minutes,
        intervals,
    })
}

/// The median ensemble of fixed members: whichever of them has a forecast for the day as of the
/// view's instant. Membership is a rule, never a score.
pub struct Ensemble<'a> {
    members: Vec<&'a dyn Forecaster>,
}

impl<'a> Ensemble<'a> {
    /// The ensemble of `members`.
    #[must_use]
    pub fn new(members: Vec<&'a dyn Forecaster>) -> Self {
        Self { members }
    }
}

impl Forecaster for Ensemble<'_> {
    fn name(&self) -> &str {
        ENSEMBLE
    }

    fn forecast(
        &self,
        view: &View<'_>,
        day: &BusinessDay,
        minutes: u16,
    ) -> Result<Forecast, NoForecast> {
        let forecasts: Vec<Forecast> = self
            .members
            .iter()
            .filter_map(|m| m.forecast(view, day, minutes).ok())
            .collect();
        median_of(&forecasts).ok_or(NoForecast::NoHistory(day.date()))
    }
}

/// A submitted model: the versions it sent, of which the latest issued by the view's instant counts.
#[derive(Debug, Clone)]
pub struct Submitted {
    /// Its name.
    pub name: String,
    /// Every version kept, any day.
    pub versions: Vec<Forecast>,
}

impl Forecaster for Submitted {
    fn name(&self) -> &str {
        &self.name
    }

    fn builtin(&self) -> bool {
        false
    }

    fn forecast(
        &self,
        view: &View<'_>,
        day: &BusinessDay,
        minutes: u16,
    ) -> Result<Forecast, NoForecast> {
        self.versions
            .iter()
            .filter(|f| {
                f.day == day.date() && f.minutes == minutes && f.issued_at <= view.instant()
            })
            .max_by_key(|f| f.issued_at)
            .cloned()
            .ok_or(NoForecast::NoHistory(day.date()))
    }
}

/// A forecast of a later auction's prices (030: IDA1) relative to a known `centre` per unit: the
/// centre plus the empirical deciles of the past differences (later − centre) per local
/// hour, all hours pooled where an hour has fewer than five; with their lag-1 correlation within a
/// day, clipped to [0, 0.99] (0.5 without enough). `history` holds one list of (start, difference)
/// per past day, read as known at `issued_at`; with no history the spread is zero.
#[must_use]
pub fn relative(
    day: Date,
    model: &str,
    issued_at: OffsetDateTime,
    minutes: u16,
    centre: &[(OffsetDateTime, f64)],
    history: &[Vec<(OffsetDateTime, f64)>],
) -> (Forecast, f64) {
    let mut all: Vec<f64> = history.iter().flatten().map(|(_, d)| *d).collect();
    all.sort_by(f64::total_cmp);
    let mut by_hour: BTreeMap<u8, Vec<f64>> = BTreeMap::new();
    for (t, d) in history.iter().flatten() {
        by_hour.entry(local_hour(*t)).or_default().push(*d);
    }
    for v in by_hour.values_mut() {
        v.sort_by(f64::total_cmp);
    }
    let intervals = centre
        .iter()
        .map(|(start, c)| {
            let errors = by_hour
                .get(&local_hour(*start))
                .filter(|v| v.len() >= MIN_PER_HOUR)
                .unwrap_or(&all);
            let mut q = LEVELS.map(|l| c + quantile(errors, l));
            // Non-decreasing by construction; the guard keeps it so under rounding.
            for i in 1..q.len() {
                q[i] = q[i].max(q[i - 1]);
            }
            Interval { start: *start, q }
        })
        .collect();
    let (mut num, mut den) = (0.0, 0.0);
    #[expect(
        clippy::cast_precision_loss,
        reason = "a few thousand differences at most"
    )]
    let mean = all.iter().sum::<f64>() / all.len().max(1) as f64;
    for d in history {
        for w in d.windows(2) {
            num += (w[0].1 - mean) * (w[1].1 - mean);
        }
        for (_, x) in d {
            den += (x - mean) * (x - mean);
        }
    }
    let rho = if den > 0.0 && all.len() > 2 * MIN_PER_HOUR {
        (num / den).clamp(0.0, 0.99)
    } else {
        0.5
    };
    (
        Forecast {
            day,
            model: model.to_owned(),
            issued_at,
            minutes,
            intervals,
        },
        rho,
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::float_cmp, reason = "tests fail loudly")]
mod relative_tests {
    use super::*;
    use time::macros::{date, datetime};

    /// 030 R2: the centre is the median when differences are symmetric; the spread is theirs.
    #[test]
    fn the_spread_is_the_past_differences_around_the_centre() {
        let t0 = datetime!(2025-10-01 22:00 UTC);
        let centre = vec![(t0, 100.0)];
        let day: Vec<(OffsetDateTime, f64)> = (-5..=5)
            .map(|i| (t0 - time::Duration::days(1), f64::from(i)))
            .collect();
        let (f, rho) = relative(date!(2025 - 10 - 02), "ida1", t0, 15, &centre, &[day]);
        assert_eq!(f.intervals[0].q[MEDIAN], 100.0);
        assert_eq!(f.intervals[0].q[LOW80], 96.0);
        assert_eq!(f.intervals[0].q[HIGH80], 104.0);
        assert!((0.0..=0.99).contains(&rho));
        let (none, _) = relative(date!(2025 - 10 - 02), "ida1", t0, 15, &centre, &[]);
        assert_eq!(none.intervals[0].q, [100.0; 9]);
    }
}
