//! Probabilistic day-ahead price forecasts (feature 007).
//!
//! A [`Forecast`] gives, for every market time unit of a delivery day, the 10, 25, 50, 75 and 90 %
//! quantiles of the price. Built-in [`Model`]s are the seasonal baselines of electricity price
//! forecasting — yesterday, last week, and their blend — each with intervals from the empirical
//! quantiles of its own errors over the previous 28 days per local hour (split conformal).
//!
//! Models read history only through a [`flexpool_sim::View`] fixed at the issue time, so a forecast
//! can never use what was not yet known. [`score`] and [`Ladder`] measure forecasts with the pinball
//! loss, interval coverage and skill against the weekly naive; the ladder backtests each day as of
//! its own day-ahead gate (rolling origin).
//!
//! `f64` is allowed here (constitution IV: forecasting); nothing becomes a market quantity.

mod model;
mod score;

pub use model::{
    Forecast, Interval, LEVELS, Model, NoForecast, WINDOW_DAYS, builtin, error_lag1,
    same_local_time,
};
pub use score::{DayScore, Ladder, LadderRow, REFERENCE, pinball, score};
