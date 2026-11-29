//! Serving the built desk (spec 003).
//!
//! The desk keeps its screen state in the query string, so every deep link is `/` — no catch-all
//! fallback is needed, and unknown `/api/*` paths keep answering `404 not-found` problems. Files are
//! served only from the configured directory (desk-shell/SR-005) with headers that forbid framing,
//! inline scripts and content-type sniffing (desk-shell/SR-003).

use std::path::Path;

use axum::Router;
use http::{HeaderName, HeaderValue, header};
use tower::ServiceBuilder;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;

/// The Content-Security-Policy of the desk.
pub const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; \
connect-src 'self'; font-src 'self'; object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

fn headers() -> [(HeaderName, HeaderValue); 4] {
    [
        (
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(CSP),
        ),
        (header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY")),
        (
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ),
        (
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        ),
    ]
}

/// Whether `dir` holds a built desk.
#[must_use]
pub fn is_desk(dir: &Path) -> bool {
    dir.join("index.html").is_file()
}

/// The desk routes: `/`, `/favicon.svg` and `/assets/*`, with security headers.
pub fn routes(dir: &Path) -> Router {
    let [a, b, c, d] = headers();
    let secured = ServiceBuilder::new()
        .layer(SetResponseHeaderLayer::overriding(a.0, a.1))
        .layer(SetResponseHeaderLayer::overriding(b.0, b.1))
        .layer(SetResponseHeaderLayer::overriding(c.0, c.1))
        .layer(SetResponseHeaderLayer::overriding(d.0, d.1));
    Router::new()
        .route_service("/", ServeFile::new(dir.join("index.html")))
        .route_service("/favicon.svg", ServeFile::new(dir.join("favicon.svg")))
        .nest_service("/assets", ServeDir::new(dir.join("assets")))
        .layer(secured)
}
