//! W3C Trace Context (Level 1): the `traceparent` a request or an event belongs to.
//!
//! - An inbound request keeps its caller's `traceparent` when it parses; otherwise it starts a
//!   new trace with random ids. Either way the [`Trace`] is in the request's extensions and its
//!   trace id is on the request's log span, so a log line can be found from the caller's trace.
//! - An outbound call (a webhook) sends a new span of the same trace in its `traceparent`
//!   header, hop by hop.
//! - A CloudEvent's `traceparent` attribute carries the trace that **started** the chain and is
//!   never rewritten per hop (CloudEvents distributed-tracing extension).
//!
//! Only version `00` is read; anything else, uppercase hex or an all-zero id is no trace.

use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response;
use http::HeaderValue;

/// The request and response header.
pub const TRACEPARENT: &str = "traceparent";

/// A trace and the span within it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Trace {
    /// 16 bytes, never all zero.
    pub trace_id: [u8; 16],
    /// 8 bytes, never all zero.
    pub span_id: [u8; 8],
    /// Whether the caller sampled it (flag `01`).
    pub sampled: bool,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0_u8; N];
    // Without randomness the ids are derived from the clock; a trace id only has to be unique.
    if getrandom::fill(&mut bytes).is_err() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| d.as_nanos());
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = (nanos >> ((i % 16) * 8)) as u8 ^ (i as u8).wrapping_mul(31);
        }
    }
    if bytes.iter().all(|b| *b == 0) {
        bytes[N - 1] = 1;
    }
    bytes
}

impl Trace {
    /// A new trace with random ids, sampled.
    #[must_use]
    pub fn new() -> Self {
        Self {
            trace_id: random(),
            span_id: random(),
            sampled: true,
        }
    }

    /// A new span in the same trace, with a random id.
    #[must_use]
    pub fn child(&self) -> Self {
        Self {
            span_id: random(),
            ..*self
        }
    }

    /// The trace id as 32 lowercase hex digits.
    #[must_use]
    pub fn trace_id_hex(&self) -> String {
        hex(&self.trace_id)
    }

    /// `00-<trace-id>-<span-id>-<flags>`.
    #[must_use]
    pub fn traceparent(&self) -> String {
        format!(
            "00-{}-{}-{}",
            hex(&self.trace_id),
            hex(&self.span_id),
            if self.sampled { "01" } else { "00" }
        )
    }

    /// A `traceparent` as W3C Trace Context reads it; anything else is no trace.
    #[must_use]
    pub fn parse(header: &str) -> Option<Self> {
        let mut parts = header.trim().split('-');
        let (version, trace, span, flags) =
            (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        if version != "00" || parts.next().is_some() || flags.len() != 2 {
            return None;
        }
        fn bytes<const N: usize>(s: &str) -> Option<[u8; N]> {
            if s.len() != 2 * N
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                return None;
            }
            let mut out = [0_u8; N];
            for (i, b) in out.iter_mut().enumerate() {
                *b = u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok()?;
            }
            Some(out)
        }
        let trace_id: [u8; 16] = bytes(trace)?;
        let span_id: [u8; 8] = bytes(span)?;
        let [flags] = bytes::<1>(flags)?;
        (trace_id != [0; 16] && span_id != [0; 8]).then_some(Self {
            trace_id,
            span_id,
            sampled: flags & 1 == 1,
        })
    }
}

impl Default for Trace {
    fn default() -> Self {
        Self::new()
    }
}

/// Middleware: the request's [`Trace`], from its `traceparent` or new, into its extensions and
/// back into the header, so the log span below can name the trace id.
pub async fn propagate(mut request: Request, next: Next) -> Response {
    let trace = request
        .headers()
        .get(TRACEPARENT)
        .and_then(|v| v.to_str().ok())
        .and_then(Trace::parse)
        .unwrap_or_default();
    if let Ok(value) = HeaderValue::from_str(&trace.traceparent()) {
        request.headers_mut().insert(TRACEPARENT, value);
    }
    request.extensions_mut().insert(trace);
    if !crate::telemetry::exporting() {
        return next.run(request).await;
    }
    // The exported span names the route template only: a path can hold an id (028-umbrella-train/SR-006).
    let method = request.method().clone();
    let route = request
        .extensions()
        .get::<axum::extract::MatchedPath>()
        .map_or_else(|| "unmatched".to_owned(), |m| m.as_str().to_owned());
    let span = crate::telemetry::request_span(&method, &route);
    crate::telemetry::join(&span, &trace);
    let response = tracing::Instrument::instrument(next.run(request), span.clone()).await;
    span.record("http.response.status_code", response.status().as_u16());
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traceparent_is_read_and_written_as_w3c_says() {
        let w3c = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
        let t = Trace::parse(w3c).expect("the W3C example");
        assert_eq!(t.traceparent(), w3c);
        assert_eq!(t.trace_id_hex(), "4bf92f3577b34da6a3ce929d0e0e4736");
        for bad in [
            "01-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
            "00-00000000000000000000000000000000-00f067aa0ba902b7-01",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-0000000000000000-01",
            "00-4BF92F3577B34DA6A3CE929D0E0E4736-00f067aa0ba902b7-01",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-zz",
        ] {
            assert_eq!(Trace::parse(bad), None, "{bad}");
        }
        let child = t.child();
        assert_eq!(child.trace_id, t.trace_id);
        assert_ne!(child.span_id, t.span_id);
        assert_ne!(Trace::new().trace_id, Trace::new().trace_id);
    }
}
