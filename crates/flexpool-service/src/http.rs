//! The HTTP server every flexpool daemon runs.
//!
//! An axum router wrapped in hard limits — body size, request time, in-flight requests (answered
//! with 503 rather than queued), header size and header-read time — served by a hyper-util accept
//! loop (axum's own `serve` exposes no header-read timeout). Every error response becomes a
//! problem document; panics become `internal`. Shutdown stops accepting, lets in-flight requests
//! finish within the grace period, then returns.

use std::future::Future;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::error_handling::HandleErrorLayer;
use axum::extract::{Request, State};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use http::{HeaderName, HeaderValue, StatusCode, header};
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto;
use hyper_util::server::graceful::GracefulShutdown;
use hyper_util::service::TowerToHyperService;
use tokio::net::TcpListener;
use tower::ServiceBuilder;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::request_id::{
    MakeRequestId, PropagateRequestIdLayer, RequestId, SetRequestIdLayer,
};
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;

use crate::problem::{ErrorCode, InternalDetail, PROBLEM_JSON, Problem, ProblemDetail};

/// The request-id header.
pub const REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");

/// Maximum size of request headers.
pub const MAX_HEADER_BYTES: usize = 16 * 1024;

/// Hard HTTP limits (workspace/SR-003).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Maximum request body.
    pub body_limit_bytes: usize,
    /// Maximum request duration.
    pub request_timeout: Duration,
    /// Maximum time to read the request headers.
    pub header_read_timeout: Duration,
    /// Requests in flight before answering 503.
    pub max_in_flight: usize,
    /// Graceful shutdown window.
    pub shutdown_grace: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            body_limit_bytes: 1 << 20,
            request_timeout: Duration::from_secs(30),
            header_read_timeout: Duration::from_secs(10),
            max_in_flight: 256,
            shutdown_grace: Duration::from_secs(10),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Ulids;

impl MakeRequestId for Ulids {
    fn make_request_id<B>(&mut self, _request: &http::Request<B>) -> Option<RequestId> {
        HeaderValue::from_str(&ulid::Ulid::new().to_string())
            .ok()
            .map(RequestId::new)
    }
}

/// Accept a client-supplied request id only if it is short and printable.
async fn sanitise_request_id(mut request: Request, next: Next) -> Response {
    let ok = request.headers().get(&REQUEST_ID).is_some_and(|v| {
        v.len() <= 64
            && v.as_bytes()
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || *b == b'-')
    });
    if !ok {
        request.headers_mut().remove(&REQUEST_ID);
    }
    next.run(request).await
}

/// Turns every error response that is not already a problem document into one, and logs internal
/// detail with the request id instead of sending it.
async fn problems(State(docs): State<String>, request: Request, next: Next) -> Response {
    let request_id = request
        .headers()
        .get(&REQUEST_ID)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let mut response = next.run(request).await;
    let status = response.status();
    if let Some(InternalDetail(detail)) = response.extensions_mut().remove::<InternalDetail>() {
        tracing::error!(request_id, %method, path, detail, "internal error");
    }
    let is_problem = response
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|v| v.as_bytes().starts_with(PROBLEM_JSON.as_bytes()));
    if status.is_client_error() || status.is_server_error() {
        if status.is_server_error() && !is_problem {
            tracing::warn!(request_id, %method, path, status = status.as_u16(), "server error");
        }
        if !is_problem {
            // A body the extractor cannot read (422) is a malformed request: 400, as documented.
            let status = if status == StatusCode::UNPROCESSABLE_ENTITY {
                StatusCode::BAD_REQUEST
            } else {
                status
            };
            let mut problem = Problem::new(ErrorCode::for_status(status), &docs, &request_id);
            problem.status = status.as_u16();
            if status == StatusCode::BAD_REQUEST && problem.detail.is_none() {
                problem.detail = Some("the request body is not the documented JSON".to_owned());
            }
            if (status.is_client_error() || status == StatusCode::SERVICE_UNAVAILABLE)
                && let Some(d) = response.extensions_mut().remove::<ProblemDetail>()
            {
                problem.detail = Some(d.detail);
                problem.available_at = d.available_at;
            }
            let mut replaced = problem.into_response();
            for name in [REQUEST_ID, header::WWW_AUTHENTICATE] {
                if let Some(v) = response.headers().get(&name) {
                    replaced.headers_mut().insert(name, v.clone());
                }
            }
            return replaced;
        }
    }
    response
}

async fn overloaded(_: tower::BoxError) -> StatusCode {
    StatusCode::SERVICE_UNAVAILABLE
}

fn panic_response(_: Box<dyn std::any::Any + Send>) -> Response<Body> {
    tracing::error!("handler panicked");
    StatusCode::INTERNAL_SERVER_ERROR.into_response()
}

/// Wraps `router` in the limits, request ids, tracing, panic handling and problem documents.
pub fn harden(
    router: Router,
    limits: Limits,
    docs_base_url: &str,
    auth: std::sync::Arc<crate::auth::AuthConfig>,
) -> Router {
    router
        .layer(
            ServiceBuilder::new()
                .layer(HandleErrorLayer::new(overloaded))
                .load_shed()
                // One semaphore for the whole daemon: `Router::layer` applies a layer per route, so a
                // plain concurrency limit would give every route its own budget.
                .layer(tower::limit::GlobalConcurrencyLimitLayer::new(limits.max_in_flight))
                .layer(TimeoutLayer::with_status_code(StatusCode::REQUEST_TIMEOUT, limits.request_timeout))
                .layer(RequestBodyLimitLayer::new(limits.body_limit_bytes))
                .layer(CatchPanicLayer::custom(panic_response)),
        )
        // Authentication sits inside the problem middleware, so a 401 becomes a problem document.
        .layer(middleware::from_fn_with_state(auth, crate::auth::authenticate))
        .layer(middleware::from_fn_with_state(docs_base_url.to_owned(), problems))
        .layer(PropagateRequestIdLayer::new(REQUEST_ID))
        .layer(TraceLayer::new_for_http().make_span_with(|request: &http::Request<Body>| {
            let id = request.headers().get(&REQUEST_ID).and_then(|v| v.to_str().ok()).unwrap_or("");
            let trace = request.extensions().get::<crate::trace::Trace>().map(crate::trace::Trace::trace_id_hex).unwrap_or_default();
            tracing::info_span!("http", method = %request.method(), path = request.uri().path(), request_id = id, trace_id = trace)
        }))
        // W3C Trace Context: the caller's trace, or a new one, before the span above is made.
        .layer(middleware::from_fn(crate::trace::propagate))
        .layer(SetRequestIdLayer::new(REQUEST_ID, Ulids))
        .layer(middleware::from_fn(sanitise_request_id))
        // Outermost: every answer is counted and timed, refusals included (OPS-1).
        .layer(middleware::from_fn(crate::metrics::record))
}

/// Serves `app` on `listener` until `shutdown` resolves, then drains within the grace period.
///
/// Returns `true` if every connection finished within the grace period.
pub async fn serve(
    listener: TcpListener,
    app: Router,
    limits: Limits,
    shutdown: impl Future<Output = ()>,
) -> bool {
    let mut builder = auto::Builder::new(TokioExecutor::new());
    builder
        .http1()
        .timer(TokioTimer::new())
        .header_read_timeout(limits.header_read_timeout)
        .max_buf_size(MAX_HEADER_BYTES);
    builder
        .http2()
        .timer(TokioTimer::new())
        .max_header_list_size(u32::try_from(MAX_HEADER_BYTES).unwrap_or(u32::MAX));
    let graceful = GracefulShutdown::new();
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (stream, peer) = match accepted {
                    Ok(conn) => conn,
                    Err(error) => {
                        // Out of file descriptors and similar: back off instead of spinning.
                        tracing::warn!(%error, "accept failed");
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        continue;
                    }
                };
                // The peer address travels with every request of the connection (authentication).
                let service = TowerToHyperService::new(
                    ServiceBuilder::new()
                        .map_request(move |mut r: http::Request<hyper::body::Incoming>| {
                            r.extensions_mut().insert(crate::auth::PeerAddr(peer));
                            r
                        })
                        .service(app.clone()),
                );
                let connection = builder.serve_connection_with_upgrades(TokioIo::new(stream), service);
                let watched = graceful.watch(connection.into_owned());
                tokio::spawn(async move {
                    if let Err(error) = watched.await {
                        tracing::debug!(%peer, %error, "connection closed with error");
                    }
                });
            }
            () = &mut shutdown => break,
        }
    }
    drop(listener);
    tokio::time::timeout(limits.shutdown_grace, graceful.shutdown())
        .await
        .is_ok()
}

/// Resolves on Ctrl-C or SIGTERM.
pub async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {}
        () = terminate => {}
    }
    tracing::info!("shutdown requested");
}

/// Probes `<url>` (a daemon's `/healthz`) with a plain socket, for container health checks: the
/// runtime image has no curl. Prints one line; success when the answer is `200` with
/// `"status":"ok"`. Only `http://`.
pub fn probe(url: &str) -> std::process::ExitCode {
    use std::io::Write as _;
    use std::process::ExitCode;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let Some(rest) = url.strip_prefix("http://") else {
        let _ = writeln!(
            std::io::stderr(),
            "✗ only http:// URLs are supported: {url}"
        );
        return ExitCode::FAILURE;
    };
    let (authority, path) = rest.split_once('/').map_or((rest, "/"), |(a, p)| (a, p));
    let path = if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("/{path}")
    };
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return ExitCode::FAILURE;
    };
    let result = runtime.block_on(async {
        let mut stream = tokio::time::timeout(
            Duration::from_secs(3),
            tokio::net::TcpStream::connect(authority),
        )
        .await
        .ok()?
        .ok()?;
        let request =
            format!("GET {path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n");
        stream.write_all(request.as_bytes()).await.ok()?;
        let mut body = Vec::new();
        tokio::time::timeout(Duration::from_secs(3), stream.read_to_end(&mut body))
            .await
            .ok()?
            .ok()?;
        Some(String::from_utf8_lossy(&body).into_owned())
    });
    match result {
        Some(text) if text.starts_with("HTTP/1.1 200") && text.contains("\"status\":\"ok\"") => {
            let _ = writeln!(std::io::stdout(), "✓ {url} ok");
            ExitCode::SUCCESS
        }
        Some(text) => {
            let line = text.lines().next().unwrap_or_default();
            let _ = writeln!(std::io::stderr(), "✗ {url}: {line}");
            ExitCode::FAILURE
        }
        None => {
            let _ = writeln!(std::io::stderr(), "✗ {url}: unreachable");
            ExitCode::FAILURE
        }
    }
}
