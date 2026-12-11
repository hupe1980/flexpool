//! `ridge`: a small linear model that needs nothing but 28 days of prices.
//!
//! A day's price curve mostly repeats the last few days', corrected by how yesterday ended and how
//! the same weekday looked a week ago. So each day gets a **base** per local time, the mean of the
//! days before it, a day's weight halving every [`BASE_HALF_LIFE`] days and a day of the other kind
//! (weekday or weekend) counting [`OTHER_KIND`]; a **ridge regression** (Hoerl & Kennard 1970,
//! Technometrics 12(1)) learns the rest from four deviations from that base: yesterday's and last
//! week's at the same time, yesterday's mean and the mean of yesterday's last two hours. The
//! autoregressive idea is the LEAR benchmark's (Lago, Marcjasz, De Schutter & Weron 2021, Applied
//! Energy 293), cut down to what 28 days can support.
//!
//! The deciles come from the model's own errors on the days before, each forecast without seeing
//! that day, by [`probcast::conformal`]. The constants were chosen on real prices from 2025-11 to
//! 2026-03 and then left alone.

use probcast::jiff::civil::Weekday;
use probcast::{Day, Error, Forecaster, Levels, Quantiles, Result, Series, conformal};

/// Days of history read, the days its errors come from included.
pub const RIDGE_DAYS: usize = 28;
/// Days of history before its first error.
const WARM_UP: usize = 10;
/// Days a feature looks back.
const WEEK: usize = 7;
/// Half-life of a day's weight in the base, days.
const BASE_HALF_LIFE: f64 = 4.0;
/// Weight in the base of a weekend day for a weekday, and the reverse.
const OTHER_KIND: f64 = 0.15;
/// Penalty per unit of sample weight, on features scaled to unit variance.
const PENALTY: f64 = 0.1;
/// Half-life of a past day's weight in the regression, days.
const SAMPLE_HALF_LIFE: f64 = 14.0;
/// Features per interval.
const K: usize = 4;

/// A small linear model that needs nothing but [`RIDGE_DAYS`] days of prices: a recency-weighted mean
/// of the days before, corrected by a ridge regression on how yesterday and the same weekday a week
/// ago differed from it. Its deciles come from its own errors, by [`probcast::conformal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Ridge;

/// Its name.
pub const RIDGE: &str = "ridge";

/// One past day, summed up for the regression.
#[derive(Default, Clone)]
struct Sums {
    /// Σ x and Σ x² per feature, for their variance.
    first: [f64; K],
    second: [f64; K],
    /// Σ x·xᵀ and Σ x·(price − base).
    gram: [[f64; K]; K],
    cross: [f64; K],
    n: f64,
}

/// A day's base and features per local time.
type Inputs = (Vec<f64>, Vec<[f64; K]>);

/// The history as days by local time, oldest first; the last entry is the day to forecast.
struct Window {
    /// Prices per local time of an ordinary day; `None` for a day that is not fully known.
    days: Vec<Option<Vec<f64>>>,
    weekend: Vec<bool>,
    /// Slots in two hours.
    two_hours: usize,
}

impl Window {
    fn read(history: &Series<'_>, day: &Day) -> Result<(Self, Vec<Day>)> {
        let mut calendar = vec![day.clone()];
        for _ in 0..RIDGE_DAYS {
            let Some(next) = calendar.last().map(Day::previous).transpose()? else {
                break;
            };
            calendar.push(next);
        }
        calendar.reverse();
        let slots = 24 * 60 / usize::from(day.step_minutes());
        let mut days: Vec<Option<Vec<f64>>> = calendar[..RIDGE_DAYS]
            .iter()
            .map(|d| by_local_time(&history.on(d), &d.slots(), slots))
            .collect();
        days.push(None);
        let weekend = calendar
            .iter()
            .map(|d| matches!(d.date().weekday(), Weekday::Saturday | Weekday::Sunday))
            .collect();
        Ok((
            Self {
                days,
                weekend,
                two_hours: slots / 12,
            },
            calendar,
        ))
    }

    /// The weighted mean of the days before `i`, per local time.
    fn base(&self, i: usize) -> Option<Vec<f64>> {
        let mut sum: Vec<f64> = Vec::new();
        let mut total = 0.0;
        for (d, prices) in self.days[..i].iter().enumerate() {
            let Some(prices) = prices else { continue };
            let kind = if self.weekend[d] == self.weekend[i] {
                1.0
            } else {
                OTHER_KIND
            };
            let w = kind * half_life(i - d, BASE_HALF_LIFE);
            sum.resize(prices.len(), 0.0);
            for (s, p) in sum.iter_mut().zip(prices) {
                *s += w * p;
            }
            total += w;
        }
        (total > 0.0).then(|| sum.into_iter().map(|s| s / total).collect())
    }

    /// The four features per local time of day `i`, against its `base`.
    fn features(&self, i: usize, base: &[f64]) -> Option<Vec<[f64; K]>> {
        let off = |back: usize| -> Option<Vec<f64>> {
            let prices = self.days.get(i.checked_sub(back)?)?.as_ref()?;
            Some(prices.iter().zip(base).map(|(p, b)| p - b).collect())
        };
        let (yesterday, last_week) = (off(1)?, off(WEEK)?);
        let all = mean(&yesterday);
        let evening = mean(&yesterday[yesterday.len().saturating_sub(self.two_hours)..]);
        Some(
            yesterday
                .iter()
                .zip(&last_week)
                .map(|(y, w)| [*y, *w, all, evening])
                .collect(),
        )
    }

    /// The point forecasts per local time of every day from [`WARM_UP`] on, each made from the days
    /// before it alone; the last is the day to forecast.
    fn points(&self) -> Vec<Option<Vec<f64>>> {
        let n = self.days.len();
        let inputs: Vec<Option<Inputs>> = (0..n)
            .map(|i| {
                let base = self.base(i)?;
                let x = self.features(i, &base)?;
                Some((base, x))
            })
            .collect();
        let sums: Vec<Option<Sums>> = (0..n)
            .map(|i| {
                let (base, x) = inputs[i].as_ref()?;
                Some(Sums::of(x, base, self.days[i].as_ref()?))
            })
            .collect();
        (WARM_UP..n)
            .map(|i| {
                let (base, x) = inputs[i].as_ref()?;
                let beta = fit(&sums[..i]);
                Some(base.iter().zip(x).map(|(b, x)| b + dot(x, &beta)).collect())
            })
            .collect()
    }
}

impl Sums {
    fn of(x: &[[f64; K]], base: &[f64], prices: &[f64]) -> Self {
        let mut s = Self::default();
        for ((x, b), p) in x.iter().zip(base).zip(prices) {
            for j in 0..K {
                s.first[j] += x[j];
                s.second[j] += x[j] * x[j];
                s.cross[j] += x[j] * (p - b);
                for k in 0..K {
                    s.gram[j][k] += x[j] * x[k];
                }
            }
            s.n += 1.0;
        }
        s
    }
}

/// The ridge coefficients from the days before, the latest last.
fn fit(days: &[Option<Sums>]) -> [f64; K] {
    let (mut first, mut second, mut n) = ([0.0; K], [0.0; K], 0.0);
    let (mut gram, mut cross, mut weight) = ([[0.0; K]; K], [0.0; K], 0.0);
    for (i, s) in days.iter().enumerate() {
        let Some(s) = s else { continue };
        let w = half_life(days.len() - i, SAMPLE_HALF_LIFE);
        for j in 0..K {
            first[j] += s.first[j];
            second[j] += s.second[j];
            cross[j] += w * s.cross[j];
            for k in 0..K {
                gram[j][k] += w * s.gram[j][k];
            }
        }
        n += s.n;
        weight += w * s.n;
    }
    if n <= 0.0 {
        return [0.0; K];
    }
    // A feature without variance (constant prices) says nothing: its coefficient stays 0.
    let scale: [f64; K] = core::array::from_fn(|j| {
        let sd = (second[j] / n - (first[j] / n).powi(2)).max(0.0).sqrt();
        if sd > 1e-9 { 1.0 / sd } else { 0.0 }
    });
    for j in 0..K {
        cross[j] *= scale[j];
        for k in 0..K {
            gram[j][k] *= scale[j] * scale[k];
        }
        gram[j][j] += PENALTY * weight;
    }
    let beta = solve(gram, cross);
    core::array::from_fn(|j| beta[j] * scale[j])
}

/// Solves `a·x = b` for a symmetric positive definite `a` (the penalty makes it so), by Cholesky.
fn solve(a: [[f64; K]; K], b: [f64; K]) -> [f64; K] {
    let mut l = [[0.0; K]; K];
    for i in 0..K {
        for j in 0..=i {
            let s: f64 = (0..j).map(|k| l[i][k] * l[j][k]).sum();
            l[i][j] = if i == j {
                (a[i][i] - s).max(f64::MIN_POSITIVE).sqrt()
            } else {
                (a[i][j] - s) / l[j][j]
            };
        }
    }
    let mut y = [0.0; K];
    for i in 0..K {
        let s: f64 = (0..i).map(|k| l[i][k] * y[k]).sum();
        y[i] = (b[i] - s) / l[i][i];
    }
    let mut x = [0.0; K];
    for i in (0..K).rev() {
        let s: f64 = (i + 1..K).map(|k| l[k][i] * x[k]).sum();
        x[i] = (y[i] - s) / l[i][i];
    }
    x
}

fn dot(a: &[f64; K], b: &[f64; K]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[expect(clippy::cast_precision_loss, reason = "at most 1440 slots")]
fn mean(xs: &[f64]) -> f64 {
    xs.iter().sum::<f64>() / xs.len().max(1) as f64
}

#[expect(clippy::cast_precision_loss, reason = "at most 28 days")]
fn half_life(age: usize, days: f64) -> f64 {
    0.5_f64.powf(age as f64 / days)
}

/// One day's values by local time: the hour an autumn day repeats is averaged, the hour a spring
/// day skips takes the value before it. `None` when an interval of the day is not known.
fn by_local_time(values: &[f64], slots: &[usize], n: usize) -> Option<Vec<f64>> {
    let mut out = vec![(0.0, 0.0); n];
    for (v, s) in values.iter().zip(slots) {
        if v.is_nan() {
            return None;
        }
        let cell = out.get_mut(*s)?;
        cell.0 += v;
        cell.1 += 1.0;
    }
    let mut last = values.first().copied()?;
    Some(
        out.into_iter()
            .map(|(sum, count)| {
                if count > 0.0 {
                    last = sum / count;
                }
                last
            })
            .collect(),
    )
}

/// What the model makes of a history: the point forecast of the day, and its errors before it.
pub(crate) struct Fitted {
    /// One value per interval of the day.
    pub centre: Vec<f64>,
    /// The start of the first error.
    pub start: probcast::jiff::Timestamp,
    /// Price − forecast for every interval from there to the day, NaN where one is not known.
    pub errors: Vec<f64>,
}

impl Ridge {
    pub(crate) fn fitted(history: &Series<'_>, day: &Day) -> Result<Fitted> {
        let missing = || Error::NoHistory {
            model: RIDGE.to_owned(),
            day: day.date().to_string(),
            needed: "it needs yesterday, the same day last week, and at least 11 of the last 28 days",
        };
        let (window, calendar) = Window::read(history, day)?;
        let mut points = window.points();
        let centre = points.pop().flatten().ok_or_else(missing)?;
        let mut errors = Vec::new();
        for (d, point) in calendar[WARM_UP..RIDGE_DAYS].iter().zip(points) {
            let observed = history.on(d);
            match point {
                Some(p) => errors.extend(
                    observed
                        .iter()
                        .zip(d.slots())
                        .map(|(y, s)| y - p.get(s).copied().unwrap_or(f64::NAN)),
                ),
                None => errors.extend(observed.iter().map(|_| f64::NAN)),
            }
        }
        Ok(Fitted {
            centre: day
                .slots()
                .into_iter()
                .map(|s| centre.get(s).copied().ok_or_else(missing))
                .collect::<Result<_>>()?,
            start: calendar[WARM_UP].start(),
            errors,
        })
    }
}

impl Forecaster for Ridge {
    fn name(&self) -> &str {
        RIDGE
    }

    fn forecast(&self, history: Series<'_>, day: &Day, levels: &Levels) -> Result<Quantiles> {
        let f = Self::fitted(&history, day)?;
        let errors = Series::new(f.start, day.step_minutes(), &f.errors)?;
        conformal(&f.centre, day, errors, levels)
    }
}
