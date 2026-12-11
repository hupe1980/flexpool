//! What is specific to prices: the history as known at an instant, forecasts per market time unit,
//! the built-in models, and submissions chosen by their issue instant.

use flexpool_core::BusinessDay;
use flexpool_sim::View;
use probcast::jiff::Timestamp;
use probcast::{
    Archive, Baseline, Day, Ensemble, Forecaster, Levels, Quantiles, Series, Task, conformal,
};
use rust_decimal::prelude::ToPrimitive;
use serde::Serialize;
use time::{Date, Duration, OffsetDateTime};

use crate::ridge::{RIDGE, Ridge};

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
/// Days of history read: the errors' window and the week before it.
const HISTORY_DAYS: i64 = WINDOW_DAYS + 8;
/// The name of the median ensemble.
pub const ENSEMBLE: &str = "ensemble";
/// The model plans and forecasts use unless another is named.
pub const DEFAULT_MODEL: &str = ENSEMBLE;
/// The correlation from one unit to the next where a history is too short to show its own.
const DEFAULT_LAG1: f64 = 0.9;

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
    /// When it was issued: the instant of the view it read, or the server clock for submissions.
    #[serde(with = "time::serde::rfc3339")]
    pub issued_at: OffsetDateTime,
    /// The market time unit, minutes.
    pub minutes: u16,
    /// One entry per market time unit of the day.
    pub intervals: Vec<Interval>,
}

impl Forecast {
    fn from_quantiles(
        day: Date,
        model: &str,
        issued_at: OffsetDateTime,
        minutes: u16,
        start: OffsetDateTime,
        q: &Quantiles,
    ) -> Self {
        let step = Duration::minutes(i64::from(minutes));
        let mut at = start;
        let intervals = q
            .rows()
            .map(|row| {
                let mut deciles = [0.0; 9];
                deciles.copy_from_slice(row);
                let i = Interval {
                    start: at,
                    q: deciles,
                };
                at += step;
                i
            })
            .collect();
        Self {
            day,
            model: model.to_owned(),
            issued_at,
            minutes,
            intervals,
        }
    }

    /// The same numbers for probcast: to score, to combine, to sample.
    ///
    /// # Errors
    /// [`probcast::Error`] for values that are not finite or decrease.
    pub fn quantiles(&self) -> probcast::Result<Quantiles> {
        Quantiles::from_rows(Levels::deciles(), self.intervals.iter().map(|i| i.q))
    }
}

/// A built-in model. Each needs nothing but published prices, so one always has an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    /// One of probcast's baselines: yesterday, last week, their mean, the last 28 days.
    Baseline(Baseline),
    /// [`Ridge`].
    Ridge,
}

impl Model {
    /// Every built-in model.
    pub const ALL: [Self; 5] = [
        Self::BLEND,
        Self::Baseline(Baseline::Climatology),
        Self::Baseline(Baseline::NaiveDay),
        Self::NAIVE_WEEK,
        Self::Ridge,
    ];
    /// The mean of yesterday and last week.
    pub const BLEND: Self = Self::Baseline(Baseline::Blend);
    /// The reference of every relative score.
    pub const NAIVE_WEEK: Self = Self::Baseline(Baseline::NaiveWeek);

    /// Its name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Baseline(b) => b.name(),
            Self::Ridge => RIDGE,
        }
    }

    /// Parses a built-in model name.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.name() == s)
    }

    /// The lag-1 correlation of its errors before `day`, per step of the history.
    fn lag1(self, history: &Series<'_>, day: &Day) -> Option<f64> {
        let (start, errors) = match self {
            Self::Ridge => {
                let f = Ridge::fitted(history, day).ok()?;
                (f.start, f.errors)
            }
            Self::Baseline(b) => {
                let mut past = day.clone();
                let mut days = Vec::new();
                for _ in 0..WINDOW_DAYS {
                    past = past.previous().ok()?;
                    days.push(past.clone());
                }
                days.reverse();
                let errors = days
                    .iter()
                    .flat_map(|d| {
                        let point = b.point(*history, d);
                        history.on(d).into_iter().zip(point).map(|(y, p)| y - p)
                    })
                    .collect::<Vec<f64>>();
                (days.first()?.start(), errors)
            }
        };
        Series::new(start, day.step_minutes(), &errors).ok()?.lag1()
    }
}

impl Forecaster for Model {
    fn name(&self) -> &str {
        Self::name(*self)
    }

    fn forecast(&self, task: &Task<'_>) -> probcast::Result<Quantiles> {
        match self {
            Self::Baseline(b) => b.forecast(task),
            Self::Ridge => Ridge.forecast(task),
        }
    }
}

/// Why no forecast can be made.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NoForecast {
    /// The prices it needs are not known at the issue time.
    #[error("not enough price history known at the issue time to forecast {0}")]
    NoHistory(Date),
    /// An intraday auction has nothing to start from.
    #[error("the day-ahead prices of {0} are not published yet")]
    NotPublished(Date),
    /// A rule is missing for the day.
    #[error(transparent)]
    Rule(#[from] flexpool_rules::Missing),
    /// No such model.
    #[error("unknown forecast model {0:?}")]
    Unknown(String),
}

/// A submitted model on the trait: of the `versions` it sent, in that order, the latest issued by
/// the instant asked for counts. Of two stamped alike, that is the one sent last.
#[must_use]
pub fn submitted<'a>(
    name: &str,
    versions: impl IntoIterator<Item = &'a Forecast, IntoIter: DoubleEndedIterator>,
) -> Archive {
    let mut archive = Archive::new(name);
    for f in versions.into_iter().rev() {
        let day = BusinessDay::new(f.day)
            .ok()
            .and_then(|d| probcast_day(&d, f.minutes));
        if let (Some(day), Some(at), Ok(q)) = (day, instant(f.issued_at), f.quantiles()) {
            // Refused are an earlier version of the same instant and one that does not fill its
            // day: neither is a forecast to answer with.
            let _ = archive.add(&day, at, q);
        }
    }
    archive
}

/// The models of an installation: the built-ins, the submitted ones and the median ensemble.
///
/// Each is a [`Forecaster`]. The ensemble's members are fixed by rule, never by score: every other
/// model that has a forecast for the day as of the instant.
#[derive(Debug, Clone, Copy)]
pub struct Models<'a> {
    submitted: &'a [Archive],
}

impl<'a> Models<'a> {
    /// The built-ins, the ensemble and the submitted models, each made by [`submitted`].
    #[must_use]
    pub const fn new(submitted: &'a [Archive]) -> Self {
        Self { submitted }
    }

    /// Every name, the ensemble after the built-ins.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        Model::ALL
            .iter()
            .map(|m| m.name())
            .chain([ENSEMBLE])
            .chain(self.submitted.iter().map(Forecaster::name))
            .map(str::to_owned)
            .collect()
    }

    /// Every model's deciles for `day` as of `view`'s instant, in the order of [`Models::names`];
    /// `None` for a model that has no forecast. The ensemble reuses its members' answers.
    pub(crate) fn all(&self, known: &Known, at: OffsetDateTime) -> Vec<Option<Quantiles>> {
        let levels = Levels::deciles();
        let task = known.task(&levels, at);
        let run = |m: &dyn Forecaster| m.forecast(task.as_ref()?).ok();
        let mut out: Vec<Option<Quantiles>> = Model::ALL.iter().map(|m| run(m)).collect();
        let submitted: Vec<Option<Quantiles>> =
            self.submitted.iter().map(|model| run(model)).collect();
        let members: Vec<&Quantiles> = out.iter().chain(&submitted).flatten().collect();
        let ensemble = (members.len() >= 2)
            .then(|| probcast::median_ensemble(&members).ok())
            .flatten();
        out.push(ensemble);
        out.extend(submitted);
        out
    }

    /// The forecast of `name` for `day` with market time unit `minutes`, from what `view` knew.
    ///
    /// # Errors
    /// [`NoForecast`] for an unknown model, or one with nothing to say as of the view's instant.
    pub fn forecast(
        &self,
        name: &str,
        view: &View<'_>,
        day: &BusinessDay,
        minutes: u16,
    ) -> Result<Forecast, NoForecast> {
        let none = || NoForecast::NoHistory(day.date());
        let known = Known::at(view, day, minutes).ok_or_else(none)?;
        let at = view.instant();
        let mut models: Vec<&dyn Forecaster> =
            Model::ALL.iter().map(|m| m as &dyn Forecaster).collect();
        models.extend(self.submitted.iter().map(|s| s as &dyn Forecaster));
        let ensemble = Ensemble::new(models.clone());
        models.push(&ensemble);
        let model = models
            .into_iter()
            .find(|m| m.name() == name)
            .ok_or_else(|| NoForecast::Unknown(name.to_owned()))?;
        let levels = Levels::deciles();
        let task = known.task(&levels, at).ok_or_else(none)?;
        let q = model.forecast(&task).map_err(|_| none())?;
        Ok(Forecast::from_quantiles(
            day.date(),
            name,
            at,
            minutes,
            day.start(),
            &q,
        ))
    }
}

/// The correlation of a model's errors from one unit of `minutes` to the next, as known in `view`:
/// what the planner's scenarios need. A model without errors of its own (the climatology, the
/// ensemble, a submission) borrows the blend's. Within [0, 0.99]; 0.9 without enough history.
///
/// For an AR(1) process ρ per step scales as ρ^(step ÷ observed step), so hourly history serves a
/// quarter-hour day.
#[must_use]
pub fn error_lag1(model: &str, view: &View<'_>, day: &BusinessDay, minutes: u16) -> f64 {
    let own = Model::parse(model).filter(|m| *m != Model::Baseline(Baseline::Climatology));
    let known = Known::at(view, day, minutes);
    known
        .as_ref()
        .and_then(|k| {
            let history = k.series().ok()?;
            // On the history's own grid: an hourly price repeated four times is not persistence.
            let day = Day::new(k.day.date(), k.day.tz().clone(), k.step).ok()?;
            let rho = own
                .and_then(|m| m.lag1(&history, &day))
                .or_else(|| Model::BLEND.lag1(&history, &day))?;
            Some(
                rho.clamp(0.0, 0.99)
                    .powf(f64::from(minutes) / f64::from(k.step)),
            )
        })
        .map_or(DEFAULT_LAG1, |r| r.clamp(0.0, 0.99))
}

/// The prices before a delivery day as a view knew them, on one grid: NaN where nothing is known.
pub(crate) struct Known {
    /// The delivery day.
    pub day: Day,
    start: Timestamp,
    /// Minutes between two values: the finest market time unit in the window.
    step: u16,
    values: Vec<f64>,
}

impl Known {
    pub fn at(view: &View<'_>, day: &BusinessDay, minutes: u16) -> Option<Self> {
        let grid = probcast_day(day, minutes)?;
        let from = day.start() - Duration::days(HISTORY_DAYS);
        let seen = view.range(from, day.start());
        let step = seen.iter().map(|o| o.minutes).min().unwrap_or(minutes);
        let cell = i64::from(step) * 60;
        let mut values =
            vec![f64::NAN; usize::try_from((day.start() - from).whole_seconds() / cell).ok()?];
        for o in seen {
            let first = usize::try_from((o.start - from).whole_seconds() / cell).ok()?;
            let price = o.value.value().to_f64()?;
            let cells = usize::from(o.minutes / step);
            for v in values.iter_mut().skip(first).take(cells) {
                *v = price;
            }
        }
        Some(Self {
            day: grid,
            start: instant(from)?,
            step,
            values,
        })
    }

    pub fn series(&self) -> probcast::Result<Series<'_>> {
        Series::new(self.start, self.step, &self.values)
    }

    /// The task of forecasting the day at `at`, the view's instant.
    pub fn task<'a>(&'a self, levels: &'a Levels, at: OffsetDateTime) -> Option<Task<'a>> {
        let history = self.series().ok()?;
        let mut task = Task::prices(history, &self.day, levels, instant(at)?);
        // The view already holds what was published by then. probcast goes by the calendar and
        // would hide tomorrow's prices from this afternoon's forecast of the day after.
        task.history = history;
        Some(task)
    }
}

/// The same instant for probcast.
fn instant(t: OffsetDateTime) -> Option<Timestamp> {
    Timestamp::from_nanosecond(t.unix_timestamp_nanos()).ok()
}

/// `day` on probcast's calendar, cut into units of `minutes`.
pub(crate) fn probcast_day(day: &BusinessDay, minutes: u16) -> Option<Day> {
    let berlin = Day::berlin(civil(day.date())?).ok()?;
    Day::new(berlin.date(), berlin.tz().clone(), minutes).ok()
}

/// The same civil date for probcast.
pub(crate) fn civil(d: Date) -> Option<probcast::jiff::civil::Date> {
    probcast::jiff::civil::Date::new(
        i16::try_from(d.year()).ok()?,
        i8::try_from(u8::from(d.month())).ok()?,
        i8::try_from(d.day()).ok()?,
    )
    .ok()
}

/// A forecast of a later auction's prices around a known `centre` per unit: the centre plus
/// the empirical deciles of the past differences (later − centre) per local hour, with their lag-1
/// correlation within [0, 0.99] (0.5 without enough). `history` holds one list of (start,
/// difference) per past day, read as known at `issued_at`; with fewer than 24 of them the spread is
/// zero.
pub(crate) fn relative(
    day: &BusinessDay,
    model: &str,
    issued_at: OffsetDateTime,
    minutes: u16,
    centre: &[f64],
    history: &[Vec<(OffsetDateTime, f64)>],
) -> (Forecast, f64) {
    let from = day.start() - Duration::days(HISTORY_DAYS);
    let cell = i64::from(minutes) * 60;
    let cells = usize::try_from((day.start() - from).whole_seconds() / cell).unwrap_or(0);
    let mut errors = vec![f64::NAN; cells];
    for (t, d) in history.iter().flatten() {
        let i = usize::try_from((*t - from).whole_seconds().div_euclid(cell)).ok();
        if let Some(e) = i.and_then(|i| errors.get_mut(i)) {
            *e = *d;
        }
    }
    let around = || -> Option<(Quantiles, Option<f64>)> {
        let start = instant(from)?;
        let errors = Series::new(start, minutes, &errors).ok()?;
        let q = conformal(
            centre,
            &probcast_day(day, minutes)?,
            errors,
            &Levels::deciles(),
        );
        Some((q.ok()?, errors.lag1()))
    };
    let flat = || Quantiles::from_rows(Levels::deciles(), centre.iter().map(|c| [*c; 9])).ok();
    let (q, rho) = around().map_or_else(|| (flat(), None), |(q, rho)| (Some(q), rho));
    let forecast = q.map_or_else(
        || Forecast {
            day: day.date(),
            model: model.to_owned(),
            issued_at,
            minutes,
            intervals: Vec::new(),
        },
        |q| Forecast::from_quantiles(day.date(), model, issued_at, minutes, day.start(), &q),
    );
    (forecast, rho.map_or(0.5, |r| r.clamp(0.0, 0.99)))
}
