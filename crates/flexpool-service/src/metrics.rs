//! Metrics (OPS-1): a request counter and a duration histogram per method, route template and
//! status, and gauges the daemon registers, in the Prometheus text format under the
//! `flexpool_` prefix. Routes are templates (`/api/v1/flex/offers/{id}/send`), never paths, so
//! the label set stays bounded.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use axum::extract::{MatchedPath, Request};
use axum::middleware::Next;
use axum::response::Response;

/// The prefix of every metric.
pub const PREFIX: &str = "flexpool";

/// Histogram bounds in seconds (OpenTelemetry's HTTP server defaults).
pub const BUCKETS: [f64; 14] = [
    0.005, 0.01, 0.025, 0.05, 0.075, 0.1, 0.25, 0.5, 0.75, 1.0, 2.5, 5.0, 7.5, 10.0,
];

/// Labels and the value of one gauge sample.
pub type Sample = (Vec<(&'static str, String)>, f64);

/// A gauge read at scrape time.
pub type GaugeFn = Box<dyn Fn() -> Vec<Sample> + Send + Sync>;

#[derive(Default)]
struct Histogram {
    buckets: [u64; BUCKETS.len()],
    sum: f64,
    count: u64,
}

#[derive(Default)]
struct Registry {
    requests: BTreeMap<(String, String, u16), u64>,
    durations: BTreeMap<(String, String), Histogram>,
    gauges: Vec<(&'static str, &'static str, GaugeFn)>,
}

static REGISTRY: LazyLock<Mutex<Registry>> = LazyLock::new(Mutex::default);

fn registry() -> MutexGuard<'static, Registry> {
    REGISTRY.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Registers a gauge `flexpool_<name>` read at every scrape. A name registered again replaces
/// the earlier one (tests start several daemons in one process).
pub fn gauge(name: &'static str, help: &'static str, read: GaugeFn) {
    let mut r = registry();
    r.gauges.retain(|(n, _, _)| *n != name);
    r.gauges.push((name, help, read));
}

/// Middleware: counts and times every request by method, route template and status.
pub async fn record(request: Request, next: Next) -> Response {
    let method = request.method().as_str().to_owned();
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map_or_else(|| "unmatched".to_owned(), |m| m.as_str().to_owned());
    let start = Instant::now();
    let response = next.run(request).await;
    let secs = start.elapsed().as_secs_f64();
    let mut r = registry();
    *r.requests
        .entry((method.clone(), route.clone(), response.status().as_u16()))
        .or_default() += 1;
    let h = r.durations.entry((method, route)).or_default();
    for (i, le) in BUCKETS.iter().enumerate() {
        if secs <= *le {
            h.buckets[i] += 1;
        }
    }
    h.sum += secs;
    h.count += 1;
    response
}

fn escape(v: &str) -> String {
    v.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

fn labels(pairs: &[(&str, &str)]) -> String {
    let inner: Vec<String> = pairs
        .iter()
        .map(|(k, v)| format!("{k}=\"{}\"", escape(v)))
        .collect();
    format!("{{{}}}", inner.join(","))
}

/// Everything, in the Prometheus text exposition format (0.0.4).
#[must_use]
pub fn render(version: &str) -> String {
    let r = registry();
    let mut out = String::new();
    let _ = writeln!(out, "# HELP {PREFIX}_build_info The running build.");
    let _ = writeln!(out, "# TYPE {PREFIX}_build_info gauge");
    let _ = writeln!(
        out,
        "{PREFIX}_build_info{} 1",
        labels(&[("version", version)])
    );
    let _ = writeln!(
        out,
        "# HELP {PREFIX}_http_server_requests_total HTTP requests answered."
    );
    let _ = writeln!(out, "# TYPE {PREFIX}_http_server_requests_total counter");
    for ((method, route, status), n) in &r.requests {
        let l = labels(&[
            ("method", method),
            ("route", route),
            ("status", &status.to_string()),
        ]);
        let _ = writeln!(out, "{PREFIX}_http_server_requests_total{l} {n}");
    }
    let name = format!("{PREFIX}_http_server_request_duration_seconds");
    let _ = writeln!(out, "# HELP {name} Time to answer an HTTP request.");
    let _ = writeln!(out, "# TYPE {name} histogram");
    for ((method, route), h) in &r.durations {
        for (i, le) in BUCKETS.iter().enumerate() {
            let l = labels(&[
                ("method", method),
                ("route", route),
                ("le", &le.to_string()),
            ]);
            let _ = writeln!(out, "{name}_bucket{l} {}", h.buckets[i]);
        }
        let inf = labels(&[("method", method), ("route", route), ("le", "+Inf")]);
        let _ = writeln!(out, "{name}_bucket{inf} {}", h.count);
        let l = labels(&[("method", method), ("route", route)]);
        let _ = writeln!(out, "{name}_sum{l} {}", h.sum);
        let _ = writeln!(out, "{name}_count{l} {}", h.count);
    }
    for (gname, help, read) in &r.gauges {
        let _ = writeln!(out, "# HELP {PREFIX}_{gname} {help}");
        let _ = writeln!(out, "# TYPE {PREFIX}_{gname} gauge");
        for (pairs, value) in read() {
            let pairs: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (*k, v.as_str())).collect();
            let _ = writeln!(out, "{PREFIX}_{gname}{} {value}", labels(&pairs));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_escaped_and_gauges_render() {
        assert_eq!(labels(&[("a", "x\"y\\z")]), "{a=\"x\\\"y\\\\z\"}");
        gauge(
            "test_gauge",
            "A test.",
            Box::new(|| vec![(vec![("state", "failed".to_owned())], 2.0)]),
        );
        let text = render("0.0.0");
        assert!(text.contains("flexpool_build_info{version=\"0.0.0\"} 1"));
        assert!(text.contains("flexpool_test_gauge{state=\"failed\"} 2"));
    }
}
