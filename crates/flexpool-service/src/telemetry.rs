//! Logs and traces (OPS-1).
//!
//! - Logs go to stdout: `text` for people, `json` for log shipping, filtered by `log.level`
//!   (`LOG_FORMAT` and `RUST_LOG` feed those settings, see [`crate::config::ENV_ALIASES`]).
//! - Traces leave over OTLP/HTTP only when `OTEL_EXPORTER_OTLP_ENDPOINT` is set; the other
//!   `OTEL_EXPORTER_OTLP_*` variables configure the exporter. Without it no exporter exists.
//! - Only the spans named in [`EXPORTED`] leave: a request (method, route template, status) and
//!   a webhook delivery (event type, receiver key, status). Their fields are chosen where they are
//!   made, so no URL, secret or person reaches the collector (028-umbrella-train/SR-006).
//! - Each exported span's parent is the [`Trace`] flexpool already carries, so its trace id is the
//!   one in `traceparent` and in the CloudEvents a request leads to.
//! - Spans wait in the batch processor's bounded queue; a slow collector drops spans, never
//!   delays a request (028-umbrella-train/SR-007).

use opentelemetry::trace::{
    SpanContext, TraceContextExt as _, TraceFlags, TraceState, TracerProvider as _,
};
use opentelemetry::{Context, KeyValue};
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::trace::SdkTracerProvider;
use tracing_opentelemetry::OpenTelemetrySpanExt as _;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;
use tracing_subscriber::{EnvFilter, Layer as _};

use crate::trace::Trace;

static EXPORTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether spans are exported by this process (an exported span is only made then).
#[must_use]
pub fn exporting() -> bool {
    EXPORTING.load(std::sync::atomic::Ordering::Relaxed)
}

/// The variable that turns trace export on.
pub const OTLP_ENDPOINT: &str = "OTEL_EXPORTER_OTLP_ENDPOINT";

/// The span of an HTTP request.
pub const REQUEST_SPAN: &str = "request";
/// The span of one webhook delivery attempt.
pub const DELIVERY_SPAN: &str = "delivery";
/// The only spans exported.
pub const EXPORTED: &[&str] = &[REQUEST_SPAN, DELIVERY_SPAN];

/// What is flushed at exit; [`Telemetry::shutdown`] sends the spans still held.
#[derive(Debug)]
#[must_use = "shut it down at exit, or the last spans are lost"]
pub struct Telemetry {
    provider: Option<SdkTracerProvider>,
}

impl Telemetry {
    /// Whether spans are exported.
    #[must_use]
    pub const fn exporting(&self) -> bool {
        self.provider.is_some()
    }

    /// Exports the spans still held and stops the exporter.
    pub fn shutdown(self) {
        if let Some(provider) = self.provider
            && let Err(error) = provider.shutdown()
        {
            tracing::warn!(%error, "the trace exporter did not shut down cleanly");
        }
    }
}

fn exported(meta: &tracing::Metadata<'_>) -> bool {
    meta.is_span() && EXPORTED.contains(&meta.name())
}

/// Installs the global subscriber for `service`: logs as `format` (`text` or `json`) filtered by
/// `level`, and spans over OTLP when [`OTLP_ENDPOINT`] is set in `env`.
///
/// Safe to call more than once; later calls install nothing and export nothing (tests start
/// several daemons).
pub fn init(
    service: &'static str,
    format: &str,
    level: &str,
    env: &dyn Fn(&str) -> Option<String>,
) -> Telemetry {
    let filter = EnvFilter::try_new(level).unwrap_or_else(|_| EnvFilter::new("info"));
    // The exported spans are for the collector; a log line names its own fields.
    let logs = if format == "json" {
        tracing_subscriber::fmt::layer()
            .json()
            .with_current_span(true)
            .with_filter(filter)
            .boxed()
    } else {
        tracing_subscriber::fmt::layer()
            .compact()
            .with_filter(filter)
            .boxed()
    };
    let endpoint = env(OTLP_ENDPOINT).filter(|e| !e.trim().is_empty());
    let (provider, problem) = match &endpoint {
        Some(_) => match provider(service, None) {
            Ok(p) => (Some(p), None),
            Err(e) => (None, Some(e.to_string())),
        },
        None => (None, None),
    };
    let traces = provider.as_ref().map(|p| {
        tracing_opentelemetry::layer()
            .with_tracer(p.tracer(service))
            .with_location(false)
            .with_threads(false)
            .with_tracked_inactivity(false)
            .with_level(false)
            .with_target(false)
            .with_filter(filter_fn(exported))
    });
    if tracing_subscriber::registry()
        .with(logs)
        .with(traces)
        .try_init()
        .is_err()
    {
        return Telemetry { provider: None };
    }
    EXPORTING.store(provider.is_some(), std::sync::atomic::Ordering::Relaxed);
    if let Some(problem) = problem {
        tracing::warn!(error = %problem, "trace export is off: the OTLP exporter cannot be built");
    }
    if let Some(e) = endpoint.as_deref().filter(|e| plaintext_off_host(e)) {
        tracing::warn!(endpoint = %e, "spans leave this host unencrypted; use https:// for a collector elsewhere");
    }
    Telemetry { provider }
}

/// The pipeline; `endpoint` overrides the `OTEL_EXPORTER_OTLP_*` variables (tests only).
fn provider(
    service: &'static str,
    endpoint: Option<&str>,
) -> Result<SdkTracerProvider, opentelemetry_otlp::ExporterBuildError> {
    use opentelemetry_otlp::WithExportConfig as _;
    let mut exporter = opentelemetry_otlp::SpanExporter::builder().with_http();
    if let Some(endpoint) = endpoint {
        exporter = exporter.with_endpoint(endpoint);
    }
    let exporter = exporter.build()?;
    let resource = Resource::builder()
        .with_service_name(service)
        .with_attribute(KeyValue::new("service.namespace", "flexpool"))
        .with_attribute(KeyValue::new("service.version", env!("CARGO_PKG_VERSION")))
        .build();
    Ok(SdkTracerProvider::builder()
        .with_batch_exporter(exporter)
        .with_resource(resource)
        .build())
}

/// Whether `endpoint` is plain `http://` to a host other than loopback.
#[must_use]
pub fn plaintext_off_host(endpoint: &str) -> bool {
    let Some(rest) = endpoint.trim().strip_prefix("http://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = if let Some(v6) = host.strip_prefix('[') {
        v6.split(']').next().unwrap_or_default()
    } else {
        host.rsplit_once(':').map_or(host, |(h, _)| h)
    };
    !(host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback()))
}

/// The exported span of an HTTP request: method, route template and, once known, the status.
/// It takes the route template, never the path (a path can hold an id, 028-umbrella-train/SR-006).
#[must_use]
pub fn request_span(method: &http::Method, route: &str) -> tracing::Span {
    tracing::info_span!(
        "request",
        otel.name = format!("{method} {route}"),
        otel.kind = "server",
        http.request.method = %method,
        http.route = route,
        http.response.status_code = tracing::field::Empty,
    )
}

/// The exported span of one webhook delivery attempt: event type, the receiver's key (never its
/// URL) and the attempt; the status once known. No subject, no body (028-umbrella-train/SR-006).
#[must_use]
pub fn delivery_span(event_type: &str, receiver_key: &str, attempt: u32) -> tracing::Span {
    tracing::info_span!(
        "delivery",
        otel.name = format!("deliver {event_type}"),
        otel.kind = "client",
        cloudevents.event_type = event_type,
        receiver = receiver_key,
        attempt = attempt,
        http.response.status_code = tracing::field::Empty,
    )
}

/// Makes `trace` the parent of `span`, so the exported span joins the trace flexpool carries.
pub fn join(span: &tracing::Span, trace: &Trace) {
    let parent = SpanContext::new(
        opentelemetry::trace::TraceId::from_bytes(trace.trace_id),
        opentelemetry::trace::SpanId::from_bytes(trace.span_id),
        if trace.sampled {
            TraceFlags::SAMPLED
        } else {
            TraceFlags::default()
        },
        true,
        TraceState::default(),
    );
    let _ = span.set_parent(Context::new().with_remote_span_context(parent));
}

/// The id of `span` as exported, when it is: the span id to name in an outgoing `traceparent`.
#[must_use]
pub fn span_id(span: &tracing::Span) -> Option<[u8; 8]> {
    let id = span.context().span().span_context().span_id();
    (id != opentelemetry::trace::SpanId::INVALID).then(|| id.to_bytes())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "tests fail loudly")]
mod tests {
    use super::*;

    #[test]
    fn plaintext_is_flagged_only_off_the_host() {
        for off in [
            "http://collector.example:4318",
            "http://10.0.0.7:4318/v1/traces",
            "http://user@otel:4318",
        ] {
            assert!(plaintext_off_host(off), "{off}");
        }
        for fine in [
            "https://collector.example:4318",
            "http://localhost:4318",
            "http://127.0.0.1:4318",
            "http://[::1]:4318",
        ] {
            assert!(!plaintext_off_host(fine), "{fine}");
        }
    }

    #[test]
    fn only_requests_and_deliveries_are_exported() {
        assert_eq!(EXPORTED, &["request", "delivery"]);
    }

    /// Every field an exported span records, by span name.
    #[derive(Default, Clone)]
    struct Captured(std::sync::Arc<std::sync::Mutex<Vec<(String, String, String)>>>);

    impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Captured {
        fn on_new_span(
            &self,
            attrs: &tracing::span::Attributes<'_>,
            _: &tracing::span::Id,
            _: tracing_subscriber::layer::Context<'_, S>,
        ) {
            struct V<'a>(&'a Captured, &'static str);
            impl tracing::field::Visit for V<'_> {
                fn record_debug(&mut self, f: &tracing::field::Field, v: &dyn std::fmt::Debug) {
                    self.0.0.lock().unwrap().push((
                        self.1.to_owned(),
                        f.name().to_owned(),
                        format!("{v:?}"),
                    ));
                }
            }
            attrs.record(&mut V(self, attrs.metadata().name()));
        }
    }

    /// 028-umbrella-train/SR-006: a delivery to a URL with a token in its path, of an erasure confirmation,
    /// and a request to a path with an id: no span field holds the token, the path, the subject
    /// or the id — only the allowlisted fields exist.
    #[test]
    fn sr_006_exported_spans_carry_no_url_secret_or_person() {
        let captured = Captured::default();
        let subscriber = tracing_subscriber::registry().with(captured.clone());
        tracing::subscriber::with_default(subscriber, || {
            // flexpoold names a receiver by 16 hex of its URL's SHA-256 (`pager::receiver_key`).
            let url = "https://erasure.example/hooks/s3cr3t-t0ken";
            let key = "9f2c1e0a7b3d4c5e";
            assert!(!url.contains(key));
            let span = delivery_span("de.flexpool.erasure.confirmed", key, 3);
            span.record("http.response.status_code", 204);
            let method = http::Method::POST;
            let _r = request_span(&method, "/api/v1/flex/offers/{id}/send");
        });
        let fields = captured.0.lock().unwrap().clone();
        let names: Vec<_> = fields.iter().map(|(s, f, _)| format!("{s}.{f}")).collect();
        assert_eq!(
            names,
            [
                "delivery.otel.name",
                "delivery.otel.kind",
                "delivery.cloudevents.event_type",
                "delivery.receiver",
                "delivery.attempt",
                "request.otel.name",
                "request.otel.kind",
                "request.http.request.method",
                "request.http.route",
            ]
        );
        for (_, _, value) in &fields {
            for leak in ["s3cr3t", "t0ken", "/hooks", "erasure.example"] {
                assert!(!value.contains(leak), "{value} leaks {leak}");
            }
        }
    }

    #[test]
    fn with_the_endpoint_the_pipeline_builds() {
        let p = provider("flexpool-test", None).expect("an OTLP/HTTP exporter");
        let _ = p.shutdown();
    }

    /// 028-umbrella-train/SR-007: a collector that accepts and never answers costs a span its queue slot, not
    /// the request its time: 20,000 spans (ten times the queue) end without waiting.
    #[test]
    fn sr_007_a_silent_collector_never_delays_a_span() {
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/v1/traces", silent.local_addr().unwrap());
        let held = std::thread::spawn(move || {
            let conns: Vec<_> = silent.incoming().take(4).collect();
            std::thread::sleep(std::time::Duration::from_secs(30));
            drop(conns);
        });
        let p = provider("flexpool-test", Some(&endpoint)).unwrap();
        let layer = tracing_opentelemetry::layer().with_tracer(p.tracer("flexpool-test"));
        let subscriber = tracing_subscriber::registry().with(layer);
        let started = std::time::Instant::now();
        tracing::subscriber::with_default(subscriber, || {
            for _ in 0..20_000 {
                let _span = request_span(&http::Method::GET, "/api/v1/book/day-ahead").entered();
            }
        });
        let took = started.elapsed();
        assert!(took < std::time::Duration::from_secs(2), "{took:?}");
        // Shutting down would wait for the silent collector's timeout: not this test's subject.
        std::mem::forget(p);
        drop(held);
    }

    #[test]
    fn without_the_endpoint_no_exporter_is_built() {
        let t = init("flexpool-test", "text", "info", &|_| None);
        assert!(!t.exporting());
        t.shutdown();
    }
}
