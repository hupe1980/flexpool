//! A daemon of your own that sits in flexpool: flexpool's configuration (`FLEXPOOL_*`, a TOML
//! file, `_FILE` secrets, every problem reported at once), its hardened HTTP server with limits,
//! authentication, request ids, W3C Trace Context and RFC 9457 problem documents, its metrics and
//! its logs. One route of its own, `GET /api/v1/heartbeat`.
//!
//! ```sh
//! cargo run -p flexpool-service --example heartbeat
//! curl -s localhost:8399/api/v1/heartbeat
//! curl -s localhost:8399/metrics | head
//! FLEXPOOL_HEARTBEAT_NAME=depot-1 FLEXPOOL_HTTP_LISTEN=127.0.0.1:8400 cargo run -p flexpool-service --example heartbeat
//! ```

use std::process::ExitCode;

use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Extension, Json, Router};
use flexpool_service::auth::Identity;
use flexpool_service::config::{self, Kind, SERVICE_SCHEMA, ServiceConfig, Setting};
use flexpool_service::problem::{ClientError, ErrorCode};

/// This service's own settings, beside flexpool's (`http.*`, `log.*`, `auth.*`, …).
const OWN: &[Setting] = &[Setting {
    key: "heartbeat.name",
    help: "The name this service answers with",
    default: Some("heartbeat"),
    secret: false,
    kind: Kind::Text,
}];

/// The settings schema: flexpool's, with the listen address moved off the daemons' ports.
fn schema() -> Vec<Setting> {
    let mut schema: Vec<Setting> = SERVICE_SCHEMA
        .iter()
        .map(|s| match s.key {
            "http.listen" => Setting {
                default: Some("127.0.0.1:8399"),
                ..*s
            },
            _ => *s,
        })
        .collect();
    schema.extend_from_slice(OWN);
    schema
}

#[tokio::main]
async fn main() -> ExitCode {
    let file = std::env::var_os(config::CONFIG_ENV).map(std::path::PathBuf::from);
    let resolved = match config::resolve(&schema(), file.as_deref(), std::env::vars()) {
        Ok(r) => r,
        Err(problems) => {
            for p in problems {
                eprintln!("{}: {}", p.key, p.message);
            }
            return ExitCode::from(2);
        }
    };
    let problems = config::service_problems(&resolved);
    if !problems.is_empty() {
        for p in problems {
            eprintln!("{}: {}", p.key, p.message);
        }
        return ExitCode::from(2);
    }
    let cfg = ServiceConfig::from_resolved(&resolved);
    let _traces =
        flexpool_service::telemetry::init("heartbeat", &cfg.log_format, &cfg.log_level, &|k| {
            std::env::var(k).ok()
        });
    let name = resolved.text("heartbeat.name");
    let routes = Router::new()
        .route("/livez", get(|| async { "ok" }))
        .route(
            "/metrics",
            get(|| async { flexpool_service::metrics::render(env!("CARGO_PKG_VERSION")) }),
        )
        .route(
            "/api/v1/heartbeat",
            get(move |Extension(who): Extension<Identity>| async move {
                Json(serde_json::json!({"name": name, "caller": who.0}))
            }),
        )
        .fallback(|| async {
            ClientError::new(ErrorCode::NotFound, "no such route").into_response()
        });
    let app =
        flexpool_service::http::harden(routes, cfg.limits, &cfg.docs_base_url, cfg.auth.clone());
    let listener = match tokio::net::TcpListener::bind(cfg.listen).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("http.listen: cannot bind {}: {e}", cfg.listen);
            return ExitCode::from(1);
        }
    };
    tracing::info!(listen = %cfg.listen, "heartbeat ready");
    flexpool_service::http::serve(
        listener,
        app,
        cfg.limits,
        flexpool_service::http::shutdown_signal(),
    )
    .await;
    ExitCode::SUCCESS
}
