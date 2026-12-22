//! Probabilistic day-ahead price forecasts, scored on EnergyBench's terms.
//!
//! The statistics are [`probcast`]'s: its [`Forecaster`] trait, its baselines, conformal intervals,
//! median ensemble, scores and model comparison. This crate holds what is specific to prices:
//!
//! - [`Models`]: the built-in models, submissions chosen by the instant they were issued, and the
//!   median ensemble of both, each forecasting from a bitemporal [`flexpool_sim::View`], so a
//!   forecast can never use what was not yet known;
//! - [`Ridge`]: a small linear model that needs 28 days of prices and nothing else, and
//!   [`RidgeWeather`], the same with the day-ahead load, wind and solar forecasts;
//! - [`auction`]: an intraday auction's prices, from the latest auction with results;
//! - [`Board`]: every model forecast thirty minutes before the day-ahead gate, scored once prices are
//!   published, and compared with intervals and tests that say which differences are real.
//!
//! `f64` is allowed here (forecasting); nothing becomes a market quantity.

mod board;
mod intraday;
mod model;
mod ridge;

pub use board::{BEST_SET, Board, CUTOFF_BEFORE_GATE, DayScore, Means, PROTOCOL, REFERENCE, Row};
pub use intraday::{AuctionForecast, auction};
pub use model::{
    DEFAULT_MODEL, ENSEMBLE, Forecast, HIGH80, Interval, LEVELS, LOW80, MEDIAN, Model, Models,
    NoForecast, WINDOW_DAYS, error_lag1, submitted,
};
pub use probcast::{self, Forecaster};
pub use ridge::{DRIVERS, RIDGE, RIDGE_DAYS, RIDGE_WEATHER, Ridge, RidgeWeather};
