//! flexpoold, the daemon: portfolio, telemetry, alarms, forecasts, the plan, the book, the
//! flexibility market, erasure, and the API, MCP and event surfaces over them.
//!
//! [`router`] is the whole public HTTP surface and [`openapi`] describes it; [`events`] is the
//! one catalogue of what the daemon emits; [`commands`] holds what the `flexpoold` binary runs.

#![forbid(unsafe_code)]

pub mod alarms;
pub mod book;
pub mod cli;
pub mod commands;
pub mod controls;
pub mod desk;
pub mod erasure;
pub mod events;
pub mod fahrplan;
pub mod forecast;
pub mod market;
pub mod mcp;
pub mod outbox;
pub mod pager;
pub mod plan;
pub mod portfolio;
pub mod pq;
pub mod profiles;
pub mod rt;
pub mod sandbox;
pub mod sandbox_dso;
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
    #[schema(example = "0.5.0")]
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

/// Liveness (OPS-1): the process answers.
#[utoipa::path(get, path = "/livez", tag = "meta",
    responses((status = 200, description = "The daemon is alive", body = Health)))]
async fn livez() -> Json<Health> {
    healthz().await
}

/// Readiness (OPS-1): the journal was verified and replayed and every part is wired — the
/// listener only opens after that.
#[utoipa::path(get, path = "/readyz", tag = "meta",
    responses((status = 200, description = "The daemon takes requests", body = Health)))]
async fn readyz() -> Json<Health> {
    healthz().await
}

/// Metrics in the Prometheus text format (OPS-1): requests by method, route and status, their
/// duration, and the outbox and alarm gauges. Authenticated like the API.
#[utoipa::path(get, path = "/metrics", tag = "meta",
    responses((status = 200, description = "Prometheus text exposition 0.0.4", content_type = "text/plain", body = String)))]
async fn metrics() -> impl axum::response::IntoResponse {
    (
        [(
            http::header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        flexpool_service::metrics::render(VERSION),
    )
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
    paths(healthz, livez, readyz, metrics, openapi_json),
    components(schemas(Health, ProblemSchema)),
    tags((name = "meta", description = "Health, probes, metrics and API description"))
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
    doc.merge(pq::PqDoc::openapi());
    doc.merge(rt::RtDoc::openapi());
    doc.merge(market::MarketDoc::openapi());
    doc.merge(erasure::ErasureDoc::openapi());
    doc.merge(mcp::McpDoc::openapi());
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
        key: "heat.site",
        help: "A heat site file (TOML) to plan against day-ahead prices, its demand CSV beside it (empty: none)",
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
        key: "events.inbound_secrets",
        help: "Comma-separated Standard Webhooks secrets that may sign events sent to POST /api/v1/events (empty: every event is refused)",
        default: Some(""),
        secret: true,
        kind: Kind::Text,
    },
    Setting {
        key: "flex.domain",
        help: "Our UFTP domain, the sender of flexibility offers, e.g. agr.example (empty: no offers)",
        default: Some(""),
        secret: false,
        kind: Kind::Text,
    },
    Setting {
        key: "flex.markets",
        help: "Each grid operator's market, where its offers and D-Prognoses go and nowhere else: comma-separated domain=URL, e.g. dso.example=https://market.dso.example/api/v1/events (https://, or http:// to loopback)",
        default: Some(""),
        secret: false,
        kind: Kind::Text,
    },
    Setting {
        key: "flex.market_secrets",
        help: "The Standard Webhooks secret each grid operator issued for its market: comma-separated domain=whsec_…, one per market, never shared between two",
        default: Some(""),
        secret: true,
        kind: Kind::Text,
    },
    Setting {
        key: "flex.price_eur_per_mwh",
        help: "Offer price per MWh of offered flexibility, EUR (a decimal)",
        default: Some("150"),
        secret: false,
        kind: Kind::Text,
    },
    Setting {
        key: "flex.min_activation_factor",
        help: "The smallest share of an offer the grid operator may order, 0 to 1",
        default: Some("1"),
        secret: false,
        kind: Kind::Text,
    },
    Setting {
        key: "erasure.consumer",
        help: "This system's name in erasure@1 confirmations",
        default: Some("flexpool"),
        secret: false,
        kind: Kind::Text,
    },
    Setting {
        key: "rt.signing_key",
        help: "Ed25519 secret key (64 hex digits) signing the plans the real-time plane fetches; `flexrtd keygen` makes a pair (empty: no plan is served)",
        default: Some(""),
        secret: true,
        kind: Kind::Text,
    },
    Setting {
        key: "rt.core_public_key",
        help: "The real-time core's Ed25519 public key (64 hex digits): its reports must verify against it (empty: no report is accepted)",
        default: Some(""),
        secret: false,
        kind: Kind::Text,
    },
    Setting {
        key: "erasure.webhooks",
        help: "Comma-separated webhook URLs for erasure confirmations: https://, or http:// to loopback (empty: confirmations are only recorded)",
        default: Some(""),
        secret: false,
        kind: Kind::Text,
    },
    Setting {
        key: "erasure.webhook_secret",
        help: "Standard Webhooks secret (whsec_…) signing erasure confirmations; `flexpool alarms secret` makes one",
        default: Some(""),
        secret: true,
        kind: Kind::Text,
    },
    Setting {
        key: "erasure.pending_file",
        help: "File keeping erasures that wait for a person (a unit still in the portfolio) across restarts (empty: in memory)",
        default: Some(""),
        secret: false,
        kind: Kind::Text,
    },
    Setting {
        key: "journal.path",
        help: "The journal, flexpoold's system of record (append-only, hash-chained); undelivered events wait in `outbox/` beside it. Empty: in memory (not allowed with flex.markets or erasure.webhooks outside the sandbox)",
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
        key: "plan.ida_min_gain_eur",
        help: "The least expected gain per pool, EUR, for which the re-plan in an intraday auction trades (below it the pool keeps its position)",
        default: Some("50"),
        secret: false,
        kind: Kind::UInt {
            min: 0,
            max: 100_000,
        },
    },
    Setting {
        key: "plan.reserve_n_minus_1",
        help: "Balancing reserve per direction at most the reserve group's power without its largest battery (Besicherung): on or off",
        default: Some("on"),
        secret: false,
        kind: Kind::OneOf(&["on", "off"]),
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
        key: "ops.listen",
        help: "A second listener serving only /livez, /readyz and /metrics, without authentication, e.g. 127.0.0.1:8381 (empty: off)",
        default: Some(""),
        secret: false,
        kind: Kind::Text,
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
    let (markets, market_problems) = market_receivers(r);
    problems.extend(market_problems);
    let erasure_hooks = list(r, "erasure.webhooks");
    for url in &erasure_hooks {
        if let Some(message) = pager::url_problem(url) {
            problems.push(ConfigProblem {
                key: "erasure.webhooks".into(),
                source: Some(source_of("erasure.webhooks")),
                message,
            });
        }
        if markets.iter().any(|m| &m.url == url) {
            problems.push(ConfigProblem {
                key: "erasure.webhooks".into(),
                source: Some(source_of("erasure.webhooks")),
                message: format!("{} is also a market in flex.markets; a grid operator's market takes only its offers and D-Prognoses", pager::redact(url)),
            });
        }
    }
    let erasure_secret = r.text("erasure.webhook_secret");
    if !erasure_hooks.is_empty() && erasure_secret.is_empty() {
        problems.push(ConfigProblem {
            key: "erasure.webhook_secret".into(),
            source: Some(source_of("erasure.webhook_secret")),
            message: "erasure webhooks need a signing secret; run `flexpool alarms secret`".into(),
        });
    } else if !erasure_secret.is_empty() && standardwebhooks::Webhook::new(&erasure_secret).is_err()
    {
        problems.push(ConfigProblem {
            key: "erasure.webhook_secret".into(),
            source: Some(source_of("erasure.webhook_secret")),
            message: "not a Standard Webhooks secret (whsec_ followed by base64)".into(),
        });
    }
    if list(r, "events.inbound_secrets")
        .iter()
        .any(|s| standardwebhooks::Webhook::new(s).is_err())
    {
        problems.push(ConfigProblem {
            key: "events.inbound_secrets".into(),
            source: Some(source_of("events.inbound_secrets")),
            message: "every entry must be a Standard Webhooks secret (whsec_ followed by base64)"
                .into(),
        });
    }
    let domain = r.text("flex.domain");
    if !domain.is_empty() && domain.parse::<uftp::InternetDomain>().is_err() {
        problems.push(ConfigProblem {
            key: "flex.domain".into(),
            source: Some(source_of("flex.domain")),
            message: format!("{domain:?} is not a UFTP domain such as agr.example"),
        });
    }
    match r
        .text("flex.price_eur_per_mwh")
        .parse::<rust_decimal::Decimal>()
    {
        Ok(p) if p >= rust_decimal::Decimal::ZERO => {}
        _ => problems.push(ConfigProblem {
            key: "flex.price_eur_per_mwh".into(),
            source: Some(source_of("flex.price_eur_per_mwh")),
            message: "must be a decimal of zero or more, such as 150 or 149.50".into(),
        }),
    }
    match r
        .text("flex.min_activation_factor")
        .parse::<rust_decimal::Decimal>()
    {
        Ok(f) if f > rust_decimal::Decimal::ZERO && f <= rust_decimal::Decimal::ONE => {}
        _ => problems.push(ConfigProblem {
            key: "flex.min_activation_factor".into(),
            source: Some(source_of("flex.min_activation_factor")),
            message: "must be a share above 0 and at most 1, such as 0.5".into(),
        }),
    }
    let sends = !webhooks.is_empty() || !markets.is_empty() || !erasure_hooks.is_empty();
    let source = r.text("events.source");
    if !source.is_empty() && !events::is_uri(&source) {
        problems.push(ConfigProblem {
            key: "events.source".into(),
            source: Some(source_of("events.source")),
            message: format!("{source:?} is not a URI; name the deployment, e.g. https://estate.example/tenants/swm/flexpool"),
        });
    } else if source.is_empty() && sends && scenario.is_empty() {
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
    if let Err(p) = rt::Keys::from_resolved(r) {
        problems.extend(p);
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

/// The comma-separated entries of the setting `key`, trimmed, without empty ones.
#[must_use]
pub fn list(r: &Resolved, key: &str) -> Vec<String> {
    r.text(key)
        .split(',')
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The `domain=value` entries of `key`, domains lower-cased; an entry without `=` is a problem.
fn pairs(r: &Resolved, key: &str) -> (Vec<(String, String)>, Vec<String>) {
    let mut out = Vec::new();
    let mut bad = Vec::new();
    for entry in list(r, key) {
        match entry.split_once('=') {
            Some((d, v)) if !d.trim().is_empty() && !v.trim().is_empty() => {
                out.push((d.trim().to_ascii_lowercase(), v.trim().to_owned()));
            }
            // A secret entry is never echoed.
            _ => bad.push(entry),
        }
    }
    (out, bad)
}

/// The grid operators' markets from `flex.markets` and `flex.market_secrets`, one receiver each
/// with the secret its operator issued (028-umbrella-train/SR-001, 028-umbrella-train/SR-002), and every problem with them.
#[must_use]
pub fn market_receivers(r: &Resolved) -> (Vec<pager::Receiver>, Vec<ConfigProblem>) {
    let source_of = |key: &str| {
        r.entries()
            .find(|e| e.key == key)
            .map(|e| e.source.clone())
            .unwrap_or(Source::Default)
    };
    let problem = |key: &str, message: String| ConfigProblem {
        key: key.into(),
        source: Some(source_of(key)),
        message,
    };
    let mut problems = Vec::new();
    let (urls, bad_urls) = pairs(r, "flex.markets");
    let (secrets, bad_secrets) = pairs(r, "flex.market_secrets");
    for entry in bad_urls {
        problems.push(problem("flex.markets", format!("{entry:?} is not domain=URL, e.g. dso.example=https://market.dso.example/api/v1/events")));
    }
    if !bad_secrets.is_empty() {
        problems.push(problem(
            "flex.market_secrets",
            "every entry must be domain=whsec_…".into(),
        ));
    }
    let mut receivers = Vec::new();
    for (domain, url) in &urls {
        if domain.parse::<uftp::InternetDomain>().is_err() {
            problems.push(problem(
                "flex.markets",
                format!("{domain:?} is not a UFTP domain such as dso.example"),
            ));
        }
        if urls.iter().filter(|(d, _)| d == domain).count() > 1 {
            problems.push(problem("flex.markets", format!("{domain} is named twice")));
        }
        if urls.iter().filter(|(_, u)| u == url).count() > 1 {
            problems.push(problem(
                "flex.markets",
                format!(
                    "{} is the market of two operators; each operator has its own",
                    pager::redact(url)
                ),
            ));
        }
        if let Some(message) = pager::url_problem(url) {
            problems.push(problem("flex.markets", message));
        }
        match secrets.iter().find(|(d, _)| d == domain) {
            None => problems.push(problem("flex.market_secrets", format!("no secret for {domain}: add {domain}=whsec_… with the secret its operator issued"))),
            Some((_, secret)) if standardwebhooks::Webhook::new(secret).is_err() => {
                problems.push(problem("flex.market_secrets", format!("the secret for {domain} is not a Standard Webhooks secret (whsec_ followed by base64)")));
            }
            Some((_, secret)) => receivers.push(pager::Receiver {
                url: url.clone(),
                secret: secret.clone(),
                audience: pager::Audience::market(domain),
            }),
        }
    }
    for (domain, secret) in &secrets {
        if !urls.iter().any(|(d, _)| d == domain) {
            problems.push(problem(
                "flex.market_secrets",
                format!("a secret for {domain}, which flex.markets does not name"),
            ));
        }
        if secrets.iter().filter(|(_, s)| s == secret).count() > 1 {
            problems.push(problem(
                "flex.market_secrets",
                format!(
                    "{domain} shares its secret with another market; each operator issues its own"
                ),
            ));
        }
    }
    problems.dedup();
    (receivers, problems)
}

/// The webhook URLs configured in `alarms.webhooks`.
#[must_use]
pub fn webhook_urls(r: &Resolved) -> Vec<String> {
    list(r, "alarms.webhooks")
}

/// The market, the erasure service and the outbox their events leave through.
pub type MarketParts = (
    Arc<market::Market>,
    Arc<erasure::Erasures>,
    Option<Arc<pager::Pager>>,
);

/// The UFTP domain flexpool offers under in the sandbox when `flex.domain` is empty.
pub const SANDBOX_DOMAIN: &str = "aggregator.sandbox.example";

/// The flexibility market and the erasure service over `portfolio`, as configured, with the
/// outbox their events leave through (to run with [`pager::Pager::run`]). The outbox records
/// in `alarms`' journal what it owes (027) and is resumed from it here.
///
/// # Errors
/// An outbox that cannot be built (a bad URL or secret), or receivers outside scenario mode
/// without `journal.path` (027-durable-outbox/SR-001).
pub fn market_parts(
    r: &Resolved,
    portfolio: &Arc<flexpool_portfolio::Portfolio>,
    telemetry: Option<Arc<telemetry::Telemetry>>,
    alarms: Option<Arc<alarms::Alarms>>,
    sandbox: bool,
) -> Result<MarketParts, String> {
    let source = event_source(r);
    let mut receivers = market_receivers(r).0;
    receivers.extend(pager::Receiver::each(
        &list(r, "erasure.webhooks"),
        &r.text("erasure.webhook_secret"),
        &pager::Audience::Erasure,
    ));
    let (pager, outbox) = if receivers.is_empty() {
        (None, None)
    } else {
        let alarms = alarms
            .filter(|a| sandbox || a.journal_path().is_some())
            .ok_or(
                "flex.markets and erasure.webhooks need journal.path: what is sent must survive a restart",
            )?;
        let pager = pager::Pager::new(pager::PagerConfig {
            receivers,
            max_priority: 3,
            desk_url: None,
            sandbox,
            source: source.clone(),
            durable: true,
        })?;
        let outbox = outbox::Outbox::new(Arc::clone(&pager), alarms);
        (Some(pager), Some(outbox))
    };
    let path = |key: &str| {
        Some(r.text(key))
            .filter(|p| !p.is_empty())
            .map(std::path::PathBuf::from)
    };
    let erasures = erasure::Erasures::new(
        erasure::Settings {
            consumer: r.text("erasure.consumer"),
            source: source.clone(),
            journal: path("journal.path").filter(|_| !sandbox),
            pending_file: path("erasure.pending_file").filter(|_| !sandbox),
        },
        Arc::clone(portfolio),
        outbox.clone(),
    );
    // Each sender is named by a key of its secret, never by the secret (CE-1).
    let inbound = list(r, "events.inbound_secrets")
        .iter()
        .filter_map(|s| {
            standardwebhooks::Webhook::new(s)
                .ok()
                .map(|w| (pager::receiver_key(s), w))
        })
        .collect();
    let market = market::Market::new(
        market::Settings {
            // The sandbox offers under an example domain unless one is configured.
            domain: Some(r.text("flex.domain"))
                .filter(|d| !d.is_empty() || !sandbox)
                .unwrap_or_else(|| SANDBOX_DOMAIN.into()),
            price_per_mwh: r.text("flex.price_eur_per_mwh").parse().unwrap_or_default(),
            min_activation_factor: r
                .text("flex.min_activation_factor")
                .parse()
                .unwrap_or(rust_decimal::Decimal::ONE),
            source,
        },
        Arc::clone(portfolio),
        telemetry,
        outbox.clone(),
        inbound,
        Some(Arc::clone(&erasures)),
        sandbox,
    );
    if let Some(o) = &outbox {
        o.resume();
    }
    erasures.resume(&|ids| market.offered(ids));
    Ok((market, erasures, pager))
}

/// The operations listener's routes (OPS-1): probes and metrics, counted like the API.
pub fn ops_routes() -> Router {
    Router::new()
        .route("/livez", get(livez))
        .route("/readyz", get(readyz))
        .route("/metrics", get(metrics))
        .layer(axum::middleware::from_fn(flexpool_service::metrics::record))
}

/// The routes, without hardening — tests extend this before hardening.
pub fn routes() -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/livez", get(livez))
        .route("/readyz", get(readyz))
        .route("/metrics", get(metrics))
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
    /// The flexibility market and inbound events.
    pub market: Option<Arc<market::Market>>,
    /// Erasure.
    pub erasures: Option<Arc<erasure::Erasures>>,
    /// The keys of the conduit to the real-time plane.
    pub rt: rt::Keys,
    /// The heat site, read from `heat.site` (047).
    pub heat: Option<Arc<plan::HeatFiles>>,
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
            let plans = plan::Plans::new(
                Arc::clone(&f),
                Arc::clone(&p),
                parts.plan,
                parts.heat.clone(),
            );
            if let (Some(a), Some(t)) = (&book_alarms, &book_telemetry) {
                app = app.merge(pq::routes(pq::Pq::new(
                    Arc::clone(t),
                    Arc::clone(a),
                    parts.plan.round_trip_percent,
                )));
                let b = book::Book::new(
                    Arc::clone(&plans),
                    Arc::clone(a),
                    Arc::clone(t),
                    controls::Access::of(&config.auth),
                );
                // mako's answers arrive on the market's signed intake (050).
                if let Some(m) = &parts.market {
                    m.attach_fahrplan(b.acceptance());
                }
                app = app.merge(rt::routes(rt::Rt::new(
                    Arc::clone(&b),
                    Arc::clone(a),
                    Arc::clone(&p),
                    parts.rt.clone(),
                )));
                app = app.merge(book::routes(b));
            }
            app = app.merge(plan::routes(plans));
        }
        app = app.merge(forecast::routes(f));
    }
    if let Some(m) = parts.market {
        app = app.merge(market::routes(m));
    }
    if let Some(e) = parts.erasures {
        app = app.merge(erasure::routes(e));
    }
    // MCP tools are the operations the API description declares with `x-mcp` (AUT-1).
    let description = serde_json::to_value(openapi()).unwrap_or_default();
    app = app.clone().merge(mcp::routes(app, &description));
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
