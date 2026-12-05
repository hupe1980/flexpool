//! The telemetry API: pool live totals, one asset's telemetry, connections.
//!
//! In scenario mode the simulator answers as of the test clock — a pure function, never a value
//! from the future. Otherwise the read-only adapters fill the bounded live store (D29, D30).
//! Every route sits behind the API authentication of 004 (asset-edge/SR-005).

use std::sync::Arc;

use axum::extract::{Path as UrlPath, Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use flexpool_adapters::{ConnectionStatus, Hub, Protocol, State as LinkState};
use flexpool_core::{AssetId, BusinessDay};
use flexpool_portfolio::{Asset, Portfolio};
use flexpool_service::problem::{ClientError, ErrorCode};
use flexpool_telemetry::sim::Simulator;
use flexpool_telemetry::{
    AssetNow, PoolLive, Quality, QuarterAggregate, Reading, Recent, summarise,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use utoipa::{IntoParams, ToSchema};

use crate::sandbox::Sandbox;

/// Where telemetry comes from.
#[derive(Debug)]
pub enum Source {
    /// Scenario mode: the simulator on the test clock.
    Sandbox {
        /// The replay (for the clock).
        sandbox: Arc<Sandbox>,
        /// The scenario's simulator; the book adds dispatched schedules.
        simulator: std::sync::RwLock<Simulator>,
    },
    /// Real devices through the adapters.
    Live(Arc<Hub>),
}

/// Telemetry for one portfolio.
#[derive(Debug)]
pub struct Telemetry {
    portfolio: Arc<Portfolio>,
    source: Source,
}

impl Telemetry {
    /// Telemetry for `portfolio` from `source`.
    #[must_use]
    pub fn new(portfolio: Arc<Portfolio>, source: Source) -> Arc<Self> {
        Arc::new(Self { portfolio, source })
    }

    /// The default telemetry for a portfolio: the scenario's simulator with a sandbox, otherwise a
    /// live store without connections (every asset offline until an adapter delivers).
    #[must_use]
    pub fn for_parts(portfolio: Arc<Portfolio>, sandbox: Option<Arc<Sandbox>>) -> Arc<Self> {
        let source = match sandbox {
            Some(sandbox) => {
                let simulator = std::sync::RwLock::new(simulator_for(&sandbox.scenario()));
                Source::Sandbox { sandbox, simulator }
            }
            None => Source::Live(Hub::new(flexpool_adapters::store_for(
                &portfolio,
                &flexpool_portfolio::edge::Edge::default(),
            ))),
        };
        Self::new(portfolio, source)
    }

    /// Lets simulated batteries follow traded schedules; `false` with real devices, which
    /// flexpool never controls.
    pub fn dispatch(
        &self,
        schedules: Vec<(flexpool_core::AssetId, flexpool_telemetry::sim::Dispatch)>,
    ) -> bool {
        match &self.source {
            Source::Sandbox { simulator, .. } => {
                let mut sim = simulator
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                for (asset, d) in schedules {
                    sim.dispatch(asset, d);
                }
                true
            }
            Source::Live(_) => false,
        }
    }

    /// Adds the real-time core's delivered reserve to simulated batteries (035-afrr-energy/FR-005):
    /// `(asset, quarter start, kW)`. `false` with real devices, whose telemetry carries it already.
    pub fn activate(&self, activations: Vec<(flexpool_core::AssetId, i64, f64)>) -> bool {
        match &self.source {
            Source::Sandbox { simulator, .. } => {
                let mut sim = simulator
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                for (asset, start, kw) in activations {
                    sim.activate(asset, start, kw);
                }
                true
            }
            Source::Live(_) => false,
        }
    }

    /// The portfolio.
    #[must_use]
    pub fn portfolio(&self) -> &Arc<Portfolio> {
        &self.portfolio
    }

    /// Now: the test clock in scenario mode, the wall clock otherwise (Unix seconds).
    #[must_use]
    pub fn now(&self) -> i64 {
        match &self.source {
            Source::Sandbox { sandbox, .. } => sandbox.now(),
            Source::Live(_) => flexpool_adapters::unix_now(),
        }
    }

    /// One asset as of `now`.
    #[must_use]
    pub fn asset_now(&self, asset: &Asset, now: i64) -> AssetNow {
        match &self.source {
            Source::Sandbox { simulator, .. } => read(simulator).now(asset, now),
            Source::Live(hub) => hub
                .read(|s| s.now(&asset.id, now))
                .unwrap_or(AssetNow::offline(None)),
        }
    }

    pub(crate) fn quarters(
        &self,
        asset: &Asset,
        from: i64,
        to: i64,
        now: i64,
    ) -> Vec<QuarterAggregate> {
        match &self.source {
            Source::Sandbox { simulator, .. } => read(simulator).quarters(asset, from, to, now),
            Source::Live(hub) => hub.read(|s| s.quarters(&asset.id, from, to, now)),
        }
    }

    fn recent(&self, asset: &Asset, now: i64) -> Vec<Recent> {
        match &self.source {
            Source::Sandbox { simulator, .. } => read(simulator).recent(asset, now),
            Source::Live(hub) => hub.read(|s| s.recent(&asset.id, now)),
        }
    }

    /// How long a value of `asset` stays current, seconds.
    #[must_use]
    pub fn stale_limit(&self, asset: &Asset) -> i64 {
        match &self.source {
            Source::Sandbox { .. } => flexpool_telemetry::sim::STALE_SECS,
            Source::Live(hub) => hub.read(|s| s.limit(&asset.id)).unwrap_or(10),
        }
    }

    /// The assets that can raise alarms: all in the sandbox (the simulator serves every asset),
    /// only those a connection serves in live mode.
    #[must_use]
    pub fn monitored(&self) -> Option<std::collections::HashSet<flexpool_core::AssetId>> {
        match &self.source {
            Source::Sandbox { .. } => None,
            Source::Live(hub) => Some(
                hub.connections()
                    .into_iter()
                    .flat_map(|c| c.assets)
                    .collect(),
            ),
        }
    }

    /// The simulator's seed and faults: what a PQ rehearsal answers from (032). `None` outside
    /// the sandbox: a real operating test is run with the TSO, never from here.
    #[must_use]
    pub fn rehearsal_inputs(&self) -> Option<(u64, Vec<flexpool_telemetry::sim::Fault>)> {
        match &self.source {
            Source::Sandbox { simulator, .. } => {
                let s = read(simulator);
                Some((s.seed(), s.faults().to_vec()))
            }
            Source::Live(_) => None,
        }
    }

    /// Whether this is scenario mode.
    #[must_use]
    pub fn sandbox(&self) -> bool {
        matches!(self.source, Source::Sandbox { .. })
    }

    /// Every connection as of `now`.
    #[must_use]
    pub fn connections(&self, now: i64) -> Vec<ConnectionStatus> {
        match &self.source {
            Source::Sandbox { simulator, sandbox } => vec![ConnectionStatus {
                id: "simulator".into(),
                protocol: Protocol::Simulator,
                address: "sandbox".into(),
                assets: Vec::new(),
                state: LinkState::Connected,
                since: sandbox.scenario().start.unix_timestamp(),
                last_message: Some(now - now.rem_euclid(60)),
                values: 0,
                undeclared: 0,
                attempts: 1,
                error_count: read(simulator)
                    .faults()
                    .iter()
                    .filter(|f| f.from <= now)
                    .count() as u64,
                errors: read(simulator)
                    .faults()
                    .iter()
                    .enumerate()
                    .filter(|(_, f)| f.from <= now)
                    .map(|(i, f)| flexpool_adapters::ErrorEntry {
                        seq: i as u64 + 1,
                        at: f.from,
                        message: format!(
                            "scenario fault: {} {} until {}",
                            f.asset,
                            match f.kind {
                                flexpool_telemetry::sim::FaultKind::Offline => "offline",
                                flexpool_telemetry::sim::FaultKind::Stuck => "stuck",
                                flexpool_telemetry::sim::FaultKind::Tripped => "tripped",
                            },
                            OffsetDateTime::from_unix_timestamp(f.to)
                                .map(flexpool_sim::replay::berlin)
                                .unwrap_or_default()
                        ),
                    })
                    .collect(),
            }],
            Source::Live(hub) => hub.connections(),
        }
    }
}

fn read(s: &std::sync::RwLock<Simulator>) -> std::sync::RwLockReadGuard<'_, Simulator> {
    s.read().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The simulator for a scenario: its market seed (or a hash of its name) and its faults.
#[must_use]
pub fn simulator_for(scenario: &flexpool_sim::Scenario) -> Simulator {
    let seed = match &scenario.market {
        flexpool_sim::scenario::MarketSource::Synthetic { seed, .. } => *seed,
        flexpool_sim::scenario::MarketSource::File { .. } => {
            scenario.name.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
            })
        }
    };
    Simulator::new(seed, scenario.faults.clone())
}

/// A scenario's faults that name an asset the portfolio does not hold.
pub use flexpool_files::fault_problems;

fn time_text(t: i64) -> String {
    OffsetDateTime::from_unix_timestamp(t)
        .ok()
        .and_then(|t| t.format(&Rfc3339).ok())
        .unwrap_or_default()
}

/// A pool's (or the portfolio's) live totals.
#[derive(Debug, Serialize, ToSchema)]
pub struct PoolLiveView {
    /// Pool id; absent for the portfolio total.
    pub id: Option<String>,
    /// Pool name; absent for the portfolio total.
    pub name: Option<String>,
    /// Feed-in, kW (generator convention: positive power).
    pub feed_in_kw: f64,
    /// Consumption, kW (as a positive number).
    pub consumption_kw: f64,
    /// Feed-in minus consumption, kW.
    pub net_kw: f64,
    /// Energy stored in batteries with a good state of charge, kWh.
    pub stored_kwh: f64,
    /// Assets in the pool.
    pub assets: usize,
    /// Assets whose values are in the totals (quality good).
    pub included: usize,
    /// Assets by quality.
    pub by_quality: QualityCountsView,
}

/// Assets by quality.
#[derive(Debug, Serialize, ToSchema)]
pub struct QualityCountsView {
    /// Fresh and plausible.
    pub good: usize,
    /// Too old or questionable.
    pub stale: usize,
    /// Implausible or marked invalid.
    pub invalid: usize,
    /// Without connection or value.
    pub offline: usize,
}

impl PoolLiveView {
    fn from(id: Option<String>, name: Option<String>, p: PoolLive) -> Self {
        Self {
            id,
            name,
            feed_in_kw: round(p.feed_in_kw),
            consumption_kw: round(p.consumption_kw),
            net_kw: round(p.net_kw),
            stored_kwh: round(p.stored_kwh),
            assets: p.assets,
            included: p.included,
            by_quality: QualityCountsView {
                good: p.by_quality.good,
                stale: p.by_quality.stale,
                invalid: p.by_quality.invalid,
                offline: p.by_quality.offline,
            },
        }
    }
}

/// Measurements to watts (three decimals of kW): enough for any display, no float noise.
fn round(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// `GET /api/v1/telemetry`.
#[derive(Debug, Serialize, ToSchema)]
pub struct TelemetryView {
    /// As of (RFC 3339): the test clock in scenario mode.
    pub at: String,
    /// Per pool.
    pub pools: Vec<PoolLiveView>,
    /// The whole portfolio.
    pub total: PoolLiveView,
}

/// One value now.
#[derive(Debug, Serialize, ToSchema)]
pub struct ValueView {
    /// kW (power, feed-in positive) or % (state of charge).
    pub value: f64,
    /// Source time (RFC 3339).
    pub at: String,
    /// `good`, `stale`, `invalid` or `offline`.
    pub quality: String,
    /// Seconds since the source time.
    pub age_secs: i64,
}

impl ValueView {
    fn from(r: Reading, now: i64) -> Self {
        Self {
            value: round(r.value),
            at: time_text(r.at),
            quality: r.quality.as_str().into(),
            age_secs: (now - r.at).max(0),
        }
    }
}

/// Latest values.
#[derive(Debug, Serialize, ToSchema)]
pub struct LatestView {
    /// Power now.
    pub power: Option<ValueView>,
    /// State of charge now (batteries).
    pub soc: Option<ValueView>,
}

/// One quarter hour.
#[derive(Debug, Serialize, ToSchema)]
pub struct QuarterView {
    /// Start (RFC 3339).
    pub start: String,
    /// Time-weighted mean of good power values, kW.
    pub mean_power_kw: Option<f64>,
    /// Last good state of charge, %.
    pub last_soc: Option<f64>,
    /// Share of the quarter covered by good values, 0–1.
    pub good_share: f64,
}

/// One recent instant.
#[derive(Debug, Serialize, ToSchema)]
pub struct RecentView {
    /// Source time (RFC 3339).
    pub at: String,
    /// Power, kW.
    pub power_kw: Option<f64>,
    /// State of charge, %.
    pub soc: Option<f64>,
}

/// `GET /api/v1/assets/{id}/telemetry`.
#[derive(Debug, Serialize, ToSchema)]
pub struct AssetTelemetryView {
    /// As of (RFC 3339).
    pub at: String,
    /// The business day of `quarters` (YYYY-MM-DD).
    pub day: String,
    /// Its start (RFC 3339): local midnight.
    pub day_start: String,
    /// Its end (RFC 3339): 92, 96 or 100 quarters later.
    pub day_end: String,
    /// The asset's quality now.
    pub quality: String,
    /// Since when it has had no connection (RFC 3339).
    pub offline_since: Option<String>,
    /// Latest values.
    pub latest: LatestView,
    /// Quarter hours of the day up to now.
    pub quarters: Vec<QuarterView>,
    /// The last 15 minutes.
    pub recent: Vec<RecentView>,
}

/// One remembered error.
#[derive(Debug, Serialize, ToSchema)]
pub struct ErrorView {
    /// Sequence number within the connection.
    pub seq: u64,
    /// When (RFC 3339).
    pub at: String,
    /// What happened.
    pub message: String,
}

/// One connection.
#[derive(Debug, Serialize, ToSchema)]
pub struct ConnectionView {
    /// Id from the edge file (`simulator` in the sandbox).
    pub id: String,
    /// `sunspec`, `iec104` or `simulator`.
    pub protocol: String,
    /// Address as declared.
    pub address: String,
    /// Assets served.
    pub assets: Vec<String>,
    /// `connecting`, `connected` or `down`.
    pub state: String,
    /// Since when (RFC 3339).
    pub since: String,
    /// Last value received (RFC 3339).
    pub last_message: Option<String>,
    /// Seconds since the last value.
    pub last_message_age_secs: Option<i64>,
    /// Values delivered.
    pub values: u64,
    /// Values for undeclared addresses, dropped.
    pub undeclared: u64,
    /// Connection attempts.
    pub attempts: u64,
    /// The last errors, newest first.
    pub errors: Vec<ErrorView>,
}

/// `GET /api/v1/connections`.
#[derive(Debug, Serialize, ToSchema)]
pub struct ConnectionsView {
    /// As of (RFC 3339).
    pub at: String,
    /// Every connection.
    pub connections: Vec<ConnectionView>,
}

fn kind_text<T: Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// Live totals per pool and for the portfolio.
#[utoipa::path(get, path = "/api/v1/telemetry", tag = "telemetry",
    responses((status = 200, description = "Live totals: only good values count, and every total says how many assets it includes", body = TelemetryView),
              (status = 404, description = "No portfolio configured", body = crate::ProblemSchema)),
    extensions(("x-mcp" = json!({"tool": "get_live_totals", "level": "read"}))))]
async fn summary(State(t): State<Arc<Telemetry>>) -> Json<TelemetryView> {
    let now = t.now();
    let p = &t.portfolio;
    let states: Vec<(&Asset, AssetNow)> = p.assets().map(|a| (a, t.asset_now(a, now))).collect();
    let pools = p
        .pools()
        .map(|pool| {
            let live = summarise(
                states
                    .iter()
                    .filter(|(a, _)| p.pool_of(a) == Some(&pool.id))
                    .map(|(a, n)| (n, flexpool_telemetry::energy_kwh(a))),
            );
            PoolLiveView::from(Some(pool.id.to_string()), Some(pool.name.clone()), live)
        })
        .collect();
    let total = summarise(
        states
            .iter()
            .map(|(a, n)| (n, flexpool_telemetry::energy_kwh(a))),
    );
    Json(TelemetryView {
        at: time_text(now),
        pools,
        total: PoolLiveView::from(None, None, total),
    })
}

/// The business day to show.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DayParams {
    /// Business day `YYYY-MM-DD`; default: the day of now.
    pub day: Option<String>,
}

/// One asset: latest values, the quarter hours of a day up to now, the last 15 minutes.
#[utoipa::path(get, path = "/api/v1/assets/{id}/telemetry", tag = "telemetry",
    params(("id" = String, Path, description = "Asset id"), DayParams),
    responses((status = 200, description = "Telemetry as of now; never a value after now", body = AssetTelemetryView),
              (status = 400, description = "Invalid day", body = crate::ProblemSchema),
              (status = 404, description = "No such asset", body = crate::ProblemSchema)))]
async fn asset(
    State(t): State<Arc<Telemetry>>,
    UrlPath(id): UrlPath<String>,
    Query(q): Query<DayParams>,
) -> Response {
    let Some(asset) = AssetId::parse(id.clone())
        .ok()
        .and_then(|id| t.portfolio.asset(&id))
    else {
        return ClientError::new(
            ErrorCode::NotFound,
            format!("no asset {id:?} in the portfolio"),
        )
        .into_response();
    };
    let now = t.now();
    let day = match q.day.as_deref() {
        None => OffsetDateTime::from_unix_timestamp(now)
            .ok()
            .and_then(|i| BusinessDay::containing(i).ok()),
        Some(text) => {
            let fmt = time::macros::format_description!("[year]-[month]-[day]");
            time::Date::parse(text, fmt)
                .ok()
                .and_then(|d| BusinessDay::new(d).ok())
        }
    };
    let Some(day) = day else {
        return ClientError::new(
            ErrorCode::InvalidRequest,
            "day must be a date like 2025-10-02 within the calendar",
        )
        .into_response();
    };
    let state = t.asset_now(asset, now);
    let quarters = t
        .quarters(
            asset,
            day.start().unix_timestamp(),
            day.end().unix_timestamp(),
            now,
        )
        .into_iter()
        .map(|q| QuarterView {
            start: time_text(q.start),
            mean_power_kw: q.mean_power_kw.map(round),
            last_soc: q.last_soc.map(round),
            good_share: round(q.good_share),
        })
        .collect();
    let recent = t
        .recent(asset, now)
        .into_iter()
        .map(|r| RecentView {
            at: time_text(r.at),
            power_kw: r.power_kw.map(round),
            soc: r.soc.map(round),
        })
        .collect();
    Json(AssetTelemetryView {
        at: time_text(now),
        day: day.date().to_string(),
        day_start: time_text(day.start().unix_timestamp()),
        day_end: time_text(day.end().unix_timestamp()),
        quality: state.quality.as_str().into(),
        offline_since: state.offline_since.map(time_text),
        latest: LatestView {
            power: state.power.map(|r| ValueView::from(r, now)),
            soc: state.soc.map(|r| ValueView::from(r, now)),
        },
        quarters,
        recent,
    })
    .into_response()
}

/// Every connection with its state, last message and last errors.
#[utoipa::path(get, path = "/api/v1/connections", tag = "telemetry",
    responses((status = 200, description = "Connections; in the sandbox the simulator", body = ConnectionsView),
              (status = 404, description = "No portfolio configured", body = crate::ProblemSchema)))]
async fn connections(State(t): State<Arc<Telemetry>>) -> Json<ConnectionsView> {
    let now = t.now();
    let connections = t
        .connections(now)
        .into_iter()
        .map(|c| ConnectionView {
            protocol: kind_text(&c.protocol),
            state: kind_text(&c.state),
            since: time_text(c.since),
            last_message: c.last_message.map(time_text),
            last_message_age_secs: c.last_message.map(|m| (now - m).max(0)),
            errors: c
                .errors
                .iter()
                .rev()
                .map(|e| ErrorView {
                    seq: e.seq,
                    at: time_text(e.at),
                    message: e.message.clone(),
                })
                .collect(),
            assets: c.assets.iter().map(ToString::to_string).collect(),
            id: c.id,
            address: c.address,
            values: c.values,
            undeclared: c.undeclared,
            attempts: c.attempts,
        })
        .collect();
    Json(ConnectionsView {
        at: time_text(now),
        connections,
    })
}

/// The current quality of an asset, for the asset list's `quality` filter and column.
#[must_use]
pub fn quality_of(t: &Telemetry, asset: &Asset, now: i64) -> Quality {
    t.asset_now(asset, now).quality
}

/// The routes; without a portfolio they answer how to configure one (from the portfolio module).
pub fn routes(telemetry: Option<Arc<Telemetry>>) -> Router {
    match telemetry {
        Some(t) => Router::new()
            .route("/api/v1/telemetry", get(summary))
            .route("/api/v1/assets/{id}/telemetry", get(asset))
            .route("/api/v1/connections", get(connections))
            .with_state(t),
        None => Router::new()
            .route("/api/v1/telemetry", get(crate::portfolio::not_configured))
            .route(
                "/api/v1/assets/{id}/telemetry",
                get(crate::portfolio::not_configured),
            )
            .route("/api/v1/connections", get(crate::portfolio::not_configured)),
    }
}

#[derive(utoipa::OpenApi)]
#[openapi(paths(summary, asset, connections), components(schemas(TelemetryView, PoolLiveView, QualityCountsView, AssetTelemetryView, LatestView, ValueView, QuarterView, RecentView, ConnectionsView, ConnectionView, ErrorView)),
    tags((name = "telemetry", description = "Live telemetry: power (feed-in positive) and state of charge with quality, per asset and per pool; connection health. Remote clients need a bearer token.")))]
pub(crate) struct TelemetryDoc;
