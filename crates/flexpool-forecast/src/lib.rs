//! Probabilistic day-ahead price forecasts, scored on EnergyBench's terms.
//!
//! A [`Forecast`] gives, for every market time unit of a delivery day, the nine deciles of the
//! price. Every model implements one trait, [`Forecaster`]: the built-in baselines (yesterday, last
//! week, their blend, each with intervals from the empirical deciles of its own errors over the
//! previous 28 days per local hour, split conformal; and the climatology of the same Berlin time),
//! submitted models ([`Submitted`]) and the median [`Ensemble`] of fixed members.
//!
//! Models read history only through a [`flexpool_sim::View`] fixed at the issue time, so a forecast
//! can never use what was not yet known. The [`Ladder`] runs EnergyBench's protocol offline: each
//! day forecast at the cut-off, thirty minutes before the day-ahead gate, scored with MAE, RMSE,
//! bias, the weighted interval score, the 80 % interval's Winkler score and coverage, relative to
//! `naive-week` as ratios of sums, and rated by Bradley–Terry on the Elo scale with a day bootstrap.
//!
//! `f64` is allowed here (forecasting); nothing becomes a market quantity.

mod model;
mod score;

pub use model::{
    ENSEMBLE, Ensemble, Forecast, Forecaster, HIGH80, Interval, LEVELS, LOW80, MEDIAN, Model,
    NoForecast, Submitted, WINDOW_DAYS, builtin, error_lag1, median_of, relative, same_local_time,
};
pub use score::{
    BOOTSTRAP, CUTOFF_BEFORE_GATE, DayScore, Elo, Ladder, LadderRow, PROTOCOL, REFERENCE,
    bradley_terry, pinball, score, winkler, wis,
};
