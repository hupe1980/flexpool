//! Scoring on EnergyBench's terms: point and interval scores per day, relative scores against the
//! reference as ratios of sums, and a Bradley–Terry rating on the Elo scale with a day bootstrap.
//!
//! The protocol (EnergyBench, arXiv 2611.07784): each delivery day is forecast at the cut-off,
//! thirty minutes before the day-ahead gate, from the prices known then; a forecast issued later is
//! never scored. flexpool runs it offline on its own price history, for one zone.

use flexpool_core::BusinessDay;
use flexpool_rules::RuleBook;
use flexpool_sim::Series;
use rust_decimal::prelude::ToPrimitive;
use serde::Serialize;
use time::{Date, Duration, OffsetDateTime};

use crate::model::{Forecast, Forecaster, HIGH80, LEVELS, LOW80, MEDIAN, Model};

/// The reference model of every relative score: the same quarter-hour one week earlier.
pub const REFERENCE: Model = Model::NaiveWeek;
/// How long before the day-ahead gate forecasts are taken (EnergyBench's 11:30 cut-off).
pub const CUTOFF_BEFORE_GATE: Duration = Duration::minutes(30);
/// Refits of the rating on resampled days.
pub const BOOTSTRAP: usize = 200;
/// The protocol, as the board names it.
pub const PROTOCOL: &str = "EnergyBench (arXiv 2611.07784), run offline";

/// The pinball (quantile) loss of quantile `q` at level `tau` for the outcome `y`.
#[must_use]
pub fn pinball(y: f64, q: f64, tau: f64) -> f64 {
    let d = y - q;
    (tau * d).max((tau - 1.0) * d)
}

/// The weighted interval score of one outcome over the nine deciles: twice their mean pinball loss.
#[must_use]
pub fn wis(y: f64, q: &[f64; 9]) -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "nine levels")]
    let n = LEVELS.len() as f64;
    2.0 / n
        * LEVELS
            .iter()
            .zip(q)
            .map(|(tau, q)| pinball(y, *q, *tau))
            .sum::<f64>()
}

/// The Winkler score of the central interval `[lo, hi]` at miss rate `alpha`: its width, plus
/// `2 ÷ alpha` times how far the outcome falls outside.
#[must_use]
pub fn winkler(y: f64, lo: f64, hi: f64, alpha: f64) -> f64 {
    (hi - lo) + 2.0 / alpha * ((lo - y).max(0.0) + (y - hi).max(0.0))
}

/// One model on one delivery day: sums, so relative scores are ratios of sums.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DayScore {
    /// The delivery day.
    pub day: Date,
    /// Market time units scored.
    pub n: u32,
    /// Σ |median − price|, €/MWh.
    pub abs: f64,
    /// Σ (median − price)², (€/MWh)².
    pub sq: f64,
    /// Σ (median − price): positive when the forecast was too high.
    pub err: f64,
    /// Σ WIS.
    pub wis: f64,
    /// Σ Winkler score of the 80 % interval.
    pub winkler80: f64,
    /// Units inside the 80 % interval.
    pub covered80: u32,
}

impl DayScore {
    /// Mean absolute error of the median, €/MWh.
    #[must_use]
    pub fn mae(&self) -> f64 {
        self.abs / f64::from(self.n.max(1))
    }
}

/// Scores `forecast` against the prices `actual` gives per interval start; `None` when no interval
/// has a published price.
#[must_use]
pub fn score(
    forecast: &Forecast,
    actual: &dyn Fn(OffsetDateTime) -> Option<f64>,
) -> Option<DayScore> {
    let mut s = DayScore {
        day: forecast.day,
        n: 0,
        abs: 0.0,
        sq: 0.0,
        err: 0.0,
        wis: 0.0,
        winkler80: 0.0,
        covered80: 0,
    };
    for i in &forecast.intervals {
        let Some(y) = actual(i.start) else { continue };
        let e = i.q[MEDIAN] - y;
        s.n += 1;
        s.abs += e.abs();
        s.sq += e * e;
        s.err += e;
        s.wis += wis(y, &i.q);
        s.winkler80 += winkler(y, i.q[LOW80], i.q[HIGH80], 0.2);
        s.covered80 += u32::from(i.q[LOW80] <= y && y <= i.q[HIGH80]);
    }
    (s.n > 0).then_some(s)
}

/// A rating on the Elo scale with its 95 % bootstrap interval.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Elo {
    /// 1000 + 400·log10 of the Bradley–Terry strength (geometric mean of strengths 1).
    pub rating: f64,
    /// 2.5th percentile of the refits.
    pub low: f64,
    /// 97.5th percentile of the refits.
    pub high: f64,
    /// Fewer races than min(12, a fifth of the most races of any model).
    pub provisional: bool,
}

/// One model over the board's window.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LadderRow {
    /// The model.
    pub model: String,
    /// Built-in (a baseline or the ensemble) or submitted.
    pub builtin: bool,
    /// Days scored.
    pub days: usize,
    /// Races run: days scored on which at least one other model was scored too.
    pub races: usize,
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
    /// Share of units inside the 80 % interval.
    pub coverage80: f64,
    /// Σ|error| ÷ the reference's Σ|error| over the days both were scored.
    pub rel_mae: Option<f64>,
    /// √(Σ error² ÷ the reference's) over the same days.
    pub rel_rmse: Option<f64>,
    /// Σ WIS ÷ the reference's over the same days.
    pub rel_wis: Option<f64>,
    /// The rating; `None` without a race.
    pub elo: Option<Elo>,
    /// Per-day scores, oldest first.
    pub scores: Vec<DayScore>,
}

/// The board: every model scored over the last delivery days with published prices, best first.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Ladder {
    /// The protocol the board follows.
    pub protocol: String,
    /// The reference model.
    pub reference: String,
    /// Minutes before the day-ahead gate forecasts are taken.
    pub cutoff_minutes: i64,
    /// The delivery days scored, oldest first.
    pub days: Vec<Date>,
    /// Rows by relative MAE, then MAE; models without a scored day last.
    pub rows: Vec<LadderRow>,
}

impl Ladder {
    /// Scores every one of `models` over the last `window` delivery days whose prices are known at
    /// `now`, each day with what the model knew at the cut-off.
    #[must_use]
    pub fn compute(
        series: &Series,
        rules: &RuleBook,
        now: OffsetDateTime,
        window: usize,
        models: &[&dyn Forecaster],
    ) -> Self {
        let known = series.at(now);
        let actual = |t: OffsetDateTime| {
            known
                .containing(t)
                .ok()
                .flatten()
                .and_then(|o| o.value.value().to_f64())
        };
        // Delivery days with published prices, newest first, from tomorrow backwards.
        let mut days = Vec::new();
        let mut date = flexpool_core::calendar::to_berlin(now).date().next_day();
        for _ in 0..(window + 10) {
            let Some(d) = date else { break };
            if let Ok(b) = BusinessDay::new(d)
                && !known.range(b.start(), b.end()).is_empty()
            {
                days.push(b);
                if days.len() == window {
                    break;
                }
            }
            date = d.previous_day();
        }
        days.reverse();
        let cutoff = |d: &BusinessDay| {
            rules
                .gate("da.gate", d.date())
                .ok()
                .map(|(g, _)| g - CUTOFF_BEFORE_GATE)
        };
        let scores: Vec<Vec<DayScore>> = models
            .iter()
            .map(|m| {
                days.iter()
                    .filter_map(|d| {
                        let (minutes, _) = rules.da_mtu(d.date()).ok()?;
                        let at = cutoff(d)?;
                        let f = m.forecast(&series.at(at), d, minutes).ok()?;
                        (f.issued_at <= at).then_some(())?;
                        score(&f, &actual)
                    })
                    .collect()
            })
            .collect();
        let reference = models
            .iter()
            .position(|m| m.name() == REFERENCE.name())
            .map(|i| scores[i].clone())
            .unwrap_or_default();
        let ratings = ratings(&days, &scores);
        let mut rows: Vec<LadderRow> = models
            .iter()
            .zip(scores)
            .zip(ratings)
            .map(|((m, s), elo)| row(m.name(), m.builtin(), s, &reference, elo))
            .collect();
        rows.sort_by(|a, b| {
            (a.days == 0)
                .cmp(&(b.days == 0))
                .then(
                    a.rel_mae
                        .unwrap_or(f64::INFINITY)
                        .total_cmp(&b.rel_mae.unwrap_or(f64::INFINITY)),
                )
                .then(a.mae.total_cmp(&b.mae))
        });
        Self {
            protocol: PROTOCOL.to_owned(),
            reference: REFERENCE.name().to_owned(),
            cutoff_minutes: CUTOFF_BEFORE_GATE.whole_minutes(),
            days: days.iter().map(BusinessDay::date).collect(),
            rows,
        }
    }
}

fn row(
    model: &str,
    builtin: bool,
    scores: Vec<DayScore>,
    reference: &[DayScore],
    elo: (usize, Option<Elo>),
) -> LadderRow {
    let n: u32 = scores.iter().map(|s| s.n).sum();
    let nf = f64::from(n.max(1));
    let sum = |f: fn(&DayScore) -> f64| scores.iter().map(f).sum::<f64>();
    // Ratios of sums over the days both were scored.
    let shared = |f: fn(&DayScore) -> f64| {
        let (mut a, mut b) = (0.0, 0.0);
        for s in &scores {
            if let Some(r) = reference.iter().find(|r| r.day == s.day) {
                a += f(s);
                b += f(r);
            }
        }
        (b > 0.0).then(|| a / b)
    };
    LadderRow {
        model: model.to_owned(),
        builtin,
        days: scores.len(),
        races: elo.0,
        mae: sum(|s| s.abs) / nf,
        rmse: (sum(|s| s.sq) / nf).sqrt(),
        bias: sum(|s| s.err) / nf,
        wis: sum(|s| s.wis) / nf,
        winkler80: sum(|s| s.winkler80) / nf,
        coverage80: f64::from(scores.iter().map(|s| s.covered80).sum::<u32>()) / nf,
        rel_mae: shared(|s| s.abs),
        rel_rmse: shared(|s| s.sq).map(f64::sqrt),
        rel_wis: shared(|s| s.wis),
        elo: elo.1,
        scores,
    }
}

/// SplitMix64 (Steele, Lea & Flood 2014): the bootstrap's deterministic draws.
struct SplitMix64(u64);

impl SplitMix64 {
    const fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        #[expect(clippy::cast_possible_truncation, reason = "a day index, n is small")]
        let i = (self.next() % n as u64) as usize;
        i
    }
}

/// Bradley–Terry strengths from `wins[i][j]` (games i won against j, ties counted half), by
/// Hunter's MM algorithm, with one virtual draw per model against an average opponent so every
/// strength stays finite. Normalised to a geometric mean of 1.
#[must_use]
pub fn bradley_terry(wins: &[Vec<f64>]) -> Vec<f64> {
    let k = wins.len();
    let mut p = vec![1.0; k];
    for _ in 0..500 {
        let mut next = p.clone();
        let mut moved: f64 = 0.0;
        for i in 0..k {
            // The virtual draw: half a win and one game against strength 1.
            let w: f64 = 0.5 + wins[i].iter().sum::<f64>();
            let mut denominator = 1.0 / (p[i] + 1.0);
            for j in 0..k {
                let games = wins[i][j] + wins[j][i];
                if i != j && games > 0.0 {
                    denominator += games / (p[i] + p[j]);
                }
            }
            next[i] = w / denominator;
        }
        #[expect(clippy::cast_precision_loss, reason = "a handful of models")]
        let mean_log = next.iter().map(|x| x.ln()).sum::<f64>() / k.max(1) as f64;
        for (x, old) in next.iter_mut().zip(&p) {
            *x /= mean_log.exp();
            moved = moved.max((*x - old).abs());
        }
        p = next;
        if moved < 1e-10 {
            break;
        }
    }
    p
}

fn elo(p: f64) -> f64 {
    1000.0 + 400.0 * p.log10()
}

/// Games per pair on the days in `picked` (indices into `days`, repeats allowed): each day is one
/// race, each pair scored that day one game, won by the lower MAE, ties split.
fn tally(scores: &[Vec<DayScore>], days: &[Date], picked: &[usize]) -> Vec<Vec<f64>> {
    let k = scores.len();
    let mut wins = vec![vec![0.0; k]; k];
    for &d in picked {
        let day = days[d];
        let maes: Vec<Option<f64>> = scores
            .iter()
            .map(|s| s.iter().find(|x| x.day == day).map(DayScore::mae))
            .collect();
        for i in 0..k {
            for j in (i + 1)..k {
                let (Some(a), Some(b)) = (maes[i], maes[j]) else {
                    continue;
                };
                let (wi, wj) = match a.total_cmp(&b) {
                    std::cmp::Ordering::Less => (1.0, 0.0),
                    std::cmp::Ordering::Greater => (0.0, 1.0),
                    std::cmp::Ordering::Equal => (0.5, 0.5),
                };
                wins[i][j] += wi;
                wins[j][i] += wj;
            }
        }
    }
    wins
}

/// Races and the rating of each model, in the order of `scores`.
fn ratings(days: &[BusinessDay], scores: &[Vec<DayScore>]) -> Vec<(usize, Option<Elo>)> {
    let dates: Vec<Date> = days.iter().map(BusinessDay::date).collect();
    let k = scores.len();
    let races: Vec<usize> = (0..k)
        .map(|i| {
            scores[i]
                .iter()
                .filter(|s| (0..k).any(|j| j != i && scores[j].iter().any(|x| x.day == s.day)))
                .count()
        })
        .collect();
    if k < 2 || dates.is_empty() {
        return races.into_iter().map(|r| (r, None)).collect();
    }
    let all: Vec<usize> = (0..dates.len()).collect();
    let point = bradley_terry(&tally(scores, &dates, &all));
    let mut rng = SplitMix64(0x2611_0778_4000_0001);
    let mut refits: Vec<Vec<f64>> = vec![Vec::with_capacity(BOOTSTRAP); k];
    for _ in 0..BOOTSTRAP {
        let picked: Vec<usize> = (0..dates.len()).map(|_| rng.below(dates.len())).collect();
        for (i, p) in bradley_terry(&tally(scores, &dates, &picked))
            .into_iter()
            .enumerate()
        {
            refits[i].push(elo(p));
        }
    }
    let most = races.iter().copied().max().unwrap_or(0);
    let threshold = 12.min(most / 5);
    (0..k)
        .map(|i| {
            if races[i] == 0 {
                return (0, None);
            }
            let mut r = std::mem::take(&mut refits[i]);
            r.sort_by(f64::total_cmp);
            let at = |q: f64| {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    clippy::cast_precision_loss,
                    reason = "an index into 200 refits"
                )]
                let idx = ((r.len() - 1) as f64 * q).round() as usize;
                r[idx]
            };
            (
                races[i],
                Some(Elo {
                    rating: elo(point[i]),
                    low: at(0.025),
                    high: at(0.975),
                    provisional: races[i] < threshold,
                }),
            )
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::float_cmp, reason = "tests fail loudly")]
mod tests {
    use super::*;

    #[test]
    fn wis_is_twice_the_mean_pinball_and_zero_on_a_perfect_forecast() {
        assert_eq!(wis(50.0, &[50.0; 9]), 0.0);
        let q = [10.0, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 90.0];
        let mean: f64 = LEVELS
            .iter()
            .zip(q)
            .map(|(t, q)| pinball(55.0, q, *t))
            .sum::<f64>()
            / 9.0;
        assert!((wis(55.0, &q) - 2.0 * mean).abs() < 1e-12);
    }

    #[test]
    fn winkler_adds_ten_times_the_miss_at_eighty_percent() {
        assert_eq!(winkler(50.0, 40.0, 60.0, 0.2), 20.0);
        assert_eq!(winkler(65.0, 40.0, 60.0, 0.2), 20.0 + 10.0 * 5.0);
        assert_eq!(winkler(30.0, 40.0, 60.0, 0.2), 20.0 + 10.0 * 10.0);
    }

    #[test]
    fn the_stronger_model_rates_higher_and_ratings_stay_finite() {
        // A beats B every time, B beats C every time, ten races.
        let wins = vec![
            vec![0.0, 10.0, 10.0],
            vec![0.0, 0.0, 10.0],
            vec![0.0, 0.0, 0.0],
        ];
        let p = bradley_terry(&wins);
        assert!(p[0] > p[1] && p[1] > p[2]);
        assert!(p.iter().all(|x| x.is_finite() && *x > 0.0));
        let gm = p.iter().map(|x| x.ln()).sum::<f64>() / 3.0;
        assert!(gm.abs() < 1e-9, "geometric mean 1");
        // Ties only: everyone at 1000.
        let ties = vec![vec![0.0, 5.0], vec![5.0, 0.0]];
        for x in bradley_terry(&ties) {
            assert!((elo(x) - 1000.0).abs() < 1e-6);
        }
    }
}
