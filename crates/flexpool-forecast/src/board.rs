//! The board: every model forecast each day at the cut-off and compared by probcast.
//!
//! The protocol is EnergyBench's (Genov, Martinez Alonso & Bergmeir 2026, arXiv 2611.07784): each
//! delivery day is forecast thirty minutes before the day-ahead gate from the prices known then, and
//! a forecast issued later is never scored. flexpool runs it offline on its own price history, for
//! one zone, and adds what 14 days can and cannot show: a 95 % interval on each relative score, the
//! Diebold–Mariano test against the reference and the model confidence set.

use flexpool_core::BusinessDay;
use flexpool_rules::RuleBook;
use flexpool_sim::Series;
use probcast::{Estimate, Metric, Rating, Scores};
use rust_decimal::prelude::ToPrimitive;
use time::{Date, Duration, OffsetDateTime};

use crate::model::{ENSEMBLE, Known, Model, Models, probcast_day};

/// The reference model of every relative score: the same quarter-hour one week earlier.
pub const REFERENCE: Model = Model::NAIVE_WEEK;
/// How long before the day-ahead gate forecasts are taken (EnergyBench's 11:30 cut-off).
pub const CUTOFF_BEFORE_GATE: Duration = Duration::minutes(30);
/// The same cut-off as probcast gates the board: 11:30 Berlin on the day before delivery, half an
/// hour before the 12:00 day-ahead gate.
const CUTOFF: probcast::Cutoff = probcast::Cutoff::Prices(11, 30);
/// The protocol, as the board names it.
pub const PROTOCOL: &str = "EnergyBench (arXiv 2611.07784), run offline";
/// A model belongs to the best when its confidence-set p-value is at least this: the 90 % set.
pub const BEST_SET: f64 = 0.1;
const SERIES: &str = "price";

/// The scores of one delivery day.
#[derive(Debug, Clone, PartialEq)]
pub struct DayScore {
    /// The delivery day.
    pub day: Date,
    /// Everything probcast scores on it.
    pub scores: Scores,
}

/// Means over every market time unit a model was scored on.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Means {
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
}

impl Means {
    /// The means over `days`, each day weighted by its units.
    #[must_use]
    pub fn of<'a>(days: impl IntoIterator<Item = &'a Scores>) -> Self {
        let (mut m, mut n) = (Self::default(), 0.0);
        for s in days {
            #[expect(clippy::cast_precision_loss, reason = "at most 100 units a day")]
            let w = s.cases as f64;
            if let Some(e) = s.median {
                m.mae += w * e.mae;
                m.rmse += w * e.rmse * e.rmse;
                m.bias += w * e.bias;
            }
            m.wis += w * s.wis.map_or(0.0, |x| x.score);
            if let Some(i) = s.intervals.first() {
                m.winkler80 += w * i.score;
                m.coverage80 += w * i.coverage;
            }
            n += w;
        }
        let n = f64::max(n, 1.0);
        Self {
            mae: m.mae / n,
            rmse: (m.rmse / n).sqrt(),
            bias: m.bias / n,
            wis: m.wis / n,
            winkler80: m.winkler80 / n,
            coverage80: m.coverage80 / n,
        }
    }
}

/// One model over the board's window.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// The model.
    pub model: String,
    /// Built-in (a baseline, the ridge or the ensemble) or submitted.
    pub builtin: bool,
    /// Its mean scores.
    pub means: Means,
    /// Σ|error| ÷ the reference's over the days both were scored, with its 95 % day bootstrap.
    pub rel_mae: Option<Estimate>,
    /// √(Σ error² ÷ the reference's) over the same days.
    pub rel_rmse: Option<Estimate>,
    /// Σ WIS ÷ the reference's over the same days.
    pub rel_wis: Option<Estimate>,
    /// Diebold–Mariano p-value of its daily MAE against the reference's.
    pub p_value: Option<f64>,
    /// Model confidence set p-value on daily MAE; only for a model scored on every day.
    pub mcs: Option<f64>,
    /// Mean gap between each decile's coverage and its level.
    pub calibration: Option<f64>,
    /// The Bradley–Terry rating on the Elo scale; `None` without a race.
    pub elo: Option<Rating>,
    /// Per-day scores, oldest first.
    pub scores: Vec<DayScore>,
}

impl Row {
    /// Whether it is among the models the days cannot tell from the best one (90 % set).
    #[must_use]
    pub fn best(&self) -> bool {
        self.mcs.is_some_and(|p| p >= BEST_SET)
    }
}

/// The board: every model scored over the last delivery days with published prices, best first.
#[derive(Debug, Clone, PartialEq)]
pub struct Board {
    /// The delivery days scored, oldest first.
    pub days: Vec<Date>,
    /// Rows by relative MAE; models without a scored day last.
    pub rows: Vec<Row>,
}

impl Board {
    /// The delivery days [`Board::compute`] would score: the last `window` with published prices
    /// at `now`, oldest first.
    #[must_use]
    pub fn days(series: &Series, now: OffsetDateTime, window: usize) -> Vec<Date> {
        days_with_prices(series, now, window)
            .iter()
            .map(BusinessDay::date)
            .collect()
    }

    /// Scores every one of `models` over the last `window` delivery days whose prices are known at
    /// `now`, each day with what the model knew at the cut-off.
    #[must_use]
    pub fn compute(
        series: &Series,
        rules: &RuleBook,
        now: OffsetDateTime,
        window: usize,
        models: &Models<'_>,
    ) -> Self {
        let names = models.names();
        let mut board = probcast::Board::new(CUTOFF).with_reference(REFERENCE.name());
        let mut scored: Vec<Vec<DayScore>> = vec![Vec::new(); names.len()];
        let days = days_with_prices(series, now, window);
        for d in &days {
            let (Ok((minutes, _)), Ok((gate, _))) =
                (rules.da_mtu(d.date()), rules.gate("da.gate", d.date()))
            else {
                continue;
            };
            let Some(day) = probcast_day(d, GRID_MINUTES) else {
                continue;
            };
            let at = gate - CUTOFF_BEFORE_GATE;
            let Some(known) = Known::at(&series.at(at), d, minutes) else {
                continue;
            };
            let observed = on_grid(&observed(series, now, d, minutes), minutes);
            // Every model is asked at the cut-off, so each forecast counts as received then.
            let Ok(received) = CUTOFF.issued_at(&day) else {
                continue;
            };
            for ((name, q), scored) in names.iter().zip(models.all(&known, at)).zip(&mut scored) {
                let Some(q) = q.and_then(|q| quantiles_on_grid(&q, minutes)) else {
                    continue;
                };
                if board
                    .add(SERIES, name, &day, received, &q, &observed)
                    .is_ok()
                    && let Some(scores) = board.get(SERIES, name, day.date())
                {
                    scored.push(DayScore {
                        day: d.date(),
                        scores: scores.clone(),
                    });
                }
            }
        }
        let [mae, rmse, wis] = [Metric::Mae, Metric::Rmse, Metric::Wis].map(|m| board.rank(m).ok());
        let mut rows: Vec<Row> = names
            .into_iter()
            .zip(scored)
            .map(|(model, scores)| {
                let r = mae.as_ref().and_then(|m| m.row(&model));
                Row {
                    builtin: Model::parse(&model).is_some() || model == ENSEMBLE,
                    means: Means::of(scores.iter().map(|s| &s.scores)),
                    rel_mae: r.and_then(|r| r.relative),
                    rel_rmse: rmse
                        .as_ref()
                        .and_then(|m| m.row(&model))
                        .and_then(|r| r.relative),
                    rel_wis: wis
                        .as_ref()
                        .and_then(|m| m.row(&model))
                        .and_then(|r| r.relative),
                    p_value: r.and_then(|r| r.p_value),
                    mcs: r.and_then(|r| r.mcs),
                    calibration: r.and_then(|r| r.calibration),
                    elo: r.and_then(|r| r.rating),
                    scores,
                    model,
                }
            })
            .collect();
        let key = |r: &Row| r.rel_mae.map_or(f64::INFINITY, |e| e.value);
        rows.sort_by(|a, b| {
            a.scores
                .is_empty()
                .cmp(&b.scores.is_empty())
                .then(key(a).total_cmp(&key(b)))
                .then(a.means.mae.total_cmp(&b.means.mae))
        });
        Self {
            days: days.iter().map(BusinessDay::date).collect(),
            rows,
        }
    }
}

/// Every day is scored on the quarter-hour grid, so one board spans the switch of the day-ahead
/// market from hours to quarter-hours (2025-10-01): probcast keeps one grid per series.
const GRID_MINUTES: u16 = 15;

/// `values` per unit of `minutes`, each repeated for the quarter-hours it covers. A repeated
/// value leaves every mean score (MAE, RMSE, WIS, coverage) exactly as it was per unit.
fn on_grid(values: &[f64], minutes: u16) -> Vec<f64> {
    let k = usize::from((minutes / GRID_MINUTES).max(1));
    values
        .iter()
        .flat_map(|v| std::iter::repeat_n(*v, k))
        .collect()
}

/// The forecast `q` per unit of `minutes`, on the quarter-hour grid as [`on_grid`] puts it.
fn quantiles_on_grid(q: &probcast::Quantiles, minutes: u16) -> Option<probcast::Quantiles> {
    if minutes == GRID_MINUTES {
        return Some(q.clone());
    }
    let k = usize::from((minutes / GRID_MINUTES).max(1));
    let rows = q.rows().flat_map(|r| std::iter::repeat_n(r, k));
    probcast::Quantiles::from_rows(q.levels().clone(), rows).ok()
}

/// The last `window` delivery days with published prices at `now`, oldest first.
fn days_with_prices(series: &Series, now: OffsetDateTime, window: usize) -> Vec<BusinessDay> {
    let known = series.at(now);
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
    days
}

/// The published price of each unit of `day`, NaN where there is none.
fn observed(series: &Series, now: OffsetDateTime, day: &BusinessDay, minutes: u16) -> Vec<f64> {
    let known = series.at(now);
    let step = Duration::minutes(i64::from(minutes));
    let mut out = Vec::new();
    let mut t = day.start();
    while t < day.end() {
        out.push(
            known
                .containing(t)
                .ok()
                .flatten()
                .and_then(|o| o.value.value().to_f64())
                .unwrap_or(f64::NAN),
        );
        t += step;
    }
    out
}
