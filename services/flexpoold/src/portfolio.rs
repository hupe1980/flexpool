//! The portfolio API (spec 004): summary, paged asset list, asset detail.
//!
//! The portfolio is read from `portfolio.dir` at start (files ≤ 64 MiB) and never changes while
//! the daemon runs; a change is a reviewed file change and a restart (D28).

use std::path::Path;
use std::sync::Arc;

use axum::extract::{Path as UrlPath, Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use flexpool_core::AssetId;
use flexpool_portfolio::edge::{EDGE_FILE, Edge, parse_edge};
use flexpool_portfolio::{ASSETS_FILE, PORTFOLIO_FILE, Portfolio, QueryError};
use flexpool_telemetry::Quality;

use crate::telemetry::Telemetry;
use flexpool_service::problem::{ClientError, ErrorCode};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

/// Largest portfolio file read.
pub const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

fn read(dir: &Path, name: &str, required: bool) -> Result<String, String> {
    let path = dir.join(name);
    match std::fs::metadata(&path) {
        Err(_) if !required => Ok(String::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
        Ok(m) if m.len() > MAX_FILE_BYTES => Err(format!(
            "{} is larger than {MAX_FILE_BYTES} bytes",
            path.display()
        )),
        Ok(_) => crate::read_capped_utf8(&path, MAX_FILE_BYTES),
    }
}

/// Reads and validates the portfolio in `dir` and its optional edge file, returning every problem.
///
/// # Errors
/// Every problem as a sentence with file and line.
pub fn load(dir: &Path) -> Result<(Portfolio, Edge), Vec<String>> {
    let toml = read(dir, PORTFOLIO_FILE, true).map_err(|e| vec![e])?;
    let csv = read(dir, ASSETS_FILE, false).map_err(|e| vec![e])?;
    let edge = read(dir, EDGE_FILE, false).map_err(|e| vec![e])?;
    let portfolio = flexpool_portfolio::parse(&toml, &csv)
        .map_err(|ps| ps.iter().map(ToString::to_string).collect::<Vec<_>>())?;
    let edge = parse_edge(&edge, &portfolio)
        .map_err(|ps| ps.iter().map(ToString::to_string).collect::<Vec<_>>())?;
    Ok((portfolio, edge))
}

/// One asset row of the list.
#[derive(Debug, Serialize, ToSchema)]
pub struct AssetRow {
    /// Id.
    pub id: String,
    /// `battery`, `pv`, `wind`, `load`, `chp`, `ev-charger` or `heat-pump`.
    pub kind: String,
    /// Technical unit.
    pub technical_unit: String,
    /// Pool.
    pub pool: String,
    /// Owner.
    pub owner: String,
    /// Rated power in kW (decimal string).
    pub rated_kw: String,
    /// Usable energy in kWh (batteries; decimal string).
    pub energy_kwh: Option<String>,
    /// MaLo.
    pub malo: Option<String>,
    /// SR-ID.
    pub sr_id: Option<String>,
    /// TR-ID.
    pub tr_id: Option<String>,
    /// Live quality now: `good`, `stale`, `invalid` or `offline` (asset lists only).
    pub quality: Option<String>,
}

/// A reserve group in a pool.
#[derive(Debug, Serialize, ToSchema)]
pub struct ReserveGroupView {
    /// Id.
    pub id: String,
    /// Name.
    pub name: String,
    /// Technical units in it.
    pub technical_units: usize,
}

/// A pool with its aggregates.
#[derive(Debug, Serialize, ToSchema)]
pub struct PoolView {
    /// Id.
    pub id: String,
    /// Name.
    pub name: String,
    /// Assets in the pool.
    pub assets: usize,
    /// Σ rated power in kW (decimal string).
    pub rated_kw: String,
    /// Σ battery energy in kWh (decimal string).
    pub energy_kwh: String,
    /// Assets per kind.
    pub kinds: std::collections::BTreeMap<String, usize>,
    /// Technical units in the pool.
    pub technical_units: usize,
    /// Reserve groups in the pool.
    pub reserve_groups: Vec<ReserveGroupView>,
}

/// `GET /api/v1/portfolio`.
#[derive(Debug, Serialize, ToSchema)]
pub struct PortfolioView {
    /// Pools.
    pub pools: Vec<PoolView>,
    /// Owners.
    pub owners: usize,
    /// Assets.
    pub assets: usize,
    /// Σ rated power in kW (decimal string).
    pub rated_kw: String,
    /// Σ battery energy in kWh (decimal string).
    pub energy_kwh: String,
}

/// A named reference (pool, reserve group, technical unit, owner).
#[derive(Debug, Serialize, ToSchema)]
pub struct Named {
    /// Id.
    pub id: String,
    /// Name.
    pub name: String,
}

/// One slice of an asset.
#[derive(Debug, Serialize, ToSchema)]
pub struct SliceView {
    /// Id.
    pub id: String,
    /// Owner.
    pub owner: Named,
    /// Share of rated power (decimal string, 0–1).
    pub power_share: String,
    /// Share of energy (decimal string, 0–1).
    pub energy_share: String,
    /// Implied: one slice, 100 %, the asset's owner.
    pub implicit: bool,
}

/// `GET /api/v1/assets/{id}`.
#[derive(Debug, Serialize, ToSchema)]
pub struct AssetDetailView {
    /// The asset.
    pub asset: AssetRow,
    /// Its technical unit.
    pub technical_unit: Named,
    /// TR-ID of the technical unit.
    pub technical_unit_tr_id: Option<String>,
    /// Its reserve group, if prequalified into one.
    pub reserve_group: Option<Named>,
    /// Its pool.
    pub pool: Named,
    /// Its owner.
    pub owner: Named,
    /// Its slices.
    pub slices: Vec<SliceView>,
}

/// A page of assets.
#[derive(Debug, Serialize, ToSchema)]
pub struct AssetPage {
    /// The assets, sorted by id.
    pub items: Vec<AssetRow>,
    /// Cursor for the next page (`after`), if any.
    pub next: Option<String>,
}

/// Asset list query.
#[derive(Debug, Deserialize, IntoParams)]
pub struct AssetQuery {
    /// Only this pool.
    pub pool: Option<String>,
    /// Only this kind.
    pub kind: Option<String>,
    /// Search text over id, MaLo, SR-ID and TR-ID (≤ 64 characters).
    pub q: Option<String>,
    /// Cursor: start after this asset id.
    pub after: Option<String>,
    /// Page size, 1–500 (default 100).
    pub limit: Option<usize>,
    /// Only assets whose live quality is `good`, `stale`, `invalid` or `offline`.
    pub quality: Option<String>,
}

fn row(p: &Portfolio, a: &flexpool_portfolio::Asset) -> AssetRow {
    AssetRow {
        id: a.id.to_string(),
        kind: a.kind.as_str().to_owned(),
        technical_unit: a.technical_unit.to_string(),
        pool: p.pool_of(a).map(ToString::to_string).unwrap_or_default(),
        owner: a.owner.to_string(),
        rated_kw: a.rated_kw.value().to_string(),
        energy_kwh: a.energy_kwh.map(|e| e.value().to_string()),
        malo: a.malo.clone(),
        sr_id: a.sr_id.clone(),
        tr_id: a.tr_id.clone(),
        quality: None,
    }
}

/// Portfolio summary: pools with counts and capacity.
#[utoipa::path(get, path = "/api/v1/portfolio", tag = "portfolio",
    responses((status = 200, description = "Pools, counts and capacity sums", body = PortfolioView),
              (status = 401, description = "Remote request without a valid token", body = crate::ProblemSchema)))]
async fn summary(State(t): State<Arc<Telemetry>>) -> Json<PortfolioView> {
    let p = t.portfolio();
    let s = p.summary();
    Json(PortfolioView {
        pools: s
            .pools
            .into_iter()
            .map(|pool| PoolView {
                id: pool.id.to_string(),
                name: pool.name,
                assets: pool.assets,
                rated_kw: pool.rated_kw.value().to_string(),
                energy_kwh: pool.energy_kwh.value().to_string(),
                kinds: pool
                    .kinds
                    .into_iter()
                    .map(|(k, n)| (k.to_owned(), n))
                    .collect(),
                technical_units: pool.technical_units,
                reserve_groups: pool
                    .reserve_groups
                    .into_iter()
                    .map(|rg| ReserveGroupView {
                        id: rg.id,
                        name: rg.name,
                        technical_units: rg.technical_units,
                    })
                    .collect(),
            })
            .collect(),
        owners: s.owners,
        assets: s.assets,
        rated_kw: s.rated_kw.value().to_string(),
        energy_kwh: s.energy_kwh.value().to_string(),
    })
}

/// Assets, filtered and paged.
#[utoipa::path(get, path = "/api/v1/assets", tag = "portfolio", params(AssetQuery),
    responses((status = 200, description = "A page of assets", body = AssetPage),
              (status = 400, description = "Limit or search text out of range", body = crate::ProblemSchema)))]
async fn assets(State(t): State<Arc<Telemetry>>, Query(q): Query<AssetQuery>) -> Response {
    let p = t.portfolio();
    let wanted = match q.quality.as_deref().filter(|s| !s.is_empty()) {
        None => None,
        Some(text) => match Quality::parse(text) {
            Some(quality) => Some(quality),
            None => {
                return ClientError::new(
                    ErrorCode::InvalidRequest,
                    format!("quality {text:?} must be good, stale, invalid or offline"),
                )
                .into_response();
            }
        },
    };
    let now = t.now();
    let query = flexpool_portfolio::Query {
        pool: q.pool,
        kind: q.kind,
        q: q.q,
        after: q.after,
        limit: q.limit,
    };
    // Each asset's quality is decided once per request, so a row never disagrees with the filter.
    let seen = std::cell::RefCell::new(std::collections::HashMap::new());
    let quality = |a: &flexpool_portfolio::Asset| {
        *seen
            .borrow_mut()
            .entry(a.id.clone())
            .or_insert_with(|| crate::telemetry::quality_of(&t, a, now))
    };
    let page = p.query_where(&query, |a| wanted.is_none_or(|w| quality(a) == w));
    match page {
        Ok(page) => Json(AssetPage {
            items: page
                .items
                .iter()
                .map(|a| AssetRow {
                    quality: Some(quality(a).as_str().to_owned()),
                    ..row(p, a)
                })
                .collect(),
            next: page.next.map(|n| n.to_string()),
        })
        .into_response(),
        Err(e @ (QueryError::Limit | QueryError::Text | QueryError::Kind(_))) => {
            ClientError::new(ErrorCode::InvalidRequest, e.to_string()).into_response()
        }
    }
}

/// One asset with its path, owner and slices.
#[utoipa::path(get, path = "/api/v1/assets/{id}", tag = "portfolio",
    params(("id" = String, Path, description = "Asset id")),
    responses((status = 200, description = "Asset, technical unit, reserve group, pool, owner and slices", body = AssetDetailView),
              (status = 404, description = "No such asset", body = crate::ProblemSchema)))]
async fn asset(State(t): State<Arc<Telemetry>>, UrlPath(id): UrlPath<String>) -> Response {
    let p = t.portfolio();
    match AssetId::parse(id.clone()).ok().and_then(|id| p.detail(&id)) {
        Some(d) => Json(AssetDetailView {
            asset: row(p, d.asset),
            technical_unit: Named {
                id: d.technical_unit.id.to_string(),
                name: d.technical_unit.name.clone(),
            },
            technical_unit_tr_id: d.technical_unit.tr_id.clone(),
            reserve_group: d.reserve_group.map(|rg| Named {
                id: rg.id.to_string(),
                name: rg.name.clone(),
            }),
            pool: Named {
                id: d.pool.id.to_string(),
                name: d.pool.name.clone(),
            },
            owner: Named {
                id: d.owner.id.to_string(),
                name: d.owner.name.clone(),
            },
            slices: d
                .slices
                .iter()
                .map(|s| SliceView {
                    id: s.id.to_string(),
                    owner: Named {
                        id: s.owner.to_string(),
                        name: p
                            .owner(&s.owner)
                            .map(|o| o.name.clone())
                            .unwrap_or_default(),
                    },
                    power_share: s.power_share.to_string(),
                    energy_share: s.energy_share.to_string(),
                    implicit: s.implicit,
                })
                .collect(),
        })
        .into_response(),
        None => ClientError::new(
            ErrorCode::NotFound,
            format!("no asset {id:?} in the portfolio"),
        )
        .into_response(),
    }
}

/// Without a portfolio, the endpoints say how to configure one.
pub(crate) async fn not_configured() -> Response {
    ClientError::new(
        ErrorCode::NotFound,
        "no portfolio is configured: set portfolio.dir (see /portfolio/ in the docs)",
    )
    .into_response()
}

/// The portfolio routes.
pub fn routes(telemetry: Option<Arc<Telemetry>>) -> Router {
    match telemetry {
        Some(p) => Router::new()
            .route("/api/v1/portfolio", get(summary))
            .route("/api/v1/assets", get(assets))
            .route("/api/v1/assets/{id}", get(asset))
            .with_state(p),
        None => Router::new()
            .route("/api/v1/portfolio", get(not_configured))
            .route("/api/v1/assets", get(not_configured))
            .route("/api/v1/assets/{id}", get(not_configured)),
    }
}

#[derive(utoipa::OpenApi)]
#[openapi(paths(summary, assets, asset), components(schemas(AssetRow, AssetPage, PortfolioView, PoolView, ReserveGroupView, AssetDetailView, Named, SliceView)),
    tags((name = "portfolio", description = "The BSP's portfolio: pools, reserve groups, technical units, assets and slices. Remote clients need a bearer token.")))]
pub(crate) struct PortfolioDoc;
