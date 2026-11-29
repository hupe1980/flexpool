//! flexpoold — the planning-plane daemon.
//!
//! In this release it serves its health and its API description; every later feature adds its
//! routes here. [`router`] is the whole public HTTP surface, [`openapi`] describes it, and
//! [`commands`] holds the operations both binaries (`flexpoold`, `flexpool`) expose.

#![forbid(unsafe_code)]

pub mod alarms;
pub mod book;
pub mod cli;
pub mod commands;
pub mod desk;
pub mod events;
pub mod forecast;
pub mod pager;
pub mod plan;
pub mod portfolio;
pub mod sandbox;
pub mod telemetry;

use axum::Json;
use axum::Router;
use axum::routing::get;
use std::sync::Arc;

use flexpool_service::config::{
    ConfigProblem, Kind, Resolved, SERVICE_SCHEMA, ServiceConfig, Setting, Source,
};
use flexpool_service::http::harden;
use serde::Serialize;
use utoipa::{OpenApi, ToSchema};

/// The service name reported by `/healthz`.
pub const SERVICE: &str = "flexpoold";

/// The daemon version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// `GET /healthz`.
#[derive(Debug, Serialize, ToSchema)]
pub struct Health {
    /// Always `ok` when the daemon answers.
    #[schema(example = "ok")]
    pub status: &'static str,
    /// Daemon version.
    #[schema(example = "0.1.0")]
    pub version: &'static str,
    /// Service name.
    #[schema(example = "flexpoold")]
    pub service: &'static str,
}

/// An RFC 9457 problem document (every error response).
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = Problem)]
pub struct ProblemSchema {
    /// URI of the documentation page for this code.
    #[serde(rename = "type")]
    #[schema(example = "https://hupe1980.github.io/flexpool/problems/not-found/")]
    pub kind: String,
    /// Short title.
    pub title: String,
    /// HTTP status.
    pub status: u16,
    /// Stable code.
    #[schema(example = "not-found")]
    pub code: String,
    /// Request id, also in `x-request-id`.
    pub request_id: String,
    /// Client-facing detail (client errors only).
    pub detail: Option<String>,
    /// For `not-yet-known`: when the data becomes known (RFC 3339).
    pub available_at: Option<String>,
}

/// Liveness and version.
#[utoipa::path(get, path = "/healthz", tag = "meta",
    responses((status = 200, description = "The daemon is up", body = Health)))]
async fn healthz() -> Json<Health> {
    Json(Health {
        status: "ok",
        version: VERSION,
        service: SERVICE,
    })
}

/// This document.
#[utoipa::path(get, path = "/api/v1/openapi.json", tag = "meta",
    responses((status = 200, description = "OpenAPI 3.1 description of this daemon")))]
async fn openapi_json() -> Json<utoipa::openapi::OpenApi> {
    Json(openapi())
}

#[derive(OpenApi)]
#[openapi(
    info(title = "flexpoold", description = "flexpool planning-plane daemon. Every error is an RFC 9457 problem document (`application/problem+json`) whose `type` links to its documentation page.",
        license(name = "MIT OR Apache-2.0")),
    paths(healthz, openapi_json),
    components(schemas(Health, ProblemSchema)),
    tags((name = "meta", description = "Health and API description"))
)]
struct ApiDoc;

/// The OpenAPI 3.1 description of [`router`], including the scenario-mode routes.
#[must_use]
pub fn openapi() -> utoipa::openapi::OpenApi {
    let mut doc = ApiDoc::openapi();
    doc.merge(portfolio::PortfolioDoc::openapi());
    doc.merge(sandbox::SandboxDoc::openapi());
    doc.merge(telemetry::TelemetryDoc::openapi());
    doc.merge(alarms::AlarmsDoc::openapi());
    doc.merge(forecast::ForecastDoc::openapi());
    doc.merge(plan::PlanDoc::openapi());
    doc.merge(book::BookDoc::openapi());
    doc.info.version = VERSION.to_owned();
    doc
}

/// flexpoold's own settings, beyond the service shell's.
pub const DAEMON_SETTINGS: &[Setting] = &[
    Setting {
        key: "portfolio.dir",
        help: "Directory with portfolio.toml and assets.csv (empty: no portfolio)",
        default: Some(""),
        secret: false,
        kind: Kind::Text,
    },
    Setting {
        key: "desk.dir",
        help: "Directory of the built desk to serve at / (empty: no desk)",
        default: Some(""),
        secret: false,
        kind: Kind::Text,
    },
    Setting {
        key: "sandbox.scenario",
        help: "Scenario file to replay (empty: no sandbox)",
        default: Some(""),
        secret: false,
        kind: Kind::Text,
    },
    Setting {
        key: "events.source",
        help: "CloudEvents source: a URI naming this deployment, e.g. https://estate.example/tenants/swm/flexpool (required once events are sent)",
        default: Some(""),
        secret: false,
        kind: Kind::Text,
    },
    Setting {
        key: "alarms.journal",
        help: "Alarm journal file, append-only JSON Lines (empty: in memory; always in memory in scenario mode)",
        default: Some(""),
        secret: false,
        kind: Kind::Text,
    },
    Setting {
        key: "alarms.webhooks",
        help: "Comma-separated webhook URLs for paging: https://, or http:// to loopback (empty: no paging)",
        default: Some(""),
        secret: false,
        kind: Kind::Text,
    },
    Setting {
        key: "alarms.webhook_secret",
        help: "Standard Webhooks secret (whsec_…) signing every event; `flexpool alarms secret` makes one",
        default: Some(""),
        secret: true,
        kind: Kind::Text,
    },
    Setting {
        key: "alarms.webhook_priority",
        help: "Highest priority number paged: 1 only P1, 2 P1 and P2, 3 all",
        default: Some("2"),
        secret: false,
        kind: Kind::UInt { min: 1, max: 3 },
    },
    Setting {
        key: "alarms.desk_url",
        help: "Public base URL of the desk, for links in pages (empty: no link)",
        default: Some(""),
        secret: false,
        kind: Kind::Text,
    },
    Setting {
        key: "plan.round_trip_percent",
        help: "Round-trip efficiency of the batteries at the grid connection, percent (inverter and auxiliaries included)",
        default: Some("88"),
        secret: false,
        kind: Kind::UInt { min: 50, max: 100 },
    },
    Setting {
        key: "plan.cycle_cost",
        help: "Cost of discharging one MWh (wear, warranty), EUR/MWh",
        default: Some("0"),
        secret: false,
        kind: Kind::UInt { min: 0, max: 1000 },
    },
    Setting {
        key: "book.max_order_mw",
        help: "Pre-trade limit: the largest order, MW (also the plan's power limit; 0: the pool's rated power)",
        default: Some("0"),
        secret: false,
        kind: Kind::UInt {
            min: 0,
            max: 10_000,
        },
    },
    Setting {
        key: "book.max_day_buy_eur",
        help: "Pre-trade limit: the largest worst-case purchase per day — sum of buy MW x limit price x hours, EUR (0: none)",
        default: Some("0"),
        secret: false,
        kind: Kind::UInt {
            min: 0,
            max: 100_000_000,
        },
    },
    Setting {
        key: "sandbox.allow_remote",
        help: "Allow scenario mode on a non-loopback address",
        default: Some("false"),
        secret: false,
        kind: Kind::OneOf(&["true", "false"]),
    },
];

/// The full configuration schema of flexpoold.
#[must_use]
pub fn schema() -> Vec<Setting> {
    SERVICE_SCHEMA
        .iter()
        .chain(DAEMON_SETTINGS)
        .copied()
        .collect()
}

/// Checks that span several settings (market-replay/SR-001: scenario mode stays on loopback unless allowed).
#[must_use]
pub fn cross_check(r: &Resolved) -> Vec<ConfigProblem> {
    let mut problems = flexpool_service::config::service_problems(r);
    let scenario = r.text("sandbox.scenario");
    let listen = r.socket_addr("http.listen");
    if !scenario.is_empty()
        && !listen.ip().is_loopback()
        && r.text("sandbox.allow_remote") != "true"
    {
        let source = r
            .entries()
            .find(|e| e.key == "http.listen")
            .map(|e| e.source.clone())
            .unwrap_or(Source::Default);
        problems.push(ConfigProblem {
            key: "sandbox.allow_remote".to_owned(),
            source: Some(source),
            message: format!("scenario mode on non-loopback address {listen} requires sandbox.allow_remote = true"),
        });
    }
    let source_of = |key: &str| {
        r.entries()
            .find(|e| e.key == key)
            .map(|e| e.source.clone())
            .unwrap_or(Source::Default)
    };
    let webhooks = webhook_urls(r);
    for url in &webhooks {
        if let Some(message) = pager::url_problem(url) {
            problems.push(ConfigProblem {
                key: "alarms.webhooks".into(),
                source: Some(source_of("alarms.webhooks")),
                message,
            });
        }
    }
    let secret = r.text("alarms.webhook_secret");
    if !webhooks.is_empty() && secret.is_empty() {
        problems.push(ConfigProblem {
            key: "alarms.webhook_secret".into(),
            source: Some(source_of("alarms.webhook_secret")),
            message: "webhooks need a signing secret; run `flexpool alarms secret`".into(),
        });
    } else if !secret.is_empty() && standardwebhooks::Webhook::new(&secret).is_err() {
        problems.push(ConfigProblem {
            key: "alarms.webhook_secret".into(),
            source: Some(source_of("alarms.webhook_secret")),
            message: "not a Standard Webhooks secret (whsec_ followed by base64)".into(),
        });
    }
    let source = r.text("events.source");
    if !source.is_empty() && !events::is_uri(&source) {
        problems.push(ConfigProblem {
            key: "events.source".into(),
            source: Some(source_of("events.source")),
            message: format!("{source:?} is not a URI; name the deployment, e.g. https://estate.example/tenants/swm/flexpool"),
        });
    } else if source.is_empty() && !webhooks.is_empty() && scenario.is_empty() {
        problems.push(ConfigProblem {
            key: "events.source".into(),
            source: Some(source_of("events.source")),
            message: "events are sent, so they need a source naming this deployment (CE-1), e.g. https://estate.example/tenants/swm/flexpool".into(),
        });
    }
    let desk = r.text("desk.dir");
    if !desk.is_empty() && !desk::is_desk(std::path::Path::new(&desk)) {
        let source = r
            .entries()
            .find(|e| e.key == "desk.dir")
            .map(|e| e.source.clone())
            .unwrap_or(Source::Default);
        problems.push(ConfigProblem {
            key: "desk.dir".to_owned(),
            source: Some(source),
            message: format!(
                "{desk} holds no built desk (index.html missing); run `just desk-build`"
            ),
        });
    }
    problems
}

/// The CloudEvents `source` of this deployment: `events.source`, or in scenario mode, which sends
/// nothing, `urn:flexpool:sandbox`; unset otherwise only when nothing is sent.
#[must_use]
pub fn event_source(r: &Resolved) -> String {
    let source = r.text("events.source");
    if !source.is_empty() {
        source
    } else if !r.text("sandbox.scenario").is_empty() {
        "urn:flexpool:sandbox".into()
    } else {
        "urn:flexpool:unconfigured".into()
    }
}

/// The webhook URLs configured in `alarms.webhooks`.
#[must_use]
pub fn webhook_urls(r: &Resolved) -> Vec<String> {
    r.text("alarms.webhooks")
        .split(',')
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The routes, without hardening — tests extend this before hardening.
pub fn routes() -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/api/v1/openapi.json", get(openapi_json))
}

/// Optional parts of the router, each present when configured.
#[derive(Debug, Default)]
pub struct Parts<'a> {
    /// Scenario mode.
    pub sandbox: Option<Arc<sandbox::Sandbox>>,
    /// The built desk.
    pub desk_dir: Option<&'a std::path::Path>,
    /// The portfolio.
    pub portfolio: Option<Arc<flexpool_portfolio::Portfolio>>,
    /// Telemetry; when absent but a portfolio is given, the simulator (with a sandbox) or an empty
    /// live store (without) is used.
    pub telemetry: Option<Arc<telemetry::Telemetry>>,
    /// Alarms; when absent but telemetry exists, an in-memory journal without paging is used.
    pub alarms: Option<Arc<alarms::Alarms>>,
    /// Storage settings for the plan.
    pub plan: plan::Settings,
}

/// The complete, hardened router. With a sandbox, every response is marked `x-flexpool-sandbox: true`.
pub fn router(config: &ServiceConfig, parts: Parts<'_>) -> Router {
    let portfolio = parts.portfolio.clone();
    let telemetry = parts.telemetry.or_else(|| {
        parts
            .portfolio
            .map(|p| telemetry::Telemetry::for_parts(p, parts.sandbox.clone()))
    });
    let alarms = parts.alarms.or_else(|| {
        telemetry
            .clone()
            .and_then(|t| alarms::Alarms::open(t, None, None).ok())
    });
    let book_alarms = alarms.clone();
    let book_telemetry = telemetry.clone();
    let mut app = routes()
        .merge(portfolio::routes(telemetry.clone()))
        .merge(telemetry::routes(telemetry))
        .merge(alarms::routes(alarms));
    if let Ok(f) = forecast::Forecasts::new(parts.sandbox.clone()) {
        if let Some(p) = portfolio {
            let plans = plan::Plans::new(Arc::clone(&f), p, parts.plan);
            if let (Some(a), Some(t)) = (&book_alarms, &book_telemetry) {
                app = app.merge(book::routes(book::Book::new(
                    Arc::clone(&plans),
                    Arc::clone(a),
                    Arc::clone(t),
                )));
            }
            app = app.merge(plan::routes(plans));
        }
        app = app.merge(forecast::routes(f));
    }
    if let Some(dir) = parts.desk_dir {
        app = app.merge(desk::routes(dir));
    }
    let Some(sb) = parts.sandbox else {
        return harden(
            app,
            config.limits,
            &config.docs_base_url,
            config.auth.clone(),
        );
    };
    // The marker goes outside the hardening so problem documents carry it too.
    harden(
        app.merge(sandbox::routes(sb)),
        config.limits,
        &config.docs_base_url,
        config.auth.clone(),
    )
    .layer(axum::middleware::map_response(
        |mut r: axum::response::Response| async move {
            r.headers_mut().insert(
                sandbox::SANDBOX_HEADER,
                http::HeaderValue::from_static("true"),
            );
            r
        },
    ))
}

/// Reads at most `cap` bytes as UTF-8; a longer file is refused even if it grew after a size
/// check (the read itself is bounded).
pub(crate) use flexpool_files::read_capped_utf8;
