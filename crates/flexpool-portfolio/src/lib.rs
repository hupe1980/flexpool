//! flexpool portfolio as code.
//!
//! A portfolio directory holds `portfolio.toml` (owners, pools, reserve groups, technical units,
//! explicit slices) and `assets.csv` (thousands of assets from a spreadsheet export). [`parse`]
//! turns their text into a validated, indexed [`Portfolio`] or returns every [`Problem`] with its
//! file, line and column. Market identifiers (MaLo, SR-ID, TR-ID) are checked with `rubo4e`.
//!
//! An optional `edge.toml` declares how real assets are reached ([`edge`]). A heat site (one CHP or
//! heat pump, a tank, a peak boiler and its demand file) is described in its own file ([`heat`]).
//!
//! No I/O: callers read the files and pass the text.

#![forbid(unsafe_code)]

pub mod demo;
pub mod edge;
pub mod heat;
mod model;
mod parse;
mod query;

pub use model::{
    Asset, AssetKind, FahrplanRoute, Owner, Pool, Portfolio, ReserveGroup, ReserveProduct, Slice,
    TechnicalUnit,
};
pub use parse::{ASSETS_FILE, PORTFOLIO_FILE, Problem, parse};
pub use query::{AssetDetail, MAX_LIMIT, MAX_QUERY, Page, PoolSummary, Query, QueryError, Summary};
