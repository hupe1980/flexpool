//! flexpoold integration tests against a real socket (001 US-1, SC-005; 002 US-1).

#![allow(clippy::unwrap_used, reason = "tests fail loudly")]

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use axum::routing::{get, post};
use flexpool_service::http::{Limits, harden, serve};
use flexpool_service::problem::Internal;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

const DOCS: &str = "https://hupe1980.github.io/flexpool";

fn loopback_auth() -> flexpool_service::auth::AuthConfig {
    flexpool_service::auth::AuthConfig {
        trusted: flexpool_service::auth::parse_networks(flexpool_service::auth::LOOPBACK).unwrap(),
        ..Default::default()
    }
}

struct Daemon {
    addr: SocketAddr,
    stop: Option<oneshot::Sender<()>>,
    done: tokio::task::JoinHandle<bool>,
}

async fn start(limits: Limits) -> Daemon {
    let app = flexpoold::routes()
        .route(
            "/test/internal",
            get(|| async {
                Err::<(), Internal>(
                    std::io::Error::other("open /var/lib/flexpool/secret.key failed").into(),
                )
            }),
        )
        .route(
            "/test/panic",
            get(|| async { panic!("boom at src/secret.rs:12") }),
        )
        .route(
            "/test/slow",
            get(|| async {
                tokio::time::sleep(Duration::from_millis(800)).await;
                "done"
            }),
        )
        .route(
            "/test/echo",
            post(|body: String| async move { body.len().to_string() }),
        );
    let app = harden(app, limits, DOCS, std::sync::Arc::new(loopback_auth()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = oneshot::channel();
    let done = tokio::spawn(serve(listener, app, limits, async {
        let _ = rx.await;
    }));
    Daemon {
        addr,
        stop: Some(tx),
        done,
    }
}

/// Minimal HTTP/1.1 client: returns (status, headers+body text).
async fn request(addr: SocketAddr, method: &str, path: &str, body: &[u8]) -> (u16, String) {
    let mut s = TcpStream::connect(addr).await.unwrap();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    s.write_all(head.as_bytes()).await.unwrap();
    let _ = s.write_all(body).await;
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out).await;
    let text = String::from_utf8_lossy(&out).into_owned();
    let status = text
        .split(' ')
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    (status, text)
}

fn json_body(text: &str) -> serde_json::Value {
    serde_json::from_str(text.split("\r\n\r\n").nth(1).unwrap()).unwrap()
}

#[tokio::test]
async fn healthz_reports_ok_and_version() {
    let d = start(Limits::default()).await;
    let (status, text) = request(d.addr, "GET", "/healthz", b"").await;
    assert_eq!(status, 200);
    let body = json_body(&text);
    assert_eq!(body["status"], "ok");
    assert_eq!(body["version"], flexpoold::VERSION);
    assert!(text.to_ascii_lowercase().contains("x-request-id: "));
}

#[tokio::test]
async fn openapi_is_3_1_and_lists_every_route() {
    let d = start(Limits::default()).await;
    let (status, text) = request(d.addr, "GET", "/api/v1/openapi.json", b"").await;
    assert_eq!(status, 200);
    let doc = json_body(&text);
    assert_eq!(doc["openapi"], "3.1.0");
    assert!(doc["paths"]["/healthz"]["get"].is_object());
    assert!(doc["paths"]["/api/v1/openapi.json"]["get"].is_object());
}

/// Two schemas of one name overwrite each other in the document without a word: every `ToSchema`
/// type has its own name (or its own `#[schema(as = …)]`).
#[test]
fn every_schema_name_is_unique() {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    let mut names: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for f in files {
        let text = std::fs::read_to_string(&f).unwrap();
        let mut pending: Option<Option<String>> = None;
        for line in text.lines().map(str::trim) {
            if line.starts_with("#[derive(") && line.contains("ToSchema") {
                pending = Some(None);
            } else if let Some(alias) = line
                .strip_prefix("#[schema(as = ")
                .and_then(|r| r.split(')').next())
            {
                if let Some(p) = pending.as_mut() {
                    *p = Some(alias.to_owned());
                }
            } else if let Some(p) = pending.take_if(|_| {
                line.starts_with("pub struct ")
                    || line.starts_with("pub enum ")
                    || line.starts_with("pub(crate) struct ")
                    || line.starts_with("pub(crate) enum ")
                    || line.starts_with("struct ")
                    || line.starts_with("enum ")
            }) {
                let name = p.unwrap_or_else(|| {
                    line.split_whitespace()
                        .nth(if line.starts_with("pub") { 2 } else { 1 })
                        .unwrap()
                        .split(['<', '{', '('])
                        .next()
                        .unwrap()
                        .to_owned()
                });
                names
                    .entry(name)
                    .or_default()
                    .push(f.file_name().unwrap().to_string_lossy().into_owned());
            } else if pending.is_some() && !line.starts_with("#[") && !line.starts_with("///") {
                pending = None;
            }
        }
    }
    let twice: Vec<_> = names.iter().filter(|(_, f)| f.len() > 1).collect();
    assert!(twice.is_empty(), "schema names used twice: {twice:?}");
    assert!(
        names.len() > 100,
        "the scan finds the schemas: {}",
        names.len()
    );
}

#[test]
fn committed_openapi_matches_the_code() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../schemas/openapi/flexpoold.json"
    );
    let generated = serde_json::to_string_pretty(&flexpoold::openapi()).unwrap() + "\n";
    if std::env::var_os("UPDATE_OPENAPI").is_some() {
        std::fs::write(path, &generated).unwrap();
    }
    let committed = std::fs::read_to_string(path).unwrap_or_default();
    assert!(
        committed == generated,
        "schemas/openapi/flexpoold.json is stale — run `just openapi`"
    );
}

/// fahrplan/SR-003: the nomination is read by mako with a token; no agent gets it as a tool.
#[test]
fn the_nomination_is_no_mcp_tool() {
    let doc = serde_json::to_value(flexpoold::openapi()).unwrap();
    let op = &doc["paths"]["/api/v1/book/day-ahead/nomination"]["get"];
    assert!(op.is_object() && op.get("x-mcp").is_none(), "{op}");
}

#[tokio::test]
async fn unknown_path_and_wrong_method_are_problem_documents() {
    let d = start(Limits::default()).await;
    let (status, text) = request(d.addr, "GET", "/nope", b"").await;
    assert_eq!(status, 404);
    assert!(text.contains("content-type: application/problem+json"));
    let p = json_body(&text);
    assert_eq!(p["code"], "not-found");
    assert_eq!(p["type"], format!("{DOCS}/problems/not-found/"));
    let (status, text) = request(d.addr, "POST", "/healthz", b"").await;
    assert_eq!(status, 405);
    assert_eq!(json_body(&text)["code"], "method-not-allowed");
}

/// workspace/SR-002: internal detail is logged, never returned.
#[tokio::test]
async fn sr_002_internal_errors_and_panics_reveal_nothing() {
    let d = start(Limits::default()).await;
    for path in ["/test/internal", "/test/panic"] {
        let (status, text) = request(d.addr, "GET", path, b"").await;
        assert_eq!(status, 500, "{path}");
        let p = json_body(&text);
        assert_eq!(p["code"], "internal");
        assert!(p.get("detail").is_none());
        assert!(!text.contains("secret"), "{text}");
        assert!(!p["request_id"].as_str().unwrap().is_empty());
    }
}

/// Captured log output of this test binary (one global subscriber).
fn captured_logs() -> &'static std::sync::Mutex<Vec<u8>> {
    use std::sync::{Mutex, OnceLock};
    static LOGS: OnceLock<&'static Mutex<Vec<u8>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs: &'static Mutex<Vec<u8>> = Box::leak(Box::new(Mutex::new(Vec::new())));
        struct Sink(&'static Mutex<Vec<u8>>);
        impl std::io::Write for Sink {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let _ = tracing_subscriber::fmt()
            .json()
            .with_writer(move || Sink(logs))
            .try_init();
        logs
    })
}

/// workspace/SR-002: the internal detail is logged under the same request id, and only there.
#[tokio::test]
async fn sr_002_internal_detail_is_logged_with_the_request_id() {
    let logs = captured_logs();
    let d = start(Limits::default()).await;
    let (status, text) = request(d.addr, "GET", "/test/internal", b"").await;
    assert_eq!(status, 500);
    assert!(!text.contains("/var/lib/flexpool/secret.key"));
    let request_id = json_body(&text)["request_id"].as_str().unwrap().to_owned();
    let log = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
    // Other tests in this binary log too: look for this request's own line.
    let line = log
        .lines()
        .find(|l| {
            l.contains(&format!("\"request_id\":\"{request_id}\"")) && l.contains("\"detail\"")
        })
        .unwrap_or_else(|| {
            panic!("no log line carries request {request_id} with its detail:\n{log}")
        });
    assert!(line.contains("/var/lib/flexpool/secret.key"), "{line}");
}

/// workspace/SR-003: a 2 MiB body is refused with 413 and the daemon keeps answering.
#[tokio::test]
async fn sr_003_oversized_body_is_413() {
    let d = start(Limits::default()).await;
    let (status, text) = request(d.addr, "POST", "/test/echo", &vec![b'x'; 2 << 20]).await;
    assert_eq!(status, 413);
    assert_eq!(json_body(&text)["code"], "payload-too-large");
    assert_eq!(request(d.addr, "GET", "/healthz", b"").await.0, 200);
}

/// workspace/SR-003: a client dribbling headers is disconnected after the header-read timeout.
#[tokio::test]
async fn sr_003_slow_headers_are_cut_off() {
    let limits = Limits {
        header_read_timeout: Duration::from_secs(1),
        ..Limits::default()
    };
    let d = start(limits).await;
    let mut slow = TcpStream::connect(d.addr).await.unwrap();
    let started = Instant::now();
    let dribble = async {
        for byte in b"GET /healthz HTTP/1.1\r\nHost: localhost\r\n" {
            if slow.write_all(&[*byte]).await.is_err() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(5), dribble).await;
    let mut buf = [0u8; 256];
    let n = tokio::time::timeout(Duration::from_secs(3), slow.read(&mut buf)).await;
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(
        matches!(n, Ok(Ok(_)) | Ok(Err(_))),
        "connection was not closed"
    );
    assert_eq!(request(d.addr, "GET", "/healthz", b"").await.0, 200);
}

/// workspace/SR-003: in-flight requests beyond the limit get 503 instead of queueing.
#[tokio::test]
async fn sr_003_overload_is_503() {
    let limits = Limits {
        max_in_flight: 1,
        ..Limits::default()
    };
    let d = start(limits).await;
    let busy = tokio::spawn(request(d.addr, "GET", "/test/slow", b""));
    tokio::time::sleep(Duration::from_millis(150)).await;
    let (status, text) = request(d.addr, "GET", "/healthz", b"").await;
    assert_eq!(status, 503);
    assert_eq!(json_body(&text)["code"], "overloaded");
    assert_eq!(busy.await.unwrap().0, 200);
}

/// SC-005: shutdown lets an in-flight request finish and returns within the grace period.
#[tokio::test]
async fn sc_005_graceful_shutdown_drains_in_time() {
    let mut d = start(Limits {
        shutdown_grace: Duration::from_secs(10),
        ..Limits::default()
    })
    .await;
    let inflight = tokio::spawn(request(d.addr, "GET", "/test/slow", b""));
    tokio::time::sleep(Duration::from_millis(100)).await;
    let started = Instant::now();
    d.stop.take().unwrap().send(()).unwrap();
    let drained = tokio::time::timeout(Duration::from_secs(10), &mut d.done)
        .await
        .unwrap()
        .unwrap();
    assert!(drained);
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(inflight.await.unwrap().0, 200);
    assert!(
        TcpStream::connect(d.addr).await.is_err(),
        "still accepting after shutdown"
    );
}

/// Edge case: a port already in use is refused with exit code 3.
#[test]
fn port_in_use_exits_3() {
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = taken.local_addr().unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_flexpoold"))
        .env("FLEXPOOL_HTTP_LISTEN", addr.to_string())
        .env_remove("FLEXPOOL_CONFIG")
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Edge case: a named configuration file that does not exist is a problem (exit 2).
#[test]
fn missing_named_config_exits_2() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_flexpoold"))
        .args(["--config", "/nonexistent/flexpoold.toml", "check-config"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot read the configuration file"));
}

// ── 002: sandbox mode ─────────────────────────────────────────────────────

mod sandbox {
    use super::*;
    use flexpool_rules::RuleBook;
    use flexpool_service::config::{SERVICE_SCHEMA, ServiceConfig, resolve};
    use flexpool_sim::{Replay, Scenario};
    use flexpoold::sandbox::{Sandbox, contained};

    async fn start_sandbox(day: &str) -> Daemon {
        let scenario = Scenario::parse(&format!(
            "name = \"t\"\nday = \"{day}\"\n[market]\nsource = \"synthetic\"\nseed = 7\n"
        ))
        .unwrap();
        let replay = Replay::new(
            scenario,
            RuleBook::bundled().unwrap(),
            &flexpool_sim::Files::default(),
        )
        .unwrap();
        let config =
            ServiceConfig::from_resolved(&resolve(SERVICE_SCHEMA, None, Vec::new()).unwrap());
        let app = flexpoold::router(
            &config,
            flexpoold::Parts {
                sandbox: Some(Sandbox::new(replay)),
                ..Default::default()
            },
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = oneshot::channel();
        let done = tokio::spawn(serve(listener, app, Limits::default(), async {
            let _ = rx.await;
        }));
        Daemon {
            addr,
            stop: Some(tx),
            done,
        }
    }

    async fn post_json(addr: SocketAddr, path: &str, body: &str) -> (u16, String) {
        let mut s = TcpStream::connect(addr).await.unwrap();
        let head = format!(
            "POST {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        s.write_all(head.as_bytes()).await.unwrap();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out).await;
        let text = String::from_utf8_lossy(&out).into_owned();
        let status = text
            .split(' ')
            .nth(1)
            .and_then(|c| c.parse().ok())
            .unwrap_or(0);
        (status, text)
    }

    /// market-replay/SR-001: without a scenario the clock does not exist.
    #[tokio::test]
    async fn sr_001_no_scenario_no_clock() {
        let d = start(Limits::default()).await;
        let (status, _) = post_json(
            d.addr,
            "/api/v1/sandbox/clock/advance",
            r#"{"to":"next-gate"}"#,
        )
        .await;
        assert_eq!(status, 404);
    }

    #[tokio::test]
    async fn prices_are_too_early_then_appear_after_publication() {
        let d = start_sandbox("2025-10-02").await;
        let (status, text) = request(
            d.addr,
            "GET",
            "/api/v1/market/day-ahead/prices?day=2025-10-02",
            b"",
        )
        .await;
        assert_eq!(status, 425);
        let p = json_body(&text);
        assert_eq!(p["code"], "not-yet-known");
        assert!(
            p["detail"]
                .as_str()
                .unwrap()
                .contains("published at 2025-10-01T10:57:00Z"),
            "{p}"
        );
        assert!(text.contains("x-flexpool-sandbox: true"));

        let (status, text) = post_json(
            d.addr,
            "/api/v1/sandbox/clock/advance",
            r#"{"to":"next-gate"}"#,
        )
        .await;
        assert_eq!(status, 200);
        let moved = json_body(&text);
        assert_eq!(moved["now"], "2025-10-01T10:00:00Z");
        assert_eq!(moved["fired"][0]["kind"], "gate-closed");
        assert_eq!(moved["fired"][0]["id"], "da.gate");

        post_json(
            d.addr,
            "/api/v1/sandbox/clock/advance",
            r#"{"to":"next-gate"}"#,
        )
        .await;
        let (status, text) = request(
            d.addr,
            "GET",
            "/api/v1/market/day-ahead/prices?day=2025-10-02",
            b"",
        )
        .await;
        assert_eq!(status, 200);
        let da = json_body(&text);
        assert_eq!(da["mtu_minutes"], 15);
        assert_eq!(da["prices"].as_array().unwrap().len(), 96);
        assert_eq!(da["unit"], "EUR/MWh");
        assert_eq!(da["mtu_rule"]["status"], "checked");
    }

    #[tokio::test]
    async fn before_the_go_live_prices_are_hourly() {
        let d = start_sandbox("2025-09-30").await;
        post_json(
            d.addr,
            "/api/v1/sandbox/clock/advance",
            r#"{"to":"2025-09-29T13:00:00+02:00"}"#,
        )
        .await;
        let (_, text) = request(
            d.addr,
            "GET",
            "/api/v1/market/day-ahead/prices?day=2025-09-30",
            b"",
        )
        .await;
        assert_eq!(json_body(&text)["prices"].as_array().unwrap().len(), 24);
    }

    #[tokio::test]
    async fn bad_moves_and_bad_requests_are_invalid_request_with_detail() {
        let d = start_sandbox("2025-10-02").await;
        let (status, text) = post_json(
            d.addr,
            "/api/v1/sandbox/clock/advance",
            r#"{"to":"2020-01-01T00:00:00Z"}"#,
        )
        .await;
        assert_eq!(status, 400);
        assert!(
            json_body(&text)["detail"]
                .as_str()
                .unwrap()
                .contains("only moves forward")
        );
        let (status, text) = post_json(
            d.addr,
            "/api/v1/sandbox/clock/advance",
            r#"{"to":"tomorrow"}"#,
        )
        .await;
        assert_eq!(
            (status, json_body(&text)["code"].as_str().unwrap()),
            (400, "invalid-request")
        );
        let (status, text) = post_json(d.addr, "/api/v1/sandbox/clock/advance", "not json").await;
        assert_eq!(
            (status, json_body(&text)["code"].as_str().unwrap()),
            (400, "invalid-request")
        );
        let (status, text) = request(
            d.addr,
            "GET",
            "/api/v1/market/day-ahead/prices?day=2030-01-01",
            b"",
        )
        .await;
        assert_eq!(
            (status, json_body(&text)["code"].as_str().unwrap()),
            (400, "invalid-request")
        );
    }

    /// market-replay/SR-001: scenario mode refuses a non-loopback address unless explicitly allowed.
    #[test]
    fn sr_001_scenario_mode_refuses_non_loopback_without_allow_remote() {
        let scenario = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/scenarios/demo.toml"
        );
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_flexpoold"))
            .env("FLEXPOOL_HTTP_LISTEN", "0.0.0.0:0")
            .env("FLEXPOOL_SANDBOX_SCENARIO", scenario)
            .env_remove("FLEXPOOL_SANDBOX_ALLOW_REMOTE")
            .env_remove("FLEXPOOL_CONFIG")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&out.stderr).contains("sandbox.allow_remote"));
    }

    /// US2/AC1: an unknown key, a malformed date and a missing data file are all reported.
    #[test]
    fn every_scenario_problem_is_reported_in_one_run() {
        let dir = tempfile::tempdir().unwrap();
        let scenario = dir.path().join("s.toml");
        std::fs::write(&scenario, "name = \"x\"\nday = \"2025-02-30\"\ncolour = \"red\"\n[market]\nsource = \"file\"\nfile = \"missing.csv\"\n").unwrap();
        let problems = flexpoold::sandbox::load(&scenario).unwrap_err();
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert!(problems.iter().any(|p| p.starts_with("colour")));
        assert!(problems.iter().any(|p| p.starts_with("day")));
        assert!(
            problems
                .iter()
                .any(|p| p.starts_with("market.file") && p.contains("missing.csv"))
        );
    }

    /// Edge case: a move past the end stops at the end and says so.
    #[tokio::test]
    async fn advancing_past_the_end_stops_and_says_so() {
        let d = start_sandbox("2025-10-02").await;
        let (_, text) = post_json(
            d.addr,
            "/api/v1/sandbox/clock/advance",
            r#"{"to":"2030-01-01T00:00:00Z"}"#,
        )
        .await;
        let moved = json_body(&text);
        assert_eq!(moved["now"], "2025-10-02T22:00:00Z");
        assert_eq!(moved["finished"], true);
        let (_, text) = request(d.addr, "GET", "/api/v1/sandbox/clock", b"").await;
        assert_eq!(json_body(&text)["finished"], true);
        assert!(json_body(&text)["next"].is_null());
    }

    /// desk-shell/SR-002: a cross-site simple request (text/plain) cannot move the clock.
    #[tokio::test]
    async fn sr_002_text_plain_cannot_move_the_clock() {
        let d = start_sandbox("2025-10-02").await;
        let mut s = TcpStream::connect(d.addr).await.unwrap();
        let body = r#"{"to":"next-gate"}"#;
        let req = format!(
            "POST /api/v1/sandbox/clock/advance HTTP/1.1\r\nHost: localhost\r\nOrigin: https://evil.example\r\nContent-Type: text/plain\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        s.write_all(req.as_bytes()).await.unwrap();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out).await;
        let text = String::from_utf8_lossy(&out).into_owned();
        // Refused twice over: the foreign origin first (DNS-rebinding guard), and without an
        // Origin header the body type.
        assert!(text.starts_with("HTTP/1.1 400"), "{text}");
        assert_eq!(json_body(&text)["code"], "invalid-request");
        let mut s = TcpStream::connect(d.addr).await.unwrap();
        s.write_all(
            req.replace("Origin: https://evil.example\r\n", "")
                .as_bytes(),
        )
        .await
        .unwrap();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out).await;
        assert!(String::from_utf8_lossy(&out).starts_with("HTTP/1.1 415"));
        assert!(
            !text
                .to_ascii_lowercase()
                .contains("access-control-allow-origin")
        );
        let (_, clock) = request(d.addr, "GET", "/api/v1/sandbox/clock", b"").await;
        assert_eq!(
            json_body(&clock)["now"],
            "2025-10-01T08:00:00Z",
            "the clock moved"
        );
    }

    /// market-replay/SR-003: data files stay inside the scenario's directory and under 16 MiB.
    #[test]
    fn sr_003_data_paths_are_contained_and_capped() {
        let dir = tempfile::tempdir().unwrap();
        let scenario = dir.path().join("s.toml");
        for bad in ["../x.csv", "/etc/passwd", "sub/../../x.csv"] {
            assert!(
                contained(&scenario, std::path::Path::new(bad)).is_err(),
                "{bad}"
            );
        }
        assert!(contained(&scenario, std::path::Path::new("data/day.csv")).is_ok());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc/hosts", dir.path().join("link.csv")).unwrap();
            assert!(contained(&scenario, std::path::Path::new("link.csv")).is_err());
        }
        let big = dir.path().join("big.csv");
        std::fs::File::create(&big)
            .unwrap()
            .set_len(17 * 1024 * 1024)
            .unwrap();
        std::fs::write(
            &scenario,
            "name = \"b\"\nday = \"2025-10-02\"\n[market]\nsource = \"file\"\nfile = \"big.csv\"\n",
        )
        .unwrap();
        let problems = flexpoold::sandbox::load(&scenario).unwrap_err();
        assert!(problems[0].contains("limit"), "{problems:?}");
    }
}

// ── 003: desk serving ─────────────────────────────────────────────────────

mod desk {
    use super::*;
    use flexpool_service::config::{SERVICE_SCHEMA, ServiceConfig, resolve};

    /// A daemon serving a desk directory; returns the daemon and the directory (kept alive).
    async fn start_desk() -> (Daemon, tempfile::TempDir) {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("secret.txt"), "TOP-SECRET").unwrap();
        let desk = root.path().join("desk");
        std::fs::create_dir_all(desk.join("assets")).unwrap();
        std::fs::write(
            desk.join("index.html"),
            "<!doctype html><title>desk</title>",
        )
        .unwrap();
        std::fs::write(desk.join("favicon.svg"), "<svg/>").unwrap();
        std::fs::write(desk.join("assets/app.js"), "console.log(1)").unwrap();
        let config =
            ServiceConfig::from_resolved(&resolve(SERVICE_SCHEMA, None, Vec::new()).unwrap());
        let app = flexpoold::router(
            &config,
            flexpoold::Parts {
                desk_dir: Some(&desk),
                ..Default::default()
            },
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = oneshot::channel();
        let done = tokio::spawn(serve(listener, app, Limits::default(), async {
            let _ = rx.await;
        }));
        (
            Daemon {
                addr,
                stop: Some(tx),
                done,
            },
            root,
        )
    }

    /// desk-shell/SR-003: the desk and its deep links carry the four security headers.
    #[tokio::test]
    async fn sr_003_desk_responses_carry_security_headers() {
        let (d, _root) = start_desk().await;
        for path in [
            "/",
            "/?view=timeline&day=2025-10-02&lang=en",
            "/assets/app.js",
        ] {
            let (status, text) = request(d.addr, "GET", path, b"").await;
            assert_eq!(status, 200, "{path}");
            let lower = text.to_ascii_lowercase();
            assert!(
                lower.contains("content-security-policy: default-src 'self'; script-src 'self';"),
                "{path}: {text}"
            );
            assert!(lower.contains("frame-ancestors 'none'"));
            assert!(lower.contains("x-frame-options: deny"));
            assert!(lower.contains("x-content-type-options: nosniff"));
            assert!(lower.contains("referrer-policy: no-referrer"));
        }
    }

    /// desk-shell/SR-005: nothing outside the desk directory is served.
    #[tokio::test]
    async fn sr_005_traversal_never_reaches_files_outside_the_desk() {
        let (d, _root) = start_desk().await;
        for path in [
            "/../secret.txt",
            "/%2e%2e/secret.txt",
            "/assets/../../secret.txt",
            "/assets/%2e%2e/%2e%2e/secret.txt",
        ] {
            let (_, text) = request(d.addr, "GET", path, b"").await;
            assert!(!text.contains("TOP-SECRET"), "{path} leaked: {text}");
        }
    }

    #[tokio::test]
    async fn unknown_api_paths_stay_problem_documents_with_a_desk() {
        let (d, _root) = start_desk().await;
        let (status, text) = request(d.addr, "GET", "/api/v1/nope", b"").await;
        assert_eq!(status, 404);
        assert_eq!(json_body(&text)["code"], "not-found");
    }

    /// desk-shell/SR-002: no response carries CORS permission.
    #[tokio::test]
    async fn sr_002_no_cors_permission_on_any_response() {
        let (d, _root) = start_desk().await;
        let mut s = TcpStream::connect(d.addr).await.unwrap();
        s.write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\nOrigin: https://evil.example\r\nConnection: close\r\n\r\n").await.unwrap();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out).await;
        assert!(
            !String::from_utf8_lossy(&out)
                .to_ascii_lowercase()
                .contains("access-control-allow-origin")
        );
    }

    #[test]
    fn a_desk_dir_without_index_is_a_configuration_problem() {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_flexpoold"))
            .args(["check-config"])
            .env("FLEXPOOL_DESK_DIR", "/nonexistent-desk")
            .env_remove("FLEXPOOL_CONFIG")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&out.stderr).contains("desk.dir"));
    }
}

// ── 004: portfolio and authentication ─────────────────────────────────────

mod portfolio {
    use super::*;
    use flexpool_service::auth::{AuthConfig, hash_hex, parse_hashes};
    use flexpool_service::config::{SERVICE_SCHEMA, ServiceConfig, resolve};

    const TOKEN: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0";

    fn demo() -> std::sync::Arc<flexpool_portfolio::Portfolio> {
        let dir = std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/portfolios/demo"
        ));
        std::sync::Arc::new(flexpoold::portfolio::load(dir).unwrap().0)
    }

    /// A daemon with the demo portfolio; `trusted` decides whether loopback is trusted.
    async fn start_with(auth: AuthConfig, portfolio: bool) -> Daemon {
        let mut config =
            ServiceConfig::from_resolved(&resolve(SERVICE_SCHEMA, None, Vec::new()).unwrap());
        config.auth = std::sync::Arc::new(auth);
        let parts = flexpoold::Parts {
            portfolio: portfolio.then(demo),
            ..Default::default()
        };
        let app = flexpoold::router(&config, parts);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = oneshot::channel();
        let done = tokio::spawn(serve(listener, app, Limits::default(), async {
            let _ = rx.await;
        }));
        Daemon {
            addr,
            stop: Some(tx),
            done,
        }
    }

    fn remote_only() -> AuthConfig {
        // No trusted networks: the loopback test client counts as remote.
        AuthConfig {
            token_hashes: parse_hashes(&hash_hex(TOKEN)).unwrap(),
            ..Default::default()
        }
    }

    async fn get(addr: SocketAddr, path: &str, headers: &[(&str, &str)]) -> (u16, String) {
        let mut s = TcpStream::connect(addr).await.unwrap();
        let extra: String = headers
            .iter()
            .map(|(k, v)| format!("{k}: {v}\r\n"))
            .collect();
        s.write_all(
            format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n{extra}Connection: close\r\n\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out).await;
        let text = String::from_utf8_lossy(&out).into_owned();
        (
            text.split(' ')
                .nth(1)
                .and_then(|c| c.parse().ok())
                .unwrap_or(0),
            text,
        )
    }

    /// portfolio/SR-001: remote clients need a valid token; the 401 reveals nothing.
    #[tokio::test]
    async fn sr_001_remote_requests_need_a_valid_token() {
        let d = start_with(remote_only(), true).await;
        let (status, text) = get(d.addr, "/api/v1/portfolio", &[]).await;
        assert_eq!(status, 401);
        assert_eq!(json_body(&text)["code"], "unauthorized");
        assert!(
            text.to_ascii_lowercase()
                .contains("www-authenticate: bearer")
        );
        assert!(
            !text.contains("nord") && !text.contains("haushalte"),
            "{text}"
        );
        assert_eq!(
            get(
                d.addr,
                "/api/v1/assets",
                &[("Authorization", "Bearer wrong")]
            )
            .await
            .0,
            401
        );
        let bearer = format!("Bearer {TOKEN}");
        let (status, text) = get(d.addr, "/api/v1/portfolio", &[("Authorization", &bearer)]).await;
        assert_eq!(status, 200, "{text}");
        assert_eq!(
            get(d.addr, "/healthz", &[]).await.0,
            200,
            "health stays open"
        );
    }

    /// portfolio/SR-001: listening beyond loopback without tokens or explicit trust is refused.
    #[test]
    fn sr_001_non_loopback_without_tokens_is_refused() {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_flexpoold"))
            .args(["check-config"])
            .env("FLEXPOOL_HTTP_LISTEN", "0.0.0.0:8380")
            .env_remove("FLEXPOOL_CONFIG")
            .env_remove("FLEXPOOL_AUTH_TOKEN_HASHES")
            .env_remove("FLEXPOOL_AUTH_TRUSTED_NETWORKS")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&out.stderr).contains("auth.token_hashes"));
    }

    /// portfolio/SR-002: check-config never prints a token hash.
    #[test]
    fn sr_002_token_hashes_are_redacted() {
        let hash = hash_hex(TOKEN);
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_flexpoold"))
            .args(["check-config"])
            .env("FLEXPOOL_AUTH_TOKEN_HASHES", &hash)
            .env_remove("FLEXPOOL_CONFIG")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            !text.contains(&hash) && text.contains("‹redacted›"),
            "{text}"
        );
    }

    /// portfolio/SR-002: the bearer token never reaches the log.
    #[tokio::test]
    async fn sr_002_the_token_is_never_logged() {
        let logs = captured_logs();
        let d = start_with(remote_only(), true).await;
        get(
            d.addr,
            "/api/v1/nope",
            &[("Authorization", &format!("Bearer {TOKEN}"))],
        )
        .await;
        let log = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
        assert!(!log.contains(TOKEN));
    }

    /// portfolio/SR-003: a forwarded request from loopback is remote unless the proxy vouches for it.
    #[tokio::test]
    async fn sr_003_forwarded_requests_are_remote_unless_the_proxy_vouches() {
        let trusted =
            flexpool_service::auth::parse_networks(flexpool_service::auth::LOOPBACK).unwrap();
        let d = start_with(
            AuthConfig {
                trusted: trusted.clone(),
                ..Default::default()
            },
            true,
        )
        .await;
        assert_eq!(
            get(d.addr, "/api/v1/portfolio", &[]).await.0,
            200,
            "plain loopback is trusted"
        );
        assert_eq!(
            get(
                d.addr,
                "/api/v1/portfolio",
                &[("X-Forwarded-For", "203.0.113.7")]
            )
            .await
            .0,
            401
        );
        assert_eq!(
            get(
                d.addr,
                "/api/v1/portfolio",
                &[("Forwarded", "for=203.0.113.7")]
            )
            .await
            .0,
            401
        );
        let proxied = AuthConfig {
            trusted,
            proxy_user_header: Some(http::HeaderName::from_static("x-forwarded-user")),
            ..Default::default()
        };
        let d = start_with(proxied, true).await;
        let headers = [
            ("X-Forwarded-For", "203.0.113.7"),
            ("X-Forwarded-User", "alice"),
        ];
        assert_eq!(get(d.addr, "/api/v1/portfolio", &headers).await.0, 200);
        // The proxy header from an untrusted peer counts for nothing.
        let d = start_with(
            AuthConfig {
                proxy_user_header: Some(http::HeaderName::from_static("x-forwarded-user")),
                ..Default::default()
            },
            true,
        )
        .await;
        assert_eq!(
            get(
                d.addr,
                "/api/v1/portfolio",
                &[("X-Forwarded-User", "alice")]
            )
            .await
            .0,
            401
        );
    }

    /// portfolio/SR-005: page size and search text are bounded.
    #[tokio::test]
    async fn sr_005_queries_are_bounded() {
        let d = start(Limits::default()).await;
        drop(d);
        let d = start_with(
            AuthConfig {
                trusted: flexpool_service::auth::parse_networks("127.0.0.1/32").unwrap(),
                ..Default::default()
            },
            true,
        )
        .await;
        let (status, text) = get(d.addr, "/api/v1/assets?limit=10000", &[]).await;
        assert_eq!(
            (status, json_body(&text)["code"].as_str().unwrap()),
            (400, "invalid-request")
        );
        let long = "x".repeat(65);
        assert_eq!(
            get(d.addr, &format!("/api/v1/assets?q={long}"), &[])
                .await
                .0,
            400
        );
    }

    /// portfolio/SR-005: a portfolio file over 64 MiB is refused before it is parsed.
    #[test]
    fn sr_005_oversized_portfolio_files_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("portfolio.toml"), "").unwrap();
        // Sparse: 64 MiB + 1 byte on paper, nothing on disk.
        std::fs::File::create(dir.path().join("assets.csv"))
            .unwrap()
            .set_len(flexpoold::portfolio::MAX_FILE_BYTES + 1)
            .unwrap();
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_flexpoold"))
            .env("FLEXPOOL_PORTFOLIO_DIR", dir.path())
            .env("FLEXPOOL_HTTP_LISTEN", "127.0.0.1:0")
            .env_remove("FLEXPOOL_CONFIG")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("assets.csv"), "{err}");
    }

    #[tokio::test]
    async fn the_portfolio_is_summarised_listed_and_detailed() {
        let d = start_with(
            AuthConfig {
                trusted: flexpool_service::auth::parse_networks("127.0.0.1/32").unwrap(),
                ..Default::default()
            },
            true,
        )
        .await;
        let (status, text) = get(d.addr, "/api/v1/portfolio", &[]).await;
        assert_eq!(status, 200);
        let s = json_body(&text);
        assert_eq!(s["assets"], 400);
        assert_eq!(s["pools"].as_array().unwrap().len(), 2);
        let (_, text) = get(d.addr, "/api/v1/assets?pool=nord&kind=battery&limit=5", &[]).await;
        let page = json_body(&text);
        assert_eq!(page["items"].as_array().unwrap().len(), 5);
        assert!(page["next"].is_string());
        let (_, text) = get(d.addr, "/api/v1/assets/bess-hamburg-1", &[]).await;
        let detail = json_body(&text);
        assert_eq!(detail["pool"]["id"], "nord");
        assert_eq!(detail["slices"].as_array().unwrap().len(), 2);
        let (status, text) = get(d.addr, "/api/v1/assets/nope", &[]).await;
        assert_eq!(
            (status, json_body(&text)["code"].as_str().unwrap()),
            (404, "not-found")
        );
    }

    #[tokio::test]
    async fn without_a_portfolio_the_endpoints_say_how_to_configure_one() {
        let d = start_with(
            AuthConfig {
                trusted: flexpool_service::auth::parse_networks("127.0.0.1/32").unwrap(),
                ..Default::default()
            },
            false,
        )
        .await;
        let (status, text) = get(d.addr, "/api/v1/portfolio", &[]).await;
        assert_eq!(status, 404);
        assert!(
            json_body(&text)["detail"]
                .as_str()
                .unwrap()
                .contains("portfolio.dir")
        );
    }

    /// portfolio/SR-004: flexpoold refuses to start with a broken portfolio.
    #[test]
    fn sr_004_a_broken_portfolio_stops_the_daemon() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("portfolio.toml"), "[[pool]]\nid = \"p\"\n").unwrap();
        std::fs::write(dir.path().join("assets.csv"), "id,kind,technical_unit,owner,rated_kw,energy_kwh,malo,sr_id,tr_id\na,pv,nope,nobody,1,,,,\n").unwrap();
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_flexpoold"))
            .env("FLEXPOOL_PORTFOLIO_DIR", dir.path())
            .env("FLEXPOOL_HTTP_LISTEN", "127.0.0.1:0")
            .env_remove("FLEXPOOL_CONFIG")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            err.contains("assets.csv:2 [technical_unit]") && err.contains("[owner]"),
            "{err}"
        );
    }
}

mod asset_edge {
    use super::*;
    use flexpool_service::auth::{AuthConfig, hash_hex, parse_hashes};
    use flexpool_service::config::{SERVICE_SCHEMA, ServiceConfig, resolve};

    const DEMO: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/portfolios/demo"
    );

    fn demo() -> std::sync::Arc<flexpool_portfolio::Portfolio> {
        std::sync::Arc::new(
            flexpoold::portfolio::load(std::path::Path::new(DEMO))
                .unwrap()
                .0,
        )
    }

    /// The demo day (clock at 2025-10-01 10:00 Berlin) with one asset offline 09:00–11:00 and one
    /// stuck from 09:50.
    const FAULTS: &str = r#"name = "faults"
day  = "2025-10-02"
[market]
source = "synthetic"
seed   = 7
[[fault]]
asset = "bess-hamburg-1"
kind  = "offline"
from  = "2025-10-01T09:00:00+02:00"
to    = "2025-10-01T11:00:00+02:00"
[[fault]]
asset = "bess-hamburg-2"
kind  = "stuck"
from  = "2025-10-01T09:50:00+02:00"
to    = "2025-10-01T12:00:00+02:00"
"#;

    async fn start(auth: AuthConfig, scenario: Option<&str>) -> Daemon {
        let mut config =
            ServiceConfig::from_resolved(&resolve(SERVICE_SCHEMA, None, Vec::new()).unwrap());
        config.auth = std::sync::Arc::new(auth);
        let sandbox = scenario.map(|text| {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("s.toml");
            std::fs::write(&path, text).unwrap();
            flexpoold::sandbox::Sandbox::new(flexpoold::sandbox::load(&path).unwrap())
        });
        let app = flexpoold::router(
            &config,
            flexpoold::Parts {
                sandbox,
                portfolio: Some(demo()),
                ..Default::default()
            },
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = oneshot::channel();
        let done = tokio::spawn(serve(listener, app, Limits::default(), async {
            let _ = rx.await;
        }));
        Daemon {
            addr,
            stop: Some(tx),
            done,
        }
    }

    fn trusted() -> AuthConfig {
        AuthConfig {
            trusted: flexpool_service::auth::parse_networks("127.0.0.1/32").unwrap(),
            ..Default::default()
        }
    }

    async fn get(addr: SocketAddr, path: &str, headers: &[(&str, &str)]) -> (u16, String) {
        let mut s = TcpStream::connect(addr).await.unwrap();
        let extra: String = headers
            .iter()
            .map(|(k, v)| format!("{k}: {v}\r\n"))
            .collect();
        s.write_all(
            format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n{extra}Connection: close\r\n\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out).await;
        let text = String::from_utf8_lossy(&out).into_owned();
        (
            text.split(' ')
                .nth(1)
                .and_then(|c| c.parse().ok())
                .unwrap_or(0),
            text,
        )
    }

    async fn json(addr: SocketAddr, path: &str) -> serde_json::Value {
        let (status, text) = get(addr, path, &[]).await;
        assert_eq!(status, 200, "{path}: {text}");
        json_body(&text)
    }

    /// US1/AC1: telemetry is as of the test clock — the day's quarters stop at now.
    #[tokio::test]
    async fn telemetry_is_as_of_the_test_clock_and_never_later() {
        let d = start(trusted(), Some(FAULTS)).await;
        let clock = json(d.addr, "/api/v1/sandbox/clock").await;
        let t = json(d.addr, "/api/v1/assets/pv-sued-1/telemetry").await;
        assert_eq!(t["at"], clock["now"]);
        assert_eq!(t["day"], "2025-10-01");
        let quarters = t["quarters"].as_array().unwrap();
        assert_eq!(
            quarters.len(),
            41,
            "00:00 to 10:00 is 40 quarters plus the open one"
        );
        assert_eq!(quarters.last().unwrap()["start"], "2025-10-01T08:00:00Z");
        let next_day = json(d.addr, "/api/v1/assets/pv-sued-1/telemetry?day=2025-10-02").await;
        assert!(
            next_day["quarters"].as_array().unwrap().is_empty(),
            "nothing from the future"
        );
        let (status, _) = get(
            d.addr,
            "/api/v1/assets/pv-sued-1/telemetry?day=tomorrow",
            &[],
        )
        .await;
        assert_eq!(status, 400);
        let (status, _) = get(d.addr, "/api/v1/assets/nope/telemetry", &[]).await;
        assert_eq!(status, 404);
        let battery = json(d.addr, "/api/v1/assets/bess-kiel-1/telemetry").await;
        assert_eq!(battery["quality"], "good");
        assert!(battery["latest"]["soc"]["value"].is_number());
        assert_eq!(
            battery["recent"].as_array().unwrap().len(),
            15,
            "one value per minute"
        );
    }

    /// US1/AC2–3, US2, US4: faults show as offline and stale everywhere, totals exclude them.
    #[tokio::test]
    async fn faults_show_in_the_asset_the_totals_the_list_and_the_connections() {
        let d = start(trusted(), Some(FAULTS)).await;
        let off = json(d.addr, "/api/v1/assets/bess-hamburg-1/telemetry").await;
        assert_eq!(off["quality"], "offline");
        assert_eq!(off["offline_since"], "2025-10-01T07:00:00Z");
        assert!(off["latest"]["power"].is_null());
        let stuck = json(d.addr, "/api/v1/assets/bess-hamburg-2/telemetry").await;
        assert_eq!(stuck["quality"], "stale");
        assert_eq!(
            stuck["latest"]["power"]["at"], "2025-10-01T07:50:00Z",
            "the source time froze"
        );
        assert_eq!(stuck["latest"]["power"]["age_secs"], 600);

        let total = json(d.addr, "/api/v1/telemetry").await["total"].clone();
        assert_eq!(total["assets"], 400);
        assert_eq!(total["by_quality"]["offline"], 1);
        assert_eq!(total["by_quality"]["stale"], 1);
        assert_eq!(total["included"], total["by_quality"]["good"]);
        assert!(
            total["feed_in_kw"].as_f64().unwrap() > 0.0,
            "PV feeds in at 10:00 in October"
        );

        let offline = json(d.addr, "/api/v1/assets?quality=offline").await;
        let ids: Vec<_> = offline["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].clone())
            .collect();
        assert_eq!(ids, vec![serde_json::json!("bess-hamburg-1")]);
        assert_eq!(offline["items"][0]["quality"], "offline");
        let (status, _) = get(d.addr, "/api/v1/assets?quality=broken", &[]).await;
        assert_eq!(status, 400);

        let conns = json(d.addr, "/api/v1/connections").await;
        let sim = &conns["connections"][0];
        assert_eq!(
            (sim["protocol"].as_str(), sim["state"].as_str()),
            (Some("simulator"), Some("connected"))
        );
        assert_eq!(
            sim["errors"].as_array().unwrap().len(),
            2,
            "both faults have started"
        );
    }

    /// asset-edge/SR-005: telemetry and connections need the same authentication as the portfolio.
    #[tokio::test]
    async fn sr_005_telemetry_needs_authentication() {
        const TOKEN: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0";
        let remote = AuthConfig {
            token_hashes: parse_hashes(&hash_hex(TOKEN)).unwrap(),
            ..Default::default()
        };
        let d = start(remote, Some(FAULTS)).await;
        for path in [
            "/api/v1/telemetry",
            "/api/v1/assets/bess-hamburg-1/telemetry",
            "/api/v1/connections",
        ] {
            let (status, text) = get(d.addr, path, &[]).await;
            assert_eq!(status, 401, "{path}");
            assert_eq!(json_body(&text)["code"], "unauthorized");
            assert!(
                !text.contains("feed_in")
                    && !text.contains("bess-hamburg")
                    && !text.contains("simulator"),
                "{text}"
            );
            let bearer = format!("Bearer {TOKEN}");
            assert_eq!(
                get(d.addr, path, &[("Authorization", &bearer)]).await.0,
                200,
                "{path} with a token"
            );
        }
    }

    /// Without a scenario and without devices every asset is offline — never a made-up value.
    #[tokio::test]
    async fn without_devices_every_asset_is_offline() {
        let d = start(trusted(), None).await;
        let total = json(d.addr, "/api/v1/telemetry").await["total"].clone();
        assert_eq!(
            (
                total["by_quality"]["offline"].as_u64(),
                total["included"].as_u64()
            ),
            (Some(400), Some(0))
        );
        assert!(
            json(d.addr, "/api/v1/connections").await["connections"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }

    fn daemon(env: &[(&str, &std::path::Path)]) -> std::process::Output {
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_flexpoold"));
        cmd.env("FLEXPOOL_HTTP_LISTEN", "127.0.0.1:0")
            .env_remove("FLEXPOOL_CONFIG");
        for (k, v) in env {
            cmd.env(k, v);
        }
        cmd.output().unwrap()
    }

    /// FR-002: a fault naming an asset the portfolio lacks stops the daemon.
    #[test]
    fn a_fault_on_an_unknown_asset_stops_the_daemon() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.toml");
        std::fs::write(&path, FAULTS.replace("bess-hamburg-2", "ghost-1")).unwrap();
        let out = daemon(&[
            ("FLEXPOOL_SANDBOX_SCENARIO", &path),
            ("FLEXPOOL_PORTFOLIO_DIR", std::path::Path::new(DEMO)),
        ]);
        assert_eq!(out.status.code(), Some(2));
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("fault[2].asset: unknown asset ghost-1")
        );
    }

    /// asset-edge/SR-006: a broken edge file stops the daemon before it connects anywhere.
    #[test]
    fn sr_006_a_broken_edge_file_stops_the_daemon() {
        let dir = tempfile::tempdir().unwrap();
        for f in ["portfolio.toml", "assets.csv"] {
            std::fs::copy(std::path::Path::new(DEMO).join(f), dir.path().join(f)).unwrap();
        }
        std::fs::write(
            dir.path().join("edge.toml"),
            "[[sunspec]]\nid = \"a\"\nasset = \"nope\"\nhost = \"192.0.2.1\"\nport = 70000\n",
        )
        .unwrap();
        let out = daemon(&[("FLEXPOOL_PORTFOLIO_DIR", dir.path())]);
        assert_eq!(out.status.code(), Some(2));
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            err.contains("edge.toml:2: port 70000 must be 1–65535")
                && err.contains("edge.toml:2: unknown asset nope"),
            "{err}"
        );
        assert!(
            !err.contains("192.0.2.1:"),
            "no connection was attempted: {err}"
        );
    }
}

mod alarms_api {
    use super::*;
    use flexpool_service::auth::{AuthConfig, hash_hex, parse_hashes, parse_networks};
    use flexpool_service::config::{SERVICE_SCHEMA, ServiceConfig, resolve};

    const DEMO: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/portfolios/demo"
    );
    const SCENARIO: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/scenarios/demo.toml"
    );

    fn demo() -> std::sync::Arc<flexpool_portfolio::Portfolio> {
        std::sync::Arc::new(
            flexpoold::portfolio::load(std::path::Path::new(DEMO))
                .unwrap()
                .0,
        )
    }

    fn proxied() -> AuthConfig {
        AuthConfig {
            trusted: parse_networks("127.0.0.1/32").unwrap(),
            proxy_user_header: Some(http::HeaderName::from_static("x-forwarded-user")),
            ..Default::default()
        }
    }

    /// The demo day with its faults, the clock moved to 12:57 (after the day-ahead publication).
    async fn start(auth: AuthConfig) -> Daemon {
        let mut config =
            ServiceConfig::from_resolved(&resolve(SERVICE_SCHEMA, None, Vec::new()).unwrap());
        config.auth = std::sync::Arc::new(auth);
        let sandbox = flexpoold::sandbox::Sandbox::new(
            flexpoold::sandbox::load(std::path::Path::new(SCENARIO)).unwrap(),
        );
        let app = flexpoold::router(
            &config,
            flexpoold::Parts {
                sandbox: Some(sandbox),
                portfolio: Some(demo()),
                ..Default::default()
            },
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = oneshot::channel();
        let done = tokio::spawn(serve(listener, app, Limits::default(), async {
            let _ = rx.await;
        }));
        let d = Daemon {
            addr,
            stop: Some(tx),
            done,
        };
        let (s, _) = send(
            addr,
            "POST",
            "/api/v1/sandbox/clock/advance",
            Some(("application/json", r#"{"to":"2025-10-01T12:57:00+02:00"}"#)),
            &[("X-Forwarded-User", "setup")],
        )
        .await;
        assert_eq!(s, 200);
        d
    }

    async fn send(
        addr: SocketAddr,
        method: &str,
        path: &str,
        body: Option<(&str, &str)>,
        headers: &[(&str, &str)],
    ) -> (u16, String) {
        let mut s = TcpStream::connect(addr).await.unwrap();
        let mut extra: String = headers
            .iter()
            .map(|(k, v)| format!("{k}: {v}\r\n"))
            .collect();
        let payload = body.map_or("", |(_, b)| b);
        if let Some((ct, b)) = body {
            extra.push_str(&format!(
                "Content-Type: {ct}\r\nContent-Length: {}\r\n",
                b.len()
            ));
        }
        s.write_all(
            format!(
                "{method} {path} HTTP/1.1\r\nHost: localhost\r\n{extra}Connection: close\r\n\r\n{payload}"
            )
            .as_bytes(),
        )
        .await
        .unwrap();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out).await;
        let text = String::from_utf8_lossy(&out).into_owned();
        (
            text.split(' ')
                .nth(1)
                .and_then(|c| c.parse().ok())
                .unwrap_or(0),
            text,
        )
    }

    async fn alarms(addr: SocketAddr) -> serde_json::Value {
        let (s, text) = send(
            addr,
            "GET",
            "/api/v1/alarms",
            None,
            &[("X-Forwarded-User", "alice")],
        )
        .await;
        assert_eq!(s, 200, "{text}");
        json_body(&text)
    }

    fn ids(v: &serde_json::Value, key: &str) -> Vec<String> {
        v[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["id"].as_str().unwrap().to_owned())
            .collect()
    }

    /// US1/AC1, FR-002: the demo's faults raise the pool alarm (P1) and the asset alarms (P3),
    /// each with its rationalisation; dated by when the condition began plus the delay.
    #[tokio::test]
    async fn the_demo_faults_raise_rationalised_alarms() {
        let d = start(proxied()).await;
        let v = alarms(d.addr).await;
        let got = ids(&v, "alarms");
        assert_eq!(got[0], "alarm.pool-availability/sued", "P1 first: {got:?}");
        for want in [
            "alarm.asset-offline/home-nord-00008-ev",
            "alarm.asset-stale/pv-sued-1",
        ] {
            assert!(got.contains(&want.to_owned()), "{want} missing in {got:?}");
        }
        let pool = &v["alarms"][0];
        assert_eq!(pool["priority"], 1);
        assert_eq!(
            pool["title"]["de"],
            "Pool Süd: weniger als 90 % der Leistung mit aktuellen Werten"
        );
        assert_eq!(pool["respond_minutes"], 15);
        assert!(!pool["action"]["en"].as_str().unwrap().is_empty());
        let wallbox = v["alarms"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == "alarm.asset-offline/home-nord-00008-ev")
            .unwrap();
        assert_eq!(
            wallbox["raised_at"], "2025-10-01T09:35:00Z",
            "offline since 11:30 Berlin + 5 min"
        );
        assert_eq!(v["unacknowledged"]["p1"], 1);
        assert_eq!(v["kpis"]["flood_threshold"], 10);
    }

    /// alarms/SR-003, US1/AC4: an acknowledgement records who did it.
    #[tokio::test]
    async fn sr_003_actions_record_the_identity() {
        let d = start(proxied()).await;
        let body = r#"{"alarm":"alarm.pool-availability/sued"}"#;
        let (s, text) = send(
            d.addr,
            "POST",
            "/api/v1/alarms/acknowledge",
            Some(("application/json", body)),
            &[("X-Forwarded-User", "alice")],
        )
        .await;
        assert_eq!(s, 200, "{text}");
        let v = json_body(&text);
        assert_eq!(v["alarms"][0]["state"], "active-acknowledged");
        assert_eq!(v["alarms"][0]["acknowledged_by"], "alice");
        assert_eq!(v["recent"][0]["kind"], "acknowledged");
        assert_eq!(v["recent"][0]["who"], "alice");
        assert_eq!(v["unacknowledged"]["p1"], 0);
        let (s, _) = send(
            d.addr,
            "POST",
            "/api/v1/alarms/acknowledge",
            Some((
                "application/json",
                r#"{"alarm":"alarm.asset-offline/nope"}"#,
            )),
            &[],
        )
        .await;
        assert_eq!(s, 404);
    }

    /// alarms/SR-003: remote peers without a token read nothing and change nothing.
    #[tokio::test]
    async fn sr_003_remote_peers_need_a_token() {
        const TOKEN: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0";
        let d = start(AuthConfig {
            token_hashes: parse_hashes(&hash_hex(TOKEN)).unwrap(),
            proxy_user_header: Some(http::HeaderName::from_static("x-forwarded-user")),
            trusted: parse_networks("127.0.0.1/32").unwrap(),
            allowed_hosts: None,
        })
        .await;
        // Forwarded from loopback without the proxy's header: remote.
        let fwd = [("X-Forwarded-For", "203.0.113.9")];
        for path in [
            "/api/v1/alarms",
            "/api/v1/handover",
            "/api/v1/journal",
            "/api/v1/deliveries",
        ] {
            assert_eq!(send(d.addr, "GET", path, None, &fwd).await.0, 401, "{path}");
        }
        let body = r#"{"alarm":"alarm.pool-availability/sued"}"#;
        assert_eq!(
            send(
                d.addr,
                "POST",
                "/api/v1/alarms/acknowledge",
                Some(("application/json", body)),
                &fwd
            )
            .await
            .0,
            401
        );
        let bearer = format!("Bearer {TOKEN}");
        let (s, text) = send(
            d.addr,
            "POST",
            "/api/v1/alarms/acknowledge",
            Some(("application/json", body)),
            &[fwd[0], ("Authorization", &bearer)],
        )
        .await;
        assert_eq!(s, 200);
        assert_eq!(
            json_body(&text)["alarms"][0]["acknowledged_by"],
            format!("token:{}", &hash_hex(TOKEN)[..8])
        );
    }

    /// alarms/SR-001: actions need a JSON body; nothing grants cross-origin access.
    #[tokio::test]
    async fn sr_001_actions_refuse_non_json_and_grant_no_cors() {
        let d = start(proxied()).await;
        let before = alarms(d.addr).await;
        for ct in ["text/plain", "application/x-www-form-urlencoded"] {
            let (s, text) = send(
                d.addr,
                "POST",
                "/api/v1/alarms/acknowledge",
                Some((ct, r#"{"alarm":"alarm.pool-availability/sued"}"#)),
                &[("Origin", "https://evil.example")],
            )
            .await;
            // Refused by the origin check (400) before the media type (415): either way nothing changes.
            assert!(s == 400 || s == 415, "{ct}: {text}");
            assert!(
                !text
                    .to_ascii_lowercase()
                    .contains("access-control-allow-origin")
            );
        }
        let after = alarms(d.addr).await;
        assert_eq!(before["alarms"][0]["state"], after["alarms"][0]["state"]);
        assert_eq!(
            before["recent"].as_array().unwrap().len(),
            after["recent"].as_array().unwrap().len()
        );
        let (_, text) = send(
            d.addr,
            "GET",
            "/api/v1/alarms",
            None,
            &[("Origin", "https://evil.example")],
        )
        .await;
        assert!(
            !text
                .to_ascii_lowercase()
                .contains("access-control-allow-origin")
        );
    }

    /// alarms/SR-004, US1/AC6: shelving needs a reason and stays within one shift.
    #[tokio::test]
    async fn sr_004_shelving_needs_a_reason_and_a_limit() {
        let d = start(proxied()).await;
        let shelve = |minutes: u32, reason: &str| {
            format!(
                r#"{{"alarm":"alarm.pool-availability/sued","minutes":{minutes},"reason":"{reason}"}}"#
            )
        };
        let h = [("X-Forwarded-User", "alice")];
        assert_eq!(
            send(
                d.addr,
                "POST",
                "/api/v1/alarms/shelve",
                Some(("application/json", &shelve(60, ""))),
                &h
            )
            .await
            .0,
            400
        );
        assert_eq!(
            send(
                d.addr,
                "POST",
                "/api/v1/alarms/shelve",
                Some(("application/json", &shelve(540, "Wartung"))),
                &h
            )
            .await
            .0,
            400
        );
        let (s, text) = send(
            d.addr,
            "POST",
            "/api/v1/alarms/shelve",
            Some(("application/json", &shelve(60, "PV-Park in Wartung"))),
            &h,
        )
        .await;
        assert_eq!(s, 200, "{text}");
        let v = json_body(&text);
        assert!(ids(&v, "shelved").contains(&"alarm.pool-availability/sued".to_owned()));
        assert!(!ids(&v, "alarms").contains(&"alarm.pool-availability/sued".to_owned()));
        assert_eq!(v["shelved"][0]["shelved"]["reason"], "PV-Park in Wartung");
        let (s, text) = send(
            d.addr,
            "POST",
            "/api/v1/alarms/unshelve",
            Some((
                "application/json",
                r#"{"alarm":"alarm.pool-availability/sued"}"#,
            )),
            &h,
        )
        .await;
        assert_eq!(s, 200);
        assert!(json_body(&text)["shelved"].as_array().unwrap().is_empty());
    }

    /// alarms/SR-008, US3: notes are bounded text; the handover lists them and the acceptance.
    #[tokio::test]
    async fn sr_008_notes_and_the_handover() {
        let d = start(proxied()).await;
        let h = [("X-Forwarded-User", "night")];
        let note = serde_json::json!({"text": "<b>Gateway Süd</b> tauscht der Betreiber morgen\nZweite Zeile"}).to_string();
        let (s, text) = send(
            d.addr,
            "POST",
            "/api/v1/handover/notes",
            Some(("application/json", &note)),
            &h,
        )
        .await;
        assert_eq!(s, 200, "{text}");
        let bad = serde_json::json!({"text": "x".repeat(2001)}).to_string();
        assert_eq!(
            send(
                d.addr,
                "POST",
                "/api/v1/handover/notes",
                Some(("application/json", &bad)),
                &h
            )
            .await
            .0,
            400
        );
        let esc = serde_json::json!({"text": "a\u{1b}[31m"}).to_string();
        assert_eq!(
            send(
                d.addr,
                "POST",
                "/api/v1/handover/notes",
                Some(("application/json", &esc)),
                &h
            )
            .await
            .0,
            400
        );
        let (s, _) = send(
            d.addr,
            "POST",
            "/api/v1/handover/accept",
            Some(("application/json", "{}")),
            &[("X-Forwarded-User", "morning")],
        )
        .await;
        assert_eq!(s, 200);
        let (_, text) = send(d.addr, "GET", "/api/v1/handover?hours=8", None, &h).await;
        let v = json_body(&text);
        assert_eq!(
            v["notes"][0]["text"],
            "<b>Gateway Süd</b> tauscht der Betreiber morgen\nZweite Zeile"
        );
        assert_eq!(v["notes"][0]["who"], "night");
        assert_eq!(v["accepted"]["who"], "morning");
        assert_eq!(v["raised_by_priority"][0], 1);
        assert_eq!(
            send(d.addr, "GET", "/api/v1/handover?hours=25", None, &h)
                .await
                .0,
            400
        );
        let (_, text) = send(d.addr, "GET", "/api/v1/journal?limit=500", None, &h).await;
        assert!(json_body(&text)["records"].as_array().unwrap().len() >= 5);
    }

    fn live_telemetry() -> std::sync::Arc<flexpoold::telemetry::Telemetry> {
        flexpoold::telemetry::Telemetry::for_parts(demo(), None)
    }

    /// A journal holding one raised alarm, written as the daemon would.
    fn journal_with_an_alarm(path: &std::path::Path) {
        let book = flexpool_rules::RuleBook::bundled().unwrap();
        let defs =
            flexpool_alarms::Definitions::from_book(&book, time::macros::date!(2026 - 01 - 01))
                .unwrap();
        let mut e = flexpool_alarms::Engine::default();
        let now = flexpool_adapters::unix_now();
        e.evaluate(
            &defs,
            now,
            &[flexpool_alarms::Condition {
                rule: "alarm.connection-down".into(),
                subject: "inv-1".into(),
                since: now - 60,
                affected: 3,
            }],
        );
        let text: String = e.journal().records().map(|r| r.to_line() + "\n").collect();
        std::fs::write(path, text).unwrap();
    }

    /// SC-003, US2/AC1: acknowledgements and shelvings survive a restart.
    #[test]
    fn acknowledgements_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("journal.jsonl");
        journal_with_an_alarm(&path);
        let id = "alarm.connection-down/inv-1".to_owned();
        let a = flexpoold::alarms::Alarms::open(live_telemetry(), Some(&path), None).unwrap();
        a.act("alice", flexpool_alarms::Action::Acknowledge(id.clone()))
            .unwrap();
        a.act(
            "alice",
            flexpool_alarms::Action::Shelve {
                alarm: id.clone(),
                minutes: 30,
                reason: "Gateway-Tausch".into(),
            },
        )
        .unwrap();
        drop(a);
        let again = flexpoold::alarms::Alarms::open(live_telemetry(), Some(&path), None).unwrap();
        let v = again.snapshot();
        let shelved = v
            .shelved
            .iter()
            .find(|x| x.id == id)
            .expect("still shelved");
        assert_eq!(shelved.acknowledged_by.as_deref(), Some("alice"));
        assert_eq!(shelved.shelved.as_ref().unwrap().reason, "Gateway-Tausch");
        assert_eq!(
            flexpoold::alarms::verify_file(&path).unwrap(),
            v.recent.len()
        );
    }

    /// alarms/SR-002: a tampered journal is refused with its line, by the check and by the daemon.
    #[test]
    fn sr_002_a_tampered_journal_stops_the_daemon() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("journal.jsonl");
        journal_with_an_alarm(&path);
        let a = flexpoold::alarms::Alarms::open(live_telemetry(), Some(&path), None).unwrap();
        a.act("alice", flexpool_alarms::Action::Note("erste Notiz".into()))
            .unwrap();
        drop(a);
        let text = std::fs::read_to_string(&path)
            .unwrap()
            .replace("erste Notiz", "andere Notiz");
        std::fs::write(&path, text).unwrap();
        let err = flexpoold::alarms::verify_file(&path).unwrap_err();
        assert!(err.contains("line 2"), "{err}");
        assert!(flexpoold::alarms::Alarms::open(live_telemetry(), Some(&path), None).is_err());
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_flexpoold"))
            .env("FLEXPOOL_HTTP_LISTEN", "127.0.0.1:0")
            .env("FLEXPOOL_PORTFOLIO_DIR", DEMO)
            .env("FLEXPOOL_JOURNAL_PATH", &path)
            .env_remove("FLEXPOOL_CONFIG")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("line 2") && stderr.contains("altered"),
            "{stderr}"
        );
    }

    // ── paging ─────────────────────────────────────────────────────────────────────────────────

    const SECRET: &str = "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw";

    /// HMAC-SHA256 (RFC 2104) by hand, to check signatures without the signing library.
    fn hmac_sha256(key: &[u8], msg: &[u8]) -> Vec<u8> {
        use sha2::Digest as _;
        let mut k = [0_u8; 64];
        if key.len() > 64 {
            k[..32].copy_from_slice(&sha2::Sha256::digest(key));
        } else {
            k[..key.len()].copy_from_slice(key);
        }
        let pad = |b: u8| k.iter().map(|x| x ^ b).collect::<Vec<u8>>();
        let inner = sha2::Sha256::digest([pad(0x36), msg.to_vec()].concat());
        sha2::Sha256::digest([pad(0x5c), inner.to_vec()].concat()).to_vec()
    }

    #[derive(Clone, Default)]
    struct Received(std::sync::Arc<std::sync::Mutex<Vec<(http::HeaderMap, String)>>>);

    /// A receiver answering each request with the next status (the last one repeats).
    async fn receiver(statuses: Vec<u16>) -> (String, Received) {
        let got = Received::default();
        let (g, n) = (
            got.clone(),
            std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        );
        let app = axum::Router::new().route(
            "/hook",
            post(move |headers: http::HeaderMap, body: String| {
                let (g, n, statuses) = (g.clone(), n.clone(), statuses.clone());
                async move {
                    g.0.lock().unwrap().push((headers, body));
                    let i = n
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                        .min(statuses.len() - 1);
                    let status = http::StatusCode::from_u16(statuses[i]).unwrap();
                    let mut r = axum::response::IntoResponse::into_response(status);
                    if status.is_redirection() {
                        r.headers_mut().insert(
                            "location",
                            http::HeaderValue::from_static("http://127.0.0.1:9/elsewhere"),
                        );
                    }
                    r
                }
            }),
        );
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/hook", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        (url, got)
    }

    fn pager(url: &str, sandbox: bool) -> std::sync::Arc<flexpoold::pager::Pager> {
        flexpoold::pager::Pager::new(flexpoold::pager::PagerConfig {
            receivers: flexpoold::pager::Receiver::each(
                &[url.to_owned()],
                SECRET,
                &flexpoold::pager::Audience::Alarms,
            ),
            max_priority: 2,
            desk_url: Some("https://desk.example".into()),
            sandbox,
            source: "https://estate.example/tenants/swm/flexpool".into(),
            durable: false,
        })
        .unwrap()
    }

    /// A raised record of `rule`, as the engine writes it.
    fn raised(rule: &str) -> (flexpool_alarms::Record, flexpool_rules::AlarmDef) {
        let book = flexpool_rules::RuleBook::bundled().unwrap();
        let defs =
            flexpool_alarms::Definitions::from_book(&book, time::macros::date!(2026 - 01 - 01))
                .unwrap();
        let mut e = flexpool_alarms::Engine::default();
        let now = flexpool_adapters::unix_now();
        let r = e.evaluate(
            &defs,
            now,
            &[flexpool_alarms::Condition {
                rule: rule.into(),
                subject: "sued".into(),
                since: now - 600,
                affected: 1,
            }],
        );
        (r[0].clone(), defs.alarms[rule].clone())
    }

    async fn until(secs: u64, mut f: impl FnMut() -> bool) {
        let end = std::time::Instant::now() + Duration::from_secs(secs);
        while !f() {
            assert!(std::time::Instant::now() < end, "timed out");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// alarms/SR-006, US4/AC1: one signed CloudEvent per P1 transition that verifies with an
    /// independent Standard Webhooks verifier.
    #[tokio::test]
    async fn sr_006_a_p1_alarm_is_paged_as_a_signed_cloudevent() {
        let (url, got) = receiver(vec![204]).await;
        let p = pager(&url, false);
        tokio::spawn(std::sync::Arc::clone(&p).run());
        let (r, def) = raised("alarm.pool-availability");
        p.page(&r, &def, "Pool Süd", 1, r.body.at, 4, false);
        until(5, || !got.0.lock().unwrap().is_empty()).await;
        let (headers, body) = got.0.lock().unwrap()[0].clone();
        standardwebhooks::Webhook::new(SECRET)
            .unwrap()
            .verify(body.as_bytes(), &headers)
            .expect("signature verifies");
        // And independently, by the spec: base64(HMAC-SHA256(decoded secret, "id.timestamp.body")).
        let id = headers["webhook-id"].to_str().unwrap();
        let ts = headers["webhook-timestamp"].to_str().unwrap();
        let (key, expected) = {
            use base64::Engine as _;
            let b64 = base64::engine::general_purpose::STANDARD;
            let key = b64.decode(SECRET.trim_start_matches("whsec_")).unwrap();
            let mac = hmac_sha256(&key, format!("{id}.{ts}.{body}").as_bytes());
            (key, format!("v1,{}", b64.encode(mac)))
        };
        assert!(!key.is_empty());
        assert_eq!(headers["webhook-signature"].to_str().unwrap(), expected);
        assert_eq!(headers["content-type"], "application/cloudevents+json");
        let e: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            (e["specversion"].as_str(), e["type"].as_str()),
            (Some("1.0"), Some("de.flexpool.alarm.raised"))
        );
        assert_eq!(
            e["data"]["title"]["de"],
            "Pool Süd: weniger als 90 % der Leistung mit aktuellen Werten"
        );
        assert_eq!(
            e["data"]["link"],
            "https://desk.example/?view=alarms&alarm=alarm.pool-availability/sued"
        );
        assert_eq!(
            headers["webhook-id"].to_str().unwrap(),
            e["id"].as_str().unwrap()
        );
        // The catalogue's attributes (CE-1, CE-3, CE-5, CE-6, CE-8).
        assert_eq!(
            e["dataschema"],
            "https://hupe1980.github.io/flexpool/schemas/events/v1/de.flexpool.alarm.raised.json"
        );
        assert_eq!(e["source"], "https://estate.example/tenants/swm/flexpool");
        assert_eq!(e["dataclassification"], "internal");
        assert_eq!(e["partitionkey"], e["subject"]);
        let started =
            flexpool_service::trace::Trace::parse(e["traceparent"].as_str().unwrap()).unwrap();
        let hop = flexpool_service::trace::Trace::parse(headers["traceparent"].to_str().unwrap())
            .unwrap();
        assert_eq!(
            hop.trace_id, started.trace_id,
            "the request is a span of the event's trace"
        );
        until(5, || {
            p.deliveries()
                .first()
                .is_some_and(|d| d.status == flexpoold::pager::Status::Delivered)
        })
        .await;
        let (r3, def3) = raised("alarm.asset-offline");
        p.page(&r3, &def3, "x", 3, r3.body.at, 1, false);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(got.0.lock().unwrap().len(), 1, "P3 is not paged");
    }

    /// alarms/SR-005: redirects are not followed; the sandbox sends nothing; bad URLs are refused.
    #[tokio::test]
    async fn sr_005_no_redirects_no_sandbox_pages_https_only() {
        let (url, got) = receiver(vec![302]).await;
        let p = pager(&url, false);
        tokio::spawn(std::sync::Arc::clone(&p).run());
        let (r, def) = raised("alarm.pool-availability");
        p.page(&r, &def, "Pool Süd", 1, r.body.at, 4, false);
        until(5, || {
            p.deliveries()
                .first()
                .is_some_and(|d| d.attempts == 1 && d.last_error.is_some())
        })
        .await;
        let d = p.deliveries()[0].clone();
        assert_eq!(d.last_status, Some(302));
        assert!(d.last_error.unwrap().contains("not followed"));
        assert_eq!(got.0.lock().unwrap().len(), 1, "only the original request");

        let (url, got) = receiver(vec![204]).await;
        let sandbox = pager(&url, true);
        tokio::spawn(std::sync::Arc::clone(&sandbox).run());
        sandbox.page(&r, &def, "Pool Süd", 1, r.body.at, 4, false);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(got.0.lock().unwrap().is_empty());
        assert_eq!(
            sandbox.deliveries()[0].status,
            flexpoold::pager::Status::NotSent
        );

        assert!(flexpoold::pager::url_problem("http://pager.example/hook").is_some());
        assert!(flexpoold::pager::url_problem("https://pager.example/hook").is_none());
        assert!(flexpoold::pager::url_problem("http://[::1]:8380/hook").is_none());
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_flexpoold"))
            .args(["check-config"])
            .env("FLEXPOOL_ALARMS_WEBHOOKS", "http://pager.example/hook")
            .env_remove("FLEXPOOL_CONFIG")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            err.contains("must be https://") && err.contains("webhook_secret"),
            "{err}"
        );
    }

    /// US4/AC3, FR-009: a failing receiver is retried after 5 s; a delivery can be sent again.
    #[tokio::test]
    async fn a_failing_receiver_is_retried() {
        let (url, got) = receiver(vec![500, 204]).await;
        let p = pager(&url, false);
        tokio::spawn(std::sync::Arc::clone(&p).run());
        let (r, def) = raised("alarm.pool-availability");
        p.page(&r, &def, "Pool Süd", 1, r.body.at, 4, false);
        until(10, || {
            p.deliveries()
                .iter()
                .any(|d| d.status == flexpoold::pager::Status::Delivered)
        })
        .await;
        let d = p
            .deliveries()
            .into_iter()
            .find(|d| d.status == flexpoold::pager::Status::Delivered)
            .unwrap();
        assert_eq!(d.attempts, 2);
        {
            let seen = got.0.lock().unwrap();
            assert_eq!(
                seen[0].0["webhook-id"], seen[1].0["webhook-id"],
                "a retry keeps the event id"
            );
        }
        // "Erneut senden": the same event goes out again under a new delivery.
        let again = p.resend(d.id).expect("a logged delivery can be resent");
        assert_ne!(again.id, d.id);
        assert_eq!(again.event_id, d.event_id);
        until(5, || got.0.lock().unwrap().len() == 3).await;
        assert!(p.resend(9_999).is_none());
    }

    /// alarms/SR-007: at most 1,000 deliveries wait; the oldest are dropped and logged.
    #[test]
    fn sr_007_the_queue_is_bounded() {
        let p = pager("https://pager.example/hook", false);
        let (r, def) = raised("alarm.pool-availability");
        for _ in 0..2_000 {
            p.page(&r, &def, "Pool Süd", 1, r.body.at, 4, false);
        }
        let all = p.deliveries();
        let pending = all
            .iter()
            .filter(|d| d.status == flexpoold::pager::Status::Pending)
            .count();
        assert_eq!(pending, flexpoold::pager::MAX_PENDING);
        assert!(
            all.iter()
                .any(|d| d.status == flexpoold::pager::Status::Dropped)
        );
    }

    /// alarms/SR-007, FR-004, SC-001: a connection that is down is one alarm for its assets — the
    /// assets behind it raise nothing of their own.
    #[test]
    fn sr_007_a_down_connection_is_one_alarm_for_its_assets() {
        use flexpool_adapters::{Hub, Protocol};
        let p = demo();
        let assets: Vec<flexpool_core::AssetId> =
            p.assets().take(3).map(|a| a.id.clone()).collect();
        let hub = Hub::new(flexpool_adapters::store_for(
            &p,
            &flexpool_portfolio::edge::Edge::default(),
        ));
        hub.register(
            "cloud-x",
            Protocol::SunSpec,
            "10.0.0.9:502 unit 1",
            assets.clone(),
        );
        hub.down("cloud-x", "vendor cloud unreachable");
        let t = flexpoold::telemetry::Telemetry::new(
            std::sync::Arc::clone(&p),
            flexpoold::telemetry::Source::Live(hub),
        );
        let a = flexpoold::alarms::Alarms::open(t, None, None).unwrap();
        let later = flexpool_adapters::unix_now() + 600;
        let c = a.conditions_at(later);
        let down: Vec<_> = c
            .iter()
            .filter(|c| c.rule == "alarm.connection-down")
            .collect();
        assert_eq!(down.len(), 1);
        assert_eq!((down[0].subject.as_str(), down[0].affected), ("cloud-x", 3));
        assert!(
            !c.iter().any(|c| c.rule.starts_with("alarm.asset-")
                && assets.iter().any(|x| x.as_str() == c.subject)),
            "no asset alarm behind the connection: {c:?}"
        );
        let book = flexpool_rules::RuleBook::bundled().unwrap();
        let defs =
            flexpool_alarms::Definitions::from_book(&book, time::macros::date!(2026 - 01 - 01))
                .unwrap();
        let mut e = flexpool_alarms::Engine::default();
        e.evaluate(&defs, later, &c);
        assert_eq!(
            e.alarms()
                .filter(|a| a.rule == "alarm.connection-down")
                .count(),
            1
        );
        assert_eq!(
            e.alarms()
                .find(|a| a.rule == "alarm.connection-down")
                .unwrap()
                .affected,
            3
        );
    }

    /// portfolio/SR-006 (review H3): DNS rebinding — a foreign Host is refused, cross-site writes
    /// are refused, the health check stays open.
    #[tokio::test]
    async fn a_foreign_host_or_a_cross_site_write_is_refused() {
        let d = start(AuthConfig {
            allowed_hosts: Some(flexpool_service::auth::parse_hosts(
                flexpool_service::auth::LOCAL_HOSTS,
            )),
            ..proxied()
        })
        .await;
        let req = |method: &str, path: &str, host: &str, extra: &str, body: &str| {
            format!(
                "{method} {path} HTTP/1.1\r\nHost: {host}\r\n{extra}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
        };
        let send_raw = |text: String| async move {
            let mut s = TcpStream::connect(d.addr).await.unwrap();
            s.write_all(text.as_bytes()).await.unwrap();
            let mut out = Vec::new();
            let _ = s.read_to_end(&mut out).await;
            let text = String::from_utf8_lossy(&out).into_owned();
            (
                text.split(' ')
                    .nth(1)
                    .and_then(|c| c.parse::<u16>().ok())
                    .unwrap_or(0),
                text,
            )
        };
        let ack = r#"{"alarm":"alarm.pool-availability/sued"}"#;
        let (s1, t1) = send_raw(req("GET", "/api/v1/alarms", "evil.example:8380", "", "")).await;
        assert_eq!(s1, 400, "{t1}");
        assert!(t1.contains("http.allowed_hosts"));
        assert_eq!(
            send_raw(req("GET", "/healthz", "evil.example", "", ""))
                .await
                .0,
            200,
            "health stays open"
        );
        assert_eq!(
            send_raw(req("GET", "/api/v1/alarms", "127.0.0.1:8380", "", ""))
                .await
                .0,
            200
        );
        assert_eq!(
            send_raw(req("GET", "/api/v1/alarms", "[::1]:8380", "", ""))
                .await
                .0,
            200
        );
        let cross = send_raw(req(
            "POST",
            "/api/v1/alarms/acknowledge",
            "localhost:8380",
            "Origin: https://evil.example\r\n",
            ack,
        ))
        .await;
        assert_eq!(cross.0, 400, "{}", cross.1);
        let fetch = send_raw(req(
            "POST",
            "/api/v1/alarms/acknowledge",
            "localhost",
            "Sec-Fetch-Site: cross-site\r\n",
            ack,
        ))
        .await;
        assert_eq!(fetch.0, 400);
        let same = send_raw(req(
            "POST",
            "/api/v1/alarms/acknowledge",
            "localhost:8380",
            "Origin: http://localhost:8380\r\nSec-Fetch-Site: same-origin\r\n",
            ack,
        ))
        .await;
        assert_eq!(same.0, 200, "{}", same.1);
    }

    /// Review H1: a torn last line (a crash in the middle of a write) is set aside, not fatal.
    #[test]
    fn a_torn_last_line_is_set_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("journal.jsonl");
        journal_with_an_alarm(&path);
        let mut text = std::fs::read_to_string(&path).unwrap();
        text.push_str(r#"{"seq":2,"at":17"#); // torn: no newline, half a record
        std::fs::write(&path, &text).unwrap();
        let a =
            flexpoold::alarms::Alarms::open(live_telemetry(), Some(&path), None).expect("starts");
        assert!(dir.path().join("journal.torn").exists());
        a.act(
            "alice",
            flexpool_alarms::Action::Note("nach dem Absturz".into()),
        )
        .unwrap();
        assert!(
            flexpoold::alarms::verify_file(&path).is_ok(),
            "the chain continues cleanly"
        );
    }

    /// Review M4: webhook URLs carry credentials — only scheme and host are ever shown.
    #[test]
    fn webhook_urls_are_shown_without_their_secret_parts() {
        let p = pager(
            "https://hooks.example/services/T000/B000/XXXXSECRET?token=abc",
            false,
        );
        assert_eq!(p.urls(), vec!["https://hooks.example/…".to_owned()]);
        let (r, def) = raised("alarm.pool-availability");
        p.page(&r, &def, "Pool Süd", 1, r.body.at, 4, false);
        let d = &p.deliveries()[0];
        assert_eq!(d.url, "https://hooks.example/…");
        let shown = serde_json::to_string(&p.deliveries()).unwrap() + &format!("{p:?}");
        assert!(
            !shown.contains("XXXXSECRET") && !shown.contains("token=abc"),
            "{shown}"
        );
    }

    /// CE-1: events that leave need a source naming the deployment, and it is a URI.
    #[test]
    fn sending_events_needs_a_source_that_names_the_deployment() {
        let run = |source: Option<&str>| {
            let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_flexpoold"));
            c.args(["check-config"])
                .env("FLEXPOOL_ALARMS_WEBHOOKS", "https://pager.example/hook")
                .env("FLEXPOOL_ALARMS_WEBHOOK_SECRET", SECRET)
                .env_remove("FLEXPOOL_CONFIG");
            if let Some(s) = source {
                c.env("FLEXPOOL_EVENTS_SOURCE", s);
            }
            c.output().unwrap()
        };
        for bad in [None, Some("flexpoold")] {
            let out = run(bad);
            assert_eq!(out.status.code(), Some(2), "{bad:?}");
            assert!(String::from_utf8_lossy(&out.stderr).contains("events.source"));
        }
        assert!(
            run(Some("https://estate.example/tenants/swm/flexpool"))
                .status
                .success()
        );
    }

    /// alarms/SR-006: check-config never prints the webhook secret.
    #[test]
    fn sr_006_the_webhook_secret_is_redacted() {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_flexpoold"))
            .args(["check-config"])
            .env("FLEXPOOL_ALARMS_WEBHOOKS", "https://pager.example/hook")
            .env("FLEXPOOL_ALARMS_WEBHOOK_SECRET", SECRET)
            .env(
                "FLEXPOOL_EVENTS_SOURCE",
                "https://estate.example/tenants/swm/flexpool",
            )
            // 013-flex-market/SR-013: the market's secrets are redacted too.
            .env(
                "FLEXPOOL_FLEX_MARKETS",
                "dso.example=https://dso.example/hook",
            )
            .env(
                "FLEXPOOL_FLEX_MARKET_SECRETS",
                format!("dso.example={SECRET}"),
            )
            .env("FLEXPOOL_ERASURE_WEBHOOKS", "https://ems.example/hook")
            .env("FLEXPOOL_ERASURE_WEBHOOK_SECRET", SECRET)
            .env(
                "FLEXPOOL_EVENTS_INBOUND_SECRETS",
                "whsec_QmFkU2VjcmV0Rm9yVGhpc1Rlc3RPbmx5MDA=",
            )
            .env_remove("FLEXPOOL_CONFIG")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            !text.contains("MfKQ9r8G")
                && !text.contains("QmFkU2Vj")
                && text.matches("‹redacted›").count() >= 3,
            "{text}"
        );
    }
}

mod forecast_api {
    use super::*;
    use flexpool_service::auth::{AuthConfig, hash_hex, parse_hashes, parse_networks};
    use flexpool_service::config::{SERVICE_SCHEMA, ServiceConfig, resolve};

    const SCENARIO: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/scenarios/demo.toml"
    );

    fn proxied() -> AuthConfig {
        AuthConfig {
            trusted: parse_networks("127.0.0.1/32").unwrap(),
            proxy_user_header: Some(http::HeaderName::from_static("x-forwarded-user")),
            ..Default::default()
        }
    }

    /// The demo day at 10:00 the day before (two hours before the day-ahead gate).
    async fn start(auth: AuthConfig) -> Daemon {
        let mut config =
            ServiceConfig::from_resolved(&resolve(SERVICE_SCHEMA, None, Vec::new()).unwrap());
        config.auth = std::sync::Arc::new(auth);
        let sandbox = flexpoold::sandbox::Sandbox::new(
            flexpoold::sandbox::load(std::path::Path::new(SCENARIO)).unwrap(),
        );
        let app = flexpoold::router(
            &config,
            flexpoold::Parts {
                sandbox: Some(sandbox),
                ..Default::default()
            },
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = oneshot::channel();
        let done = tokio::spawn(serve(listener, app, Limits::default(), async {
            let _ = rx.await;
        }));
        Daemon {
            addr,
            stop: Some(tx),
            done,
        }
    }

    async fn send(
        addr: SocketAddr,
        method: &str,
        path: &str,
        body: Option<(&str, &str)>,
        headers: &[(&str, &str)],
    ) -> (u16, String) {
        let mut s = TcpStream::connect(addr).await.unwrap();
        let mut extra: String = headers
            .iter()
            .map(|(k, v)| format!("{k}: {v}\r\n"))
            .collect();
        let payload = body.map_or("", |(_, b)| b);
        if let Some((ct, b)) = body {
            extra.push_str(&format!(
                "Content-Type: {ct}\r\nContent-Length: {}\r\n",
                b.len()
            ));
        }
        s.write_all(format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\n{extra}Connection: close\r\n\r\n{payload}").as_bytes())
            .await
            .unwrap();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out).await;
        let text = String::from_utf8_lossy(&out).into_owned();
        (
            text.split(' ')
                .nth(1)
                .and_then(|c| c.parse().ok())
                .unwrap_or(0),
            text,
        )
    }

    async fn get_json(addr: SocketAddr, path: &str) -> serde_json::Value {
        let (s, text) = send(addr, "GET", path, None, &[]).await;
        assert_eq!(s, 200, "{path}: {text}");
        json_body(&text)
    }

    /// A submission: the blend shifted by `shift`, as `model`, by `user`.
    async fn submit(
        addr: SocketAddr,
        model: &str,
        user: &str,
        quantiles: serde_json::Value,
    ) -> (u16, String) {
        let body = serde_json::json!({"day": "2025-10-02", "model": model, "quantiles": quantiles, "issued_at": "2025-09-01T00:00:00Z"}).to_string();
        send(
            addr,
            "POST",
            "/api/v1/forecasts/day-ahead",
            Some(("application/json", &body)),
            &[("X-Forwarded-User", user)],
        )
        .await
    }

    async fn blend_shifted(addr: SocketAddr, shift: f64) -> serde_json::Value {
        let f = get_json(addr, "/api/v1/forecasts/day-ahead").await;
        serde_json::Value::Array(
            f["intervals"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| {
                    serde_json::Value::Array(
                        i["q"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|v| serde_json::json!(v.as_f64().unwrap() + shift))
                            .collect(),
                    )
                })
                .collect(),
        )
    }

    /// The next `times` day-ahead events (gate, publication), past the balancing ones.
    async fn advance(addr: SocketAddr, times: usize) {
        for _ in 0..times {
            loop {
                let (s, text) = send(
                    addr,
                    "POST",
                    "/api/v1/sandbox/clock/advance",
                    Some(("application/json", r#"{"to":"next-gate"}"#)),
                    &[],
                )
                .await;
                assert_eq!(s, 200);
                if !(text.contains("\"fcr.") || text.contains("\"afrr.")) {
                    break;
                }
            }
        }
    }

    /// US1/AC1: before the gate the forecast is there — the day's own unit, issued now, not late;
    /// after the gate it stays the gate's forecast.
    #[tokio::test]
    async fn the_forecast_is_there_before_the_gate() {
        use crate::plan_api::num;
        let d = start(proxied()).await;
        let f = get_json(d.addr, "/api/v1/forecasts/day-ahead").await;
        assert_eq!(
            (
                f["day"].as_str(),
                f["model"].as_str(),
                f["builtin"].as_bool()
            ),
            (Some("2025-10-02"), Some("ensemble"), Some(true))
        );
        assert_eq!(f["intervals"].as_array().unwrap().len(), 96);
        assert_eq!(f["minutes"], 15);
        assert_eq!(f["issued_at"], "2025-10-01T05:00:00Z");
        assert_eq!(f["gate"], "2025-10-01T10:00:00Z");
        assert_eq!(
            f["cutoff"], "2025-10-01T09:30:00Z",
            "040: EnergyBench's 11:30"
        );
        assert_eq!(f["late"], false);
        assert_eq!(f["levels"].as_array().unwrap().len(), 9);
        assert_eq!(f["intervals"][0]["q"].as_array().unwrap().len(), 9);
        let models = f["models"].as_array().unwrap();
        for m in [
            "naive-week",
            "naive-day",
            "blend",
            "climatology",
            "ridge",
            "ensemble",
        ] {
            assert!(models.iter().any(|x| x == m), "{m}");
        }
        let (s, _) = send(
            d.addr,
            "GET",
            "/api/v1/forecasts/day-ahead?model=nope",
            None,
            &[],
        )
        .await;
        assert_eq!(s, 404);
        let l = get_json(d.addr, "/api/v1/forecasts/day-ahead/board").await;
        assert_eq!(l["reference"], "naive-week");
        assert_eq!(l["cutoff_minutes"], 30);
        assert!(l["protocol"].as_str().unwrap().contains("run offline"));
        let rows = l["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 6, "five built-in models and the ensemble");
        for r in rows {
            assert_eq!(r["days"], 14, "{r}");
            for k in ["mae", "rmse", "bias", "wis", "winkler80", "coverage80"] {
                assert!(r["scores"][k].is_number(), "{k}: {r}");
                assert!(r["daily"][0][k].is_number(), "{k}: {r}");
            }
            for k in ["rel_mae", "rel_rmse", "rel_wis"] {
                let v = &r[k];
                assert!(
                    num(&v["low"]) <= num(&v["value"]) && num(&v["value"]) <= num(&v["high"]),
                    "{k}: {v}"
                );
            }
            assert!(r["mcs"].is_number() && r["calibration"].is_number(), "{r}");
            let elo = &r["elo"];
            assert!(
                num(&elo["low"]) <= num(&elo["rating"]) && num(&elo["rating"]) <= num(&elo["high"]),
                "{elo}"
            );
        }
        assert!(
            num(&rows[0]["rel_mae"]["value"]) < 1.0,
            "the best beats the reference"
        );
        let reference = rows.iter().find(|r| r["model"] == "naive-week").unwrap();
        assert_eq!(num(&reference["rel_mae"]["value"]), 1.0);
        assert!(reference["p_value"].is_null(), "not tested against itself");
        // 044-real-price-forecasts/SR-005: the best are a set, read off the confidence set.
        assert_eq!(rows[0]["best"], true);
        for r in rows {
            assert_eq!(r["best"].as_bool().unwrap(), num(&r["mcs"]) >= 0.1, "{r}");
        }
        // After the cut-off the built-in shown is the one made at the cut-off: the one the board scores.
        advance(d.addr, 2).await;
        let after = get_json(d.addr, "/api/v1/forecasts/day-ahead").await;
        assert_eq!(
            (after["issued_at"].as_str(), after["late"].as_bool()),
            (Some("2025-10-01T09:30:00Z"), Some(false))
        );
    }

    /// forecast/SR-001, US2/AC1, AC3: the issue time is the server's; before the gate a submission
    /// is scored once prices are known, after it it is late and never scored.
    #[tokio::test]
    async fn sr_001_submissions_are_timed_by_the_server_and_late_ones_never_scored() {
        let d = start(proxied()).await;
        let q = blend_shifted(d.addr, 2.0).await;
        // Read first, so a board kept from before the submission would show (044 SR-004).
        let before = get_json(d.addr, "/api/v1/forecasts/day-ahead/board").await;
        assert_eq!(before["rows"].as_array().unwrap().len(), 6);
        let (s, text) = submit(d.addr, "ext-early", "alice", q.clone()).await;
        assert_eq!(s, 200, "{text}");
        let v = json_body(&text);
        assert_eq!(
            (
                v["issued_at"].as_str(),
                v["late"].as_bool(),
                v["submitter"].as_str()
            ),
            (Some("2025-10-01T05:00:00Z"), Some(false), Some("alice"))
        );
        advance(d.addr, 2).await; // past the gate and the publication
        let (s, text) = submit(d.addr, "ext-late", "alice", q).await;
        assert_eq!(s, 200);
        let late = json_body(&text);
        assert_eq!(late["late"], true, "the request's issued_at is ignored");
        assert_ne!(late["issued_at"], "2025-09-01T00:00:00Z");
        let l = get_json(d.addr, "/api/v1/forecasts/day-ahead/board").await;
        let row = |m: &str| {
            l["rows"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["model"] == m)
                .unwrap()
                .clone()
        };
        assert_eq!(row("ext-early")["days"], 1, "scored on the published day");
        assert_eq!(
            row("ext-late")["days"],
            0,
            "a late forecast is never scored"
        );
        assert!(
            row("blend")["daily"]
                .as_array()
                .unwrap()
                .iter()
                .any(|s| s["day"] == "2025-10-02")
        );
    }

    /// forecast/SR-002: every invalid submission is refused with the first bad interval.
    #[tokio::test]
    async fn sr_002_invalid_submissions_are_refused() {
        let d = start(proxied()).await;
        let good = blend_shifted(d.addr, 0.0).await;
        let mut short = good.as_array().unwrap().clone();
        short.pop();
        let mut crossing = good.as_array().unwrap().clone();
        crossing[7] = serde_json::json!([50.0, 40.0, 60.0, 62.0, 64.0, 66.0, 68.0, 70.0, 80.0]);
        let mut huge = good.as_array().unwrap().clone();
        huge[3] = serde_json::json!([1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 1.0e6]);
        // 040 US2/AC1: five quantiles are not the nine deciles.
        let mut five = good.as_array().unwrap().clone();
        five[11] = serde_json::json!([10.0, 20.0, 30.0, 40.0, 50.0]);
        for (body, want) in [
            (serde_json::Value::Array(short), "has 96 intervals"),
            (
                serde_json::Value::Array(crossing),
                "interval 7 (2025-10-01T23:45:00Z): quantiles must not decrease",
            ),
            (serde_json::Value::Array(huge), "interval 3"),
            (
                serde_json::Value::Array(five),
                "interval 11 (2025-10-02T00:45:00Z): give the nine deciles",
            ),
        ] {
            let (s, text) = submit(d.addr, "ext-a", "alice", body).await;
            assert_eq!(s, 400, "{text}");
            assert!(
                json_body(&text)["detail"].as_str().unwrap().contains(want),
                "{want}: {text}"
            );
        }
        let far =
            serde_json::json!({"day": "2025-10-12", "model": "ext-a", "quantiles": []}).to_string();
        let (s, text) = send(
            d.addr,
            "POST",
            "/api/v1/forecasts/day-ahead",
            Some(("application/json", &far)),
            &[],
        )
        .await;
        assert_eq!(s, 400, "{text}");
        let nan = r#"{"day":"2025-10-02","model":"ext-a","quantiles":[[1e999,1,1,1,1,1,1,1,1]]}"#;
        assert_eq!(
            send(
                d.addr,
                "POST",
                "/api/v1/forecasts/day-ahead",
                Some(("application/json", nan)),
                &[]
            )
            .await
            .0,
            400
        );
        let (s, _) = send(
            d.addr,
            "GET",
            "/api/v1/forecasts/day-ahead?model=ext-a",
            None,
            &[],
        )
        .await;
        assert_eq!(s, 404, "nothing was stored");
    }

    /// forecast/SR-003: built-in names are refused; a model belongs to its first submitter.
    #[tokio::test]
    async fn sr_003_model_names_are_owned() {
        let d = start(proxied()).await;
        let q = blend_shifted(d.addr, 1.0).await;
        assert_eq!(submit(d.addr, "blend", "alice", q.clone()).await.0, 400);
        assert_eq!(submit(d.addr, "ext-a", "alice", q.clone()).await.0, 200);
        let (s, text) = submit(d.addr, "ext-a", "bob", blend_shifted(d.addr, 50.0).await).await;
        assert_eq!(s, 400);
        assert!(text.contains("belongs to alice"));
        let f = get_json(d.addr, "/api/v1/forecasts/day-ahead?model=ext-a").await;
        assert_eq!(f["submitter"], "alice");
        assert_eq!(f["versions"], 1);
    }

    /// forecast/SR-004: at most 20 external models and 5 versions per model and day;
    /// 040-energybench/SR-002: at most 3 models per submitter, so none is a majority of the ensemble.
    #[tokio::test]
    async fn sr_004_the_store_is_bounded() {
        let d = start(proxied()).await;
        let q = blend_shifted(d.addr, 0.0).await;
        for i in 0..8 {
            assert_eq!(
                submit(d.addr, "ext-0", "alice", q.clone()).await.0,
                200,
                "version {i}"
            );
        }
        assert_eq!(
            get_json(d.addr, "/api/v1/forecasts/day-ahead?model=ext-0").await["versions"],
            5
        );
        for i in 1..3 {
            assert_eq!(
                submit(d.addr, &format!("ext-{i}"), "alice", q.clone())
                    .await
                    .0,
                200
            );
        }
        let (s, text) = submit(d.addr, "ext-3", "alice", q.clone()).await;
        assert_eq!(s, 400);
        assert!(text.contains("at most 3 models per submitter"), "{text}");
        // A new version of one's own model is still taken.
        assert_eq!(submit(d.addr, "ext-1", "alice", q.clone()).await.0, 200);
        for i in 3..20 {
            let user = format!("user-{}", i / 3);
            assert_eq!(
                submit(d.addr, &format!("ext-{i}"), &user, q.clone())
                    .await
                    .0,
                200,
                "model {i}"
            );
        }
        let (s, text) = submit(d.addr, "ext-20", "zoe", q).await;
        assert_eq!(s, 400);
        assert!(text.contains("at most 20"));
    }

    /// forecast/SR-005: remote peers without a token see nothing; submissions are JSON only.
    #[tokio::test]
    async fn sr_005_forecasts_need_authentication_and_json() {
        const TOKEN: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0";
        let d = start(AuthConfig {
            token_hashes: parse_hashes(&hash_hex(TOKEN)).unwrap(),
            ..Default::default()
        })
        .await;
        for path in [
            "/api/v1/forecasts/day-ahead",
            "/api/v1/forecasts/day-ahead/board",
        ] {
            let (s, text) = send(d.addr, "GET", path, None, &[]).await;
            assert_eq!(s, 401, "{path}");
            assert!(!text.contains("intervals") && !text.contains("quantile_score"));
        }
        let body = r#"{"day":"2025-10-02","model":"ext-a","quantiles":[]}"#;
        let (s, text) = send(
            d.addr,
            "POST",
            "/api/v1/forecasts/day-ahead",
            Some(("application/json", body)),
            &[],
        )
        .await;
        assert_eq!(s, 401, "posting needs authentication too");
        assert!(!text.contains("intervals"));
        let bearer = format!("Bearer {TOKEN}");
        let (s, _) = send(
            d.addr,
            "POST",
            "/api/v1/forecasts/day-ahead",
            Some(("text/plain", "{}")),
            &[("Authorization", &bearer)],
        )
        .await;
        assert_eq!(s, 415);
    }
}

mod plan_api {
    use super::*;
    use flexpool_service::auth::{AuthConfig, hash_hex, parse_hashes, parse_networks};

    fn local() -> AuthConfig {
        AuthConfig {
            trusted: parse_networks("127.0.0.1/32").unwrap(),
            ..Default::default()
        }
    }
    use flexpool_service::config::{SERVICE_SCHEMA, ServiceConfig, resolve};

    const SCENARIO: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/scenarios/demo.toml"
    );
    const PORTFOLIO: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/portfolios/demo"
    );

    async fn start(auth: AuthConfig) -> Daemon {
        start_with(auth, "").await
    }

    /// The demo with `extra` appended to its portfolio.toml.
    async fn start_with(auth: AuthConfig, extra: &str) -> Daemon {
        let mut config =
            ServiceConfig::from_resolved(&resolve(SERVICE_SCHEMA, None, Vec::new()).unwrap());
        config.auth = std::sync::Arc::new(auth);
        let sandbox = flexpoold::sandbox::Sandbox::new(
            flexpoold::sandbox::load(std::path::Path::new(SCENARIO)).unwrap(),
        );
        let dir = std::path::Path::new(PORTFOLIO);
        let portfolio = flexpool_portfolio::parse(
            &(std::fs::read_to_string(dir.join("portfolio.toml")).unwrap() + extra),
            &std::fs::read_to_string(dir.join("assets.csv")).unwrap(),
        )
        .unwrap();
        let app = flexpoold::router(
            &config,
            flexpoold::Parts {
                sandbox: Some(sandbox),
                portfolio: Some(std::sync::Arc::new(portfolio)),
                ..Default::default()
            },
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = oneshot::channel();
        let done = tokio::spawn(serve(listener, app, Limits::default(), async {
            let _ = rx.await;
        }));
        Daemon {
            addr,
            stop: Some(tx),
            done,
        }
    }

    async fn get(addr: SocketAddr, path: &str, headers: &[(&str, &str)]) -> (u16, String) {
        let mut s = TcpStream::connect(addr).await.unwrap();
        let extra: String = headers
            .iter()
            .map(|(k, v)| format!("{k}: {v}\r\n"))
            .collect();
        s.write_all(
            format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n{extra}Connection: close\r\n\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out).await;
        let text = String::from_utf8_lossy(&out).into_owned();
        (
            text.split(' ')
                .nth(1)
                .and_then(|c| c.parse().ok())
                .unwrap_or(0),
            text,
        )
    }

    async fn plan(addr: SocketAddr, query: &str) -> serde_json::Value {
        let (s, text) = get(addr, &format!("/api/v1/plan/day-ahead{query}"), &[]).await;
        assert_eq!(s, 200, "{text}");
        json_body(&text)
    }

    /// The next day-ahead event (gate, publication), past the balancing ones.
    async fn advance(addr: SocketAddr) {
        loop {
            let mut s = TcpStream::connect(addr).await.unwrap();
            let body = r#"{"to":"next-gate"}"#;
            s.write_all(format!("POST /api/v1/sandbox/clock/advance HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
            let mut out = Vec::new();
            let _ = s.read_to_end(&mut out).await;
            let text = String::from_utf8_lossy(&out);
            if !(text.contains("\"fcr.") || text.contains("\"afrr.")) {
                break;
            }
        }
    }

    pub(crate) fn num(v: &serde_json::Value) -> f64 {
        v.as_f64()
            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
            .unwrap()
    }

    /// US1/AC1, plan/SR-004: before the gate every battery pool has a schedule within its limits,
    /// revenue with P10/P90, and orders within the market's price limits.
    #[tokio::test]
    async fn sr_004_the_plan_before_the_gate_stays_within_limits() {
        let d = start(local()).await;
        let p = plan(d.addr, "").await;
        assert_eq!(
            (
                p["committed"].as_bool(),
                p["published"].as_bool(),
                p["risk"].as_str()
            ),
            (Some(false), Some(false), Some("balanced"))
        );
        assert_eq!(p["issued_at"], "2025-10-01T05:00:00Z");
        assert_eq!(p["scenarios"], 200);
        let pools = p["pools"].as_array().unwrap();
        assert_eq!(pools.len(), 2, "both demo pools hold batteries");
        for pool in pools {
            let power = num(&pool["power_mw"]);
            let steps = pool["steps"].as_array().unwrap();
            assert_eq!(steps.len(), 96);
            for s in steps {
                let (c, dis, soc) = (
                    num(&s["charge_mw"]),
                    num(&s["discharge_mw"]),
                    num(&s["soc_percent"]),
                );
                assert!(c >= 0.0 && dis >= 0.0 && c + dis <= power + 0.011, "{s}");
                assert!((9.99..=90.01).contains(&soc), "{s}");
            }
            let r = &pool["revenue"];
            assert!(
                num(&r["p10"]) <= num(&r["expected"]) && num(&r["expected"]) <= num(&r["p90"]),
                "{r}"
            );
            assert!(pool["result"].is_null());
            for o in pool["orders"].as_array().unwrap() {
                let (mw, limit) = (num(&o["mw"]), num(&o["limit"]));
                assert!(mw > 0.0 && mw <= power, "{o}");
                assert!((-500.0..=4000.0).contains(&limit), "{o}");
                assert!(o["side"] == "buy" || o["side"] == "sell");
            }
        }
    }

    /// US2, plan/SR-003: from the gate on the plan is the gate's; after publication it carries its
    /// paper result, never above perfect foresight.
    /// 040-energybench/SR-001: every model planned once per day, risk and instant; a model switch is a cache hit.
    #[tokio::test]
    async fn sr_003_committed_at_the_gate_and_judged_after_publication() {
        let d = start(local()).await;
        let before = plan(d.addr, "").await;
        advance(d.addr).await; // 12:00 gate
        let gate = plan(d.addr, "").await;
        assert_eq!(
            (gate["committed"].as_bool(), gate["published"].as_bool()),
            (Some(true), Some(false))
        );
        assert_eq!(gate["issued_at"], "2025-10-01T10:00:00Z");
        assert!(
            gate["pools"][0]["result"].is_null(),
            "no result before publication"
        );
        assert_ne!(before["issued_at"], gate["issued_at"]);
        advance(d.addr).await; // 12:57 publication
        let after = plan(d.addr, "").await;
        assert_eq!(
            after["issued_at"], "2025-10-01T10:00:00Z",
            "still the gate's plan"
        );
        assert_eq!(
            after["pools"][0]["orders"],
            {
                let mut o = gate["pools"][0]["orders"].clone();
                for x in o.as_array_mut().unwrap() {
                    for k in ["filled", "filled_mw", "price"] {
                        x[k] = after["pools"][0]["orders"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .find(|y| y["start"] == x["start"])
                            .unwrap()[k]
                            .clone();
                    }
                }
                o
            },
            "the same orders"
        );
        for pool in after["pools"].as_array().unwrap() {
            let r = &pool["result"];
            assert!(
                num(&r["paper"]) > 0.0 && num(&r["paper"]) <= num(&r["perfect"]) + 1e-6,
                "{r}"
            );
            assert!(
                pool["orders"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|o| o["filled"].is_boolean())
            );
        }
        let b = get(d.addr, "/api/v1/plan/day-ahead/backtest", &[]).await;
        assert_eq!(b.0, 200, "{}", b.1);
        let b = json_body(&b.1);
        assert_eq!(b["days"].as_array().unwrap().len(), 14);
        // 040 US3: every model's bids over the same days, best capture first.
        let models = b["models"].as_array().unwrap();
        assert_eq!(models.len(), 6, "{b}");
        let perfect = num(&models[0]["perfect"]);
        for m in models {
            assert_eq!(m["days"].as_array().unwrap().len(), 14, "{m}");
            assert!(
                (num(&m["perfect"]) - perfect).abs() < 1e-6,
                "the same days and pools: {m}"
            );
            for pool in m["pools"].as_array().unwrap() {
                assert!(
                    num(&pool["capture"]) > 0.3 && num(&pool["capture"]) <= 1.0,
                    "{pool}"
                );
            }
        }
        assert!(
            models
                .windows(2)
                .all(|w| num(&w[0]["capture"]) >= num(&w[1]["capture"]))
        );
        assert_eq!(models.iter().filter(|m| m["current"] == true).count(), 1);
        assert!(
            models
                .iter()
                .any(|m| m["model"] == "ensemble" && m["current"] == true)
        );
        // Choosing another model moves the mark without planning every model again.
        let other = get(
            d.addr,
            "/api/v1/plan/day-ahead/backtest?model=naive-day",
            &[],
        )
        .await;
        assert_eq!(other.0, 200, "{}", other.1);
        assert!(other.1.contains("x-flexpool-cache: hit"), "{}", other.1);
        let other = json_body(&other.1);
        assert_eq!(other["model"], "naive-day");
        let marked: Vec<_> = other["models"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["current"] == true)
            .map(|m| m["model"].clone())
            .collect();
        assert_eq!(marked, ["naive-day"]);
    }

    /// US1/AC3, SC-002: cautious trades expected revenue for a better worst 10 %.
    #[tokio::test]
    async fn cautious_protects_the_tail() {
        let d = start(local()).await;
        let n = plan(d.addr, "?risk=neutral").await;
        let c = plan(d.addr, "?risk=cautious&model=naive-week").await;
        let c_blend = plan(d.addr, "?risk=cautious").await;
        assert_eq!(
            (c["model"].as_str(), c["risk"].as_str()),
            (Some("naive-week"), Some("cautious"))
        );
        for k in 0..2 {
            let (rn, rc) = (&n["pools"][k]["revenue"], &c_blend["pools"][k]["revenue"]);
            assert!(num(&rc["cvar10"]) >= num(&rn["cvar10"]) - 1.0, "{rn} {rc}");
            assert!(
                num(&rc["expected"]) <= num(&rn["expected"]) + 1.0,
                "{rn} {rc}"
            );
        }
    }

    /// US3/AC2, plan/SR-002: unknown risk 400, unknown model 404, a far day 400; identical requests
    /// are answered from the cache without solving again.
    #[tokio::test]
    async fn sr_002_choices_are_checked_and_work_is_cached() {
        let d = start(local()).await;
        let (s, text) = get(d.addr, "/api/v1/plan/day-ahead?risk=reckless", &[]).await;
        assert_eq!(s, 400);
        assert!(text.contains("neutral, balanced or cautious"));
        assert_eq!(
            get(d.addr, "/api/v1/plan/day-ahead?model=nope", &[])
                .await
                .0,
            404
        );
        assert_eq!(
            get(d.addr, "/api/v1/plan/day-ahead?day=2025-11-30", &[])
                .await
                .0,
            400
        );
        let first = get(d.addr, "/api/v1/plan/day-ahead", &[]).await.1;
        assert!(
            first
                .to_ascii_lowercase()
                .contains("x-flexpool-cache: miss"),
            "{first}"
        );
        for _ in 0..50 {
            let again = get(d.addr, "/api/v1/plan/day-ahead", &[]).await.1;
            assert!(again.to_ascii_lowercase().contains("x-flexpool-cache: hit"));
        }
    }

    /// plan/SR-001: without a token the plan is 401 and carries no plan data.
    #[tokio::test]
    async fn sr_001_the_plan_needs_authentication() {
        const TOKEN: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0";
        let d = start(AuthConfig {
            token_hashes: parse_hashes(&hash_hex(TOKEN)).unwrap(),
            ..Default::default()
        })
        .await;
        for path in ["/api/v1/plan/day-ahead", "/api/v1/plan/day-ahead/backtest"] {
            let (s, text) = get(d.addr, path, &[]).await;
            assert_eq!(s, 401, "{path}");
            assert!(
                !text.contains("orders")
                    && !text.contains("water_value")
                    && !text.contains("paper")
            );
        }
        let bearer = format!("Bearer {TOKEN}");
        assert_eq!(
            get(
                d.addr,
                "/api/v1/plan/day-ahead",
                &[("Authorization", &bearer)]
            )
            .await
            .0,
            200
        );
    }

    /// plan/SR-004: an efficiency above 100 % or a negative cycle cost is refused, naming the setting.
    #[test]
    fn sr_004_plan_settings_are_validated() {
        for (k, v) in [
            ("FLEXPOOL_PLAN_ROUND_TRIP_PERCENT", "120"),
            ("FLEXPOOL_PLAN_ROUND_TRIP_PERCENT", "0"),
            ("FLEXPOOL_PLAN_CYCLE_COST", "-5"),
        ] {
            let problems = resolve(
                &flexpoold::schema(),
                None,
                vec![(k.to_owned(), v.to_owned())],
            )
            .unwrap_err();
            let text = problems
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ");
            assert!(
                text.contains(
                    &k["FLEXPOOL_".len()..]
                        .to_ascii_lowercase()
                        .replacen('_', ".", 1)
                ),
                "{k}={v}: {text}"
            );
        }
        let ok = resolve(&flexpoold::schema(), None, Vec::new()).unwrap();
        assert_eq!(
            (
                ok.text("plan.round_trip_percent"),
                ok.text("plan.cycle_cost")
            ),
            ("88".to_owned(), "0".to_owned())
        );
    }

    /// Edge case: a pool without batteries is listed with its reason, not planned.
    #[tokio::test]
    async fn a_pool_without_batteries_is_skipped() {
        let d = start_with(local(), "\n[[pool]]\nid = \"west\"\nname = \"Pool West\"\n").await;
        let p = plan(d.addr, "").await;
        assert_eq!(p["pools"].as_array().unwrap().len(), 2);
        assert_eq!(p["skipped"][0]["pool"], "west");
        assert_eq!(p["skipped"][0]["reason"], "no-batteries");
    }

    const HEAT: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/heat/nahwaerme-nord.toml"
    );

    /// The demo with the heat site `files` (047).
    async fn start_heat(files: Option<flexpoold::plan::HeatFiles>) -> Daemon {
        let config =
            ServiceConfig::from_resolved(&resolve(SERVICE_SCHEMA, None, Vec::new()).unwrap());
        let sandbox = flexpoold::sandbox::Sandbox::new(
            flexpoold::sandbox::load(std::path::Path::new(SCENARIO)).unwrap(),
        );
        let portfolio = flexpoold::portfolio::load(std::path::Path::new(PORTFOLIO))
            .unwrap()
            .0;
        let app = flexpoold::router(
            &config,
            flexpoold::Parts {
                sandbox: Some(sandbox),
                portfolio: Some(std::sync::Arc::new(portfolio)),
                heat: files.map(std::sync::Arc::new),
                ..Default::default()
            },
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = oneshot::channel();
        let done = tokio::spawn(serve(listener, app, Limits::default(), async {
            let _ = rx.await;
        }));
        Daemon {
            addr,
            stop: Some(tx),
            done,
        }
    }

    fn demo_heat() -> flexpoold::plan::HeatFiles {
        let (site, demand) = flexpool_files::load_heat_site(std::path::Path::new(HEAT)).unwrap();
        flexpoold::plan::HeatFiles { site, demand }
    }

    /// 047-heat-site/SR-003, SR-004, US2/AC1: the heat site's day meets its demand in every
    /// interval within the tank's limits, shows what the tank saves, and is solved once.
    #[tokio::test]
    async fn heat_sr_004_the_heat_plan_meets_demand_and_is_solved_once() {
        let d = start_heat(Some(demo_heat())).await;
        let (s, text) = get(d.addr, "/api/v1/plan/heat", &[]).await;
        assert_eq!(s, 200, "{text}");
        assert!(text.to_ascii_lowercase().contains("x-flexpool-cache: miss"));
        let p = json_body(&text);
        assert_eq!(
            (p["site"].as_str(), p["day"].as_str(), p["prices"].as_str()),
            (Some("nahwaerme-nord"), Some("2025-10-02"), Some("forecast"))
        );
        assert_eq!(p["unit"]["kind"], "chp");
        let intervals = p["intervals"].as_array().unwrap();
        assert_eq!(
            intervals.len() * usize::from(p["minutes"].as_u64().unwrap() as u16),
            24 * 60
        );
        let tank = num(&p["tank_mwh"]);
        // The tank carries what the unit and the boiler make beyond the demand, less its standing
        // loss of 2 % a day: re-simulated here from the answer alone.
        let hours = p["minutes"].as_f64().unwrap() / 60.0;
        let keep = 0.98_f64.powf(hours / 24.0);
        let mut level = num(&p["start_mwh"]);
        for i in intervals {
            let supplied = num(&i["unit_heat_mw"]) + num(&i["boiler_mw"]);
            level = keep * level + hours * (supplied - num(&i["demand_mw"]));
            assert!((level - num(&i["tank_mwh"])).abs() < 5e-3, "{i}: {level}");
            assert!(
                num(&i["tank_mwh"]) >= -1e-3 && num(&i["tank_mwh"]) <= tank + 1e-3,
                "{i}"
            );
            assert!((0.0..=1.0 + 1e-4).contains(&num(&i["load"])), "{i}");
            level = num(&i["tank_mwh"]);
        }
        let (with, without) = (
            num(&p["with_tank"]["cost_eur"]),
            num(&p["without_tank"]["cost_eur"]),
        );
        assert!((without - with - num(&p["saving_eur"])).abs() < 0.02, "{p}");
        assert!(num(&p["saving_eur"]) > 0.0, "the demo's tank earns: {p}");
        assert!(
            num(&intervals.last().unwrap()["tank_mwh"]) >= num(&p["start_mwh"]) - 1e-3,
            "the day ends at least as full as it began"
        );
        let (_, again) = get(
            d.addr,
            "/api/v1/plan/heat?day=2025-10-02&model=ensemble",
            &[],
        )
        .await;
        assert!(
            again.to_ascii_lowercase().contains("x-flexpool-cache: hit"),
            "{again}"
        );
        // Once the auction's prices are published, the plan is priced on them.
        advance(d.addr).await;
        advance(d.addr).await;
        let (s, text) = get(d.addr, "/api/v1/plan/heat", &[]).await;
        assert_eq!(s, 200, "{text}");
        assert_eq!(json_body(&text)["prices"], "published");
        assert!(json_body(&text).get("issued_at").is_none());
    }

    /// 047-heat-site FR-008: no site is 404 naming the setting; a demand the site cannot meet is
    /// 409 naming the interval and the shortfall; a day without demand is 404.
    #[tokio::test]
    async fn heat_refusals_name_what_is_missing() {
        let d = start_heat(None).await;
        let (s, text) = get(d.addr, "/api/v1/plan/heat", &[]).await;
        assert_eq!(s, 404, "{text}");
        assert!(text.contains("heat.site"), "{text}");

        let mut files = demo_heat();
        let csv = std::fs::read_to_string(HEAT.replace(".toml", ".csv")).unwrap();
        let big: String = csv
            .lines()
            .map(|l| match l.split_once(',') {
                Some((t, _)) if t != "start_utc" => format!("{t},9.0\n"),
                _ => format!("{l}\n"),
            })
            .collect();
        files.demand = flexpool_portfolio::heat::Demand::parse(&big).unwrap();
        let d = start_heat(Some(files)).await;
        let (s, text) = get(d.addr, "/api/v1/plan/heat", &[]).await;
        assert_eq!(s, 409, "{text}");
        assert!(text.contains("MW short"), "{text}");

        let mut files = demo_heat();
        files.demand = flexpool_portfolio::heat::Demand::parse(
            "start_utc,heat_mw\n2025-09-01T00:00:00Z,1.0\n2025-09-01T01:00:00Z,1.0\n",
        )
        .unwrap();
        let d = start_heat(Some(files)).await;
        let (s, text) = get(d.addr, "/api/v1/plan/heat", &[]).await;
        assert_eq!(s, 404, "{text}");
        assert!(text.contains("no heat demand"), "{text}");
    }

    /// 047-heat-site/SR-005: the heat plan is a read tool, and nothing changes a heat plan.
    #[tokio::test]
    async fn heat_sr_005_the_heat_plan_is_a_read_tool_only() {
        let doc = flexpoold::openapi();
        let doc = serde_json::to_value(&doc).unwrap();
        let op = &doc["paths"]["/api/v1/plan/heat"];
        assert_eq!(op["get"]["x-mcp"]["tool"], "get_heat_plan");
        assert_eq!(op["get"]["x-mcp"]["level"], "read");
        for method in ["post", "put", "patch", "delete"] {
            assert!(op.get(method).is_none(), "{method} on the heat plan");
        }
    }
}

mod book_api {
    use super::*;
    use flexpool_service::auth::{AuthConfig, hash_hex, parse_hashes, parse_networks};
    use flexpool_service::config::{SERVICE_SCHEMA, ServiceConfig, resolve};

    const SCENARIO: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/scenarios/demo.toml"
    );
    const PORTFOLIO: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/portfolios/demo"
    );

    fn proxied() -> AuthConfig {
        AuthConfig {
            trusted: parse_networks("127.0.0.1/32").unwrap(),
            proxy_user_header: Some(http::HeaderName::from_static("x-forwarded-user")),
            ..Default::default()
        }
    }

    async fn start(auth: AuthConfig, plan: flexpoold::plan::Settings, extra: &str) -> Daemon {
        start_in(auth, plan, extra, std::path::Path::new(SCENARIO)).await
    }

    async fn start_in(
        auth: AuthConfig,
        plan: flexpoold::plan::Settings,
        extra: &str,
        scenario: &std::path::Path,
    ) -> Daemon {
        let mut config =
            ServiceConfig::from_resolved(&resolve(SERVICE_SCHEMA, None, Vec::new()).unwrap());
        config.auth = std::sync::Arc::new(auth);
        let sandbox = flexpoold::sandbox::Sandbox::new(flexpoold::sandbox::load(scenario).unwrap());
        let dir = std::path::Path::new(PORTFOLIO);
        let portfolio = flexpool_portfolio::parse(
            &(std::fs::read_to_string(dir.join("portfolio.toml")).unwrap() + extra),
            &std::fs::read_to_string(dir.join("assets.csv")).unwrap(),
        )
        .unwrap();
        start_portfolio(config, plan, sandbox, portfolio).await
    }

    async fn start_portfolio(
        config: ServiceConfig,
        plan: flexpoold::plan::Settings,
        sandbox: std::sync::Arc<flexpoold::sandbox::Sandbox>,
        portfolio: flexpool_portfolio::Portfolio,
    ) -> Daemon {
        let app = flexpoold::router(
            &config,
            flexpoold::Parts {
                sandbox: Some(sandbox),
                portfolio: Some(std::sync::Arc::new(portfolio)),
                plan,
                ..Default::default()
            },
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = oneshot::channel();
        let done = tokio::spawn(serve(listener, app, Limits::default(), async {
            let _ = rx.await;
        }));
        Daemon {
            addr,
            stop: Some(tx),
            done,
        }
    }

    async fn demo() -> Daemon {
        start(proxied(), flexpoold::plan::Settings::default(), "").await
    }

    async fn send(
        addr: SocketAddr,
        method: &str,
        path: &str,
        body: Option<(&str, &str)>,
        headers: &[(&str, &str)],
    ) -> (u16, String) {
        let mut s = TcpStream::connect(addr).await.unwrap();
        let mut extra: String = headers
            .iter()
            .map(|(k, v)| format!("{k}: {v}\r\n"))
            .collect();
        let payload = body.map_or("", |(_, b)| b);
        if let Some((ct, b)) = body {
            extra.push_str(&format!(
                "Content-Type: {ct}\r\nContent-Length: {}\r\n",
                b.len()
            ));
        }
        s.write_all(format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\n{extra}Connection: close\r\n\r\n{payload}").as_bytes())
            .await
            .unwrap();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out).await;
        let text = String::from_utf8_lossy(&out).into_owned();
        (
            text.split(' ')
                .nth(1)
                .and_then(|c| c.parse().ok())
                .unwrap_or(0),
            text,
        )
    }

    async fn post(addr: SocketAddr, path: &str, body: &str, user: &str) -> (u16, String) {
        send(
            addr,
            "POST",
            path,
            Some(("application/json", body)),
            &[("X-Forwarded-User", user)],
        )
        .await
    }

    async fn day_plan(addr: SocketAddr) -> serde_json::Value {
        let (s, text) = send(addr, "GET", "/api/v1/plan/day-ahead", None, &[]).await;
        assert_eq!(s, 200, "{text}");
        json_body(&text)
    }

    async fn book(addr: SocketAddr) -> serde_json::Value {
        let (s, text) = send(addr, "GET", "/api/v1/book/day-ahead", None, &[]).await;
        assert_eq!(s, 200, "{text}");
        json_body(&text)
    }

    /// The next day-ahead event (gate, publication), past the balancing ones.
    async fn advance(addr: SocketAddr) {
        loop {
            let (s, text) = send(
                addr,
                "POST",
                "/api/v1/sandbox/clock/advance",
                Some(("application/json", r#"{"to":"next-gate"}"#)),
                &[],
            )
            .await;
            assert_eq!(s, 200);
            if !(text.contains("\"fcr.") || text.contains("\"afrr.")) {
                break;
            }
        }
    }

    async fn journal(addr: SocketAddr) -> Vec<serde_json::Value> {
        let (s, text) = send(addr, "GET", "/api/v1/alarms", None, &[]).await;
        assert_eq!(s, 200);
        json_body(&text)["recent"].as_array().unwrap().clone()
    }

    /// A sandbox daemon over `portfolio_toml` whose journal is the file `journal` (a restart is a
    /// new daemon over the same file).
    async fn start_journaled(portfolio_toml: &str, journal: &std::path::Path) -> Daemon {
        start_journaled_with(
            portfolio_toml,
            journal,
            flexpoold::plan::Settings::default(),
        )
        .await
    }

    /// [`start_journaled`] with the plan's and the book's settings.
    async fn start_journaled_with(
        portfolio_toml: &str,
        journal: &std::path::Path,
        plan: flexpoold::plan::Settings,
    ) -> Daemon {
        let scenario = std::path::Path::new(SCENARIO);
        start_on(scenario, portfolio_toml, journal, plan).await
    }

    /// The demo portfolio on another scenario, its journal beside the scenario's file.
    async fn start_scenario(scenario: &std::path::Path) -> Daemon {
        let toml = std::fs::read_to_string(std::path::Path::new(PORTFOLIO).join("portfolio.toml"))
            .unwrap();
        let journal = scenario.with_file_name("journal.jsonl");
        start_on(
            scenario,
            &toml,
            &journal,
            flexpoold::plan::Settings::default(),
        )
        .await
    }

    async fn start_on(
        scenario: &std::path::Path,
        portfolio_toml: &str,
        journal: &std::path::Path,
        plan: flexpoold::plan::Settings,
    ) -> Daemon {
        let mut config =
            ServiceConfig::from_resolved(&resolve(SERVICE_SCHEMA, None, Vec::new()).unwrap());
        config.auth = std::sync::Arc::new(proxied());
        let sandbox = flexpoold::sandbox::Sandbox::new(flexpoold::sandbox::load(scenario).unwrap());
        let dir = std::path::Path::new(PORTFOLIO);
        let portfolio = std::sync::Arc::new(
            flexpool_portfolio::parse(
                portfolio_toml,
                &std::fs::read_to_string(dir.join("assets.csv")).unwrap(),
            )
            .unwrap(),
        );
        // Live telemetry, so the journal is the file (the sandbox keeps its journal in memory);
        // forecasts and prices still come from the scenario.
        let telemetry =
            flexpoold::telemetry::Telemetry::for_parts(std::sync::Arc::clone(&portfolio), None);
        let alarms =
            flexpoold::alarms::Alarms::open(std::sync::Arc::clone(&telemetry), Some(journal), None)
                .unwrap();
        let app = flexpoold::router(
            &config,
            flexpoold::Parts {
                sandbox: Some(sandbox),
                portfolio: Some(portfolio),
                telemetry: Some(telemetry),
                alarms: Some(alarms),
                plan,
                ..Default::default()
            },
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = oneshot::channel();
        let done = tokio::spawn(serve(listener, app, Limits::default(), async {
            let _ = rx.await;
        }));
        Daemon {
            addr,
            stop: Some(tx),
            done,
        }
    }

    async fn controls(addr: SocketAddr) -> serde_json::Value {
        let (s, text) = send(addr, "GET", "/api/v1/book/controls", None, &[]).await;
        assert_eq!(s, 200, "{text}");
        json_body(&text)
    }

    fn control<'a>(c: &'a serde_json::Value, id: &str) -> &'a serde_json::Value {
        c["controls"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == id)
            .unwrap_or_else(|| panic!("no control {id}: {c}"))
    }

    /// 029-trading-controls/SR-001, 029-trading-controls/SR-002: the controls show the limits the
    /// checks enforce, gaps first and naming their keys, never a secret; the fingerprint is
    /// stable and follows a limit; every piece of evidence is a test in this repository.
    #[tokio::test]
    async fn sr_001_002_the_controls_show_what_the_checks_enforce() {
        let auth = AuthConfig {
            token_hashes: vec![[0xab; 32]],
            ..proxied()
        };
        let five = flexpoold::plan::Settings {
            max_order_mw: 5,
            ..Default::default()
        };
        let d = start(auth.clone(), five, "").await;
        let c = controls(d.addr).await;
        assert!(c["fingerprint"].as_str().unwrap().starts_with("sha256:"));
        assert_eq!(
            c["fingerprint"],
            controls(d.addr).await["fingerprint"],
            "stable"
        );
        assert_eq!(c["sandbox"], true);
        // The same limit as the check the release runs.
        let order = control(&c, "order-size");
        assert_eq!(order["status"], "in-force");
        assert_eq!(order["settings"][0]["key"], "book.max_order_mw");
        assert_eq!(order["settings"][0]["value"], "5");
        let b = book(d.addr).await;
        let check = b["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == "order-size")
            .unwrap();
        assert_eq!(check["limit"], 5.0);
        // Every check the release runs is a control (029 SC-001); the halt check is the kill switch.
        for check in b["checks"].as_array().unwrap() {
            let id = check["id"].as_str().unwrap();
            control(&c, if id == "halt" { "kill-switch" } else { id });
        }
        // Off is a gap naming the key; gaps come first.
        let day_buy = control(&c, "day-buy");
        assert_eq!(day_buy["status"], "gap");
        assert_eq!(day_buy["settings"][0]["key"], "book.max_day_buy_eur");
        assert_eq!(
            control(&c, "journal")["status"],
            "gap",
            "the sandbox journal is memory"
        );
        assert_eq!(c["controls"][0]["status"], "gap");
        assert_eq!(control(&c, "price-limits")["status"], "in-force");
        // A secret is only configured or not.
        let auth_c = control(&c, "authentication");
        assert_eq!(auth_c["settings"][0]["value"], "configured");
        assert!(!c.to_string().contains("abab"), "no token hash: {c}");
        // Another limit, another fingerprint.
        let six = start(
            auth,
            flexpoold::plan::Settings {
                max_order_mw: 6,
                ..Default::default()
            },
            "",
        )
        .await;
        assert_ne!(c["fingerprint"], controls(six.addr).await["fingerprint"]);
        // Every piece of evidence names a test that exists (029 FR-008).
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut sources = String::new();
        for dir in ["crates", "services"] {
            for entry in walk(&root.join(dir)) {
                if entry.extension().is_some_and(|e| e == "rs") {
                    sources.push_str(&std::fs::read_to_string(&entry).unwrap());
                }
            }
        }
        for control in c["controls"].as_array().unwrap() {
            for test in control["evidence"].as_array().unwrap() {
                let name = test.as_str().unwrap();
                assert!(
                    sources.contains(&format!("fn {name}(")),
                    "{}: no test {name}",
                    control["id"]
                );
            }
        }
    }

    fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() && !p.ends_with("target") && !p.ends_with("node_modules") {
                out.extend(walk(&p));
            } else {
                out.push(p);
            }
        }
        out
    }

    /// 029-trading-controls/SR-003: the release records the controls in force; after a restart
    /// with another limit, the replay says the controls changed and still proves the orders.
    #[tokio::test]
    async fn sr_003_the_release_records_its_controls() {
        let original =
            std::fs::read_to_string(std::path::Path::new(PORTFOLIO).join("portfolio.toml"))
                .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("journal.jsonl");
        let mut d = start_journaled(&original, &file).await;
        let before = controls(d.addr).await["fingerprint"].clone();
        assert_eq!(
            control(&controls(d.addr).await, "journal")["status"],
            "in-force"
        );
        release_and_publish(d.addr).await;
        let rec = journal(d.addr)
            .await
            .into_iter()
            .find(|r| r["kind"] == "released")
            .unwrap();
        assert!(
            rec["text"]
                .as_str()
                .unwrap()
                .contains(&format!("controls={}", before.as_str().unwrap())),
            "{rec}"
        );
        let (_, rep) = send(d.addr, "GET", "/api/v1/book/day-ahead/replay", None, &[]).await;
        let rep = json_body(&rep);
        assert_eq!(rep["controls_current_match"], true, "{rep}");
        d.stop.take().unwrap().send(()).unwrap();
        let _ = (&mut d.done).await;

        let d = start_journaled_with(
            &original,
            &file,
            flexpoold::plan::Settings {
                max_day_buy_eur: 50_000,
                ..Default::default()
            },
        )
        .await;
        let (_, rep) = send(d.addr, "GET", "/api/v1/book/day-ahead/replay", None, &[]).await;
        let rep = json_body(&rep);
        assert_eq!(rep["controls_recorded"], before);
        assert_eq!(rep["controls_current_match"], false, "{rep}");
        assert_ne!(rep["controls_current"], before);
        assert_eq!(rep["identical"], true, "the orders still verify: {rep}");
    }

    async fn nomination(addr: SocketAddr) -> serde_json::Value {
        let (s, text) = send(addr, "GET", "/api/v1/book/day-ahead/nomination", None, &[]).await;
        assert_eq!(s, 200, "{text}");
        json_body(&text)
    }

    /// Releases today's plan as alice and moves the clock past the auction.
    async fn release_and_publish(addr: SocketAddr) {
        let (s, text) = post(addr, "/api/v1/book/day-ahead/release", "{}", "alice").await;
        assert_eq!(s, 200, "{text}");
        advance(addr).await;
        advance(addr).await;
    }

    /// 028-umbrella-train/SR-003, 028-umbrella-train/SR-004, D32: a restart restores the release from the journal with the routes it
    /// was released with; a later route edit shows as the pool's next route and changes nothing
    /// nominated; a release to another route has another revision and the same order digest.
    #[tokio::test]
    async fn sr_003_004_a_release_survives_a_restart_with_its_routes() {
        let original =
            std::fs::read_to_string(std::path::Path::new(PORTFOLIO).join("portfolio.toml"))
                .unwrap();
        // nord's counterparty corrected after the release (another valid EIC).
        let edited = original.replacen(
            "counterparty = \"11XFLEXPOOL-TRDF\"",
            "counterparty = \"11XFLEXPOOLSUEDG\"",
            1,
        );
        assert_ne!(original, edited);
        let dir = tempfile::tempdir().unwrap();
        let journal = dir.path().join("journal.jsonl");

        let mut d = start_journaled(&original, &journal).await;
        release_and_publish(d.addr).await;
        let before = nomination(d.addr).await;
        assert!(before["revision"].as_str().unwrap().starts_with("sha256:"));
        assert_eq!(before, nomination(d.addr).await, "every read is the same");
        let (_, rec) = send(d.addr, "GET", "/api/v1/book/day-ahead/replay", None, &[]).await;
        let recorded = json_body(&rec)["routes_recorded"].clone();
        assert!(recorded.is_string(), "{rec}");
        d.stop.take().unwrap().send(()).unwrap();
        let _ = (&mut d.done).await;

        // The restart: the portfolio now names another counterparty for nord.
        let mut d = start_journaled(&edited, &journal).await;
        advance(d.addr).await;
        advance(d.addr).await;
        let after = nomination(d.addr).await;
        assert_eq!(after["revision"], before["revision"], "the same nomination");
        assert_eq!(after["release"], before["release"]);
        let nord = |n: &serde_json::Value| {
            n["pools"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["pool"] == "nord")
                .unwrap()
                .clone()
        };
        assert_eq!(nord(&after)["route"]["counterparty"], "11XFLEXPOOL-TRDF");
        let positions = book(d.addr).await["positions"].clone();
        let pos = positions
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["pool"] == "nord")
            .unwrap();
        assert_eq!(pos["route"]["counterparty"], "11XFLEXPOOL-TRDF");
        assert_eq!(pos["next_route"]["counterparty"], "11XFLEXPOOLSUEDG");
        let sued = positions
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["pool"] == "sued")
            .unwrap();
        assert!(
            sued["next_route"].is_null(),
            "an unchanged route has no next route"
        );
        let (_, rep) = send(d.addr, "GET", "/api/v1/book/day-ahead/replay", None, &[]).await;
        let rep = json_body(&rep);
        assert_eq!(rep["routes_recorded"], recorded);
        assert_eq!(rep["routes_current_match"], false);
        assert_eq!(
            rep["identical"], true,
            "a route edit is no failed replay: {rep}"
        );
        d.stop.take().unwrap().send(()).unwrap();
        let _ = (&mut d.done).await;

        // A release made with the edited route: another revision, the same orders.
        let other = tempfile::tempdir().unwrap();
        let d = start_journaled(&edited, &other.path().join("journal.jsonl")).await;
        release_and_publish(d.addr).await;
        let edited_n = nomination(d.addr).await;
        assert_eq!(edited_n["release"]["digest"], before["release"]["digest"]);
        assert_ne!(edited_n["revision"], before["revision"]);
        assert_eq!(nord(&edited_n)["route"]["counterparty"], "11XFLEXPOOLSUEDG");

        // 049-ess-sender/SR-003: another submitter alone is another nomination: the revision covers
        // who transmits it.
        let resent = original.replacen(
            "tso_mp_id = \"9900000000011\"\n",
            "tso_mp_id = \"9900000000011\"\nsubmitter = \"9900000000037\"\n",
            1,
        );
        assert_ne!(resent, original, "the demo names nord's MP-ID as expected");
        let third = tempfile::tempdir().unwrap();
        let d = start_journaled(&resent, &third.path().join("journal.jsonl")).await;
        release_and_publish(d.addr).await;
        let resent_n = nomination(d.addr).await;
        assert_eq!(resent_n["release"]["digest"], before["release"]["digest"]);
        assert_ne!(resent_n["revision"], before["revision"]);
        assert_eq!(nord(&resent_n)["route"]["submitter"], "9900000000037");
        assert!(nord(&before)["route"].get("submitter").is_none());
        assert_eq!(
            nord(&resent_n)["route"]["sender"],
            nord(&resent_n)["route"]["balance_group"]
        );
    }

    /// 049-ess-sender/SR-001: the nomination writes a valid ESS document with the standalone writer:
    /// the pool's Bilanzkreis sends and is a party of every series, a service provider only
    /// transmits; a series that names the Bilanzkreis as its own counterparty is refused.
    #[tokio::test]
    async fn ess_sr_001_the_nomination_writes_a_valid_ess_document() {
        use entsoe::schedule::{Flow, Quantity, ScheduleError, ScheduleMessage, Series};
        let dir = tempfile::tempdir().unwrap();
        let toml = std::fs::read_to_string(std::path::Path::new(PORTFOLIO).join("portfolio.toml"))
            .unwrap();
        let d = start_journaled(&toml, &dir.path().join("journal.jsonl")).await;
        release_and_publish(d.addr).await;
        let n = nomination(d.addr).await;
        let day: entsoe::jiff::civil::Date = n["day"].as_str().unwrap().parse().unwrap();
        let eic = |v: &serde_json::Value| -> entsoe::Eic { v.as_str().unwrap().parse().unwrap() };
        let kw = |v: &serde_json::Value| -> Vec<Quantity> {
            v.as_array()
                .unwrap()
                .iter()
                .map(|q| Quantity::from_kw(q.as_u64().unwrap()).unwrap())
                .collect()
        };
        let mut provided = 0;
        for p in n["pools"].as_array().unwrap() {
            let r = &p["route"];
            provided += usize::from(r.get("submitter").is_some());
            assert_eq!(r["sender"], r["balance_group"], "{p}");
            let message = |counterparty: entsoe::Eic| ScheduleMessage {
                id: format!("FLEXPOOL{}", p["pool"].as_str().unwrap().to_uppercase()),
                revision: 1,
                sender: eic(&r["sender"]),
                receiver: eic(&r["tso"]),
                area: eic(&r["control_area"]),
                day,
                created_at: "2025-10-01T11:00:00Z".parse().unwrap(),
                series: vec![
                    Series {
                        id: "Sell".into(),
                        revision: 1,
                        flow: Flow::Sale { to: counterparty },
                        quantities: kw(&p["sell_kw"]),
                    },
                    Series {
                        id: "Buy".into(),
                        revision: 1,
                        flow: Flow::Purchase { from: counterparty },
                        quantities: kw(&p["buy_kw"]),
                    },
                ],
            };
            let xml = message(eic(&r["counterparty"])).to_xml().unwrap();
            let bk = r["balance_group"].as_str().unwrap();
            assert!(
                xml.contains(&format!(
                    r#"<SenderIdentification v="{bk}" codingScheme="A01"/><SenderRole v="A08"/>"#
                )),
                "{xml}"
            );
            // The Bilanzkreis is the out party of the sale and the in party of the purchase.
            assert!(xml.contains(&format!(r#"<OutParty v="{bk}""#)), "{xml}");
            assert!(xml.contains(&format!(r#"<InParty v="{bk}""#)), "{xml}");
            // A national Y-coded Bilanzkreis (BDEW EIC guide § 3.5.1) is a counterparty, as rubo4e
            // 0.16 allows it; the redispatch pseudo-party, also a Y code, is no balancing group.
            let y = message("11YFLEXPOOL-BK25".parse().unwrap()).to_xml();
            assert!(y.is_ok(), "{y:?}");
            assert!(matches!(
                message("11YD-1111-0001-7".parse().unwrap()).to_xml(),
                Err(ScheduleError::ReservedCode { .. })
            ));
            // Trading with itself is no flow: refused by the writer.
            assert!(matches!(
                message(eic(&r["balance_group"])).to_xml(),
                Err(ScheduleError::SelfTrade(_))
            ));
        }
        assert_eq!(
            provided, 1,
            "the demo's Süd is transmitted by a service provider"
        );
    }

    /// 028-umbrella-train/SR-003: a pool released without a route stays un-nominable for that release, even once
    /// the portfolio names one; the route is the next release's.
    #[tokio::test]
    async fn sr_003_a_route_added_after_the_release_is_the_next_releases() {
        let original =
            std::fs::read_to_string(std::path::Path::new(PORTFOLIO).join("portfolio.toml"))
                .unwrap();
        let nord_route = "[pool.fahrplan]\nbalance_group = \"11XFLEXPOOLNORDQ\"\ncounterparty = \"11XFLEXPOOL-TRDF\"\ncontrol_area = \"10YDE-EON------1\"\ntso = \"10XDE-EON-NETZ-C\"\ntso_mp_id = \"9900000000011\"\n";
        let without = original.replacen(nord_route, "", 1);
        assert_ne!(original, without, "the demo names nord's route as expected");
        let dir = tempfile::tempdir().unwrap();
        let journal = dir.path().join("journal.jsonl");

        let mut d = start_journaled(&without, &journal).await;
        release_and_publish(d.addr).await;
        let before = nomination(d.addr).await;
        d.stop.take().unwrap().send(()).unwrap();
        let _ = (&mut d.done).await;

        let d = start_journaled(&original, &journal).await;
        advance(d.addr).await;
        advance(d.addr).await;
        let after = nomination(d.addr).await;
        assert_eq!(after["revision"], before["revision"]);
        let nord = after["pools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["pool"] == "nord")
            .unwrap()
            .clone();
        assert!(nord["route"].is_null(), "{nord}");
        let positions = book(d.addr).await["positions"].clone();
        let pos = positions
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["pool"] == "nord")
            .unwrap()
            .clone();
        assert!(pos["route"].is_null(), "{pos}");
        assert_eq!(pos["next_route"]["balance_group"], "11XFLEXPOOLNORDQ");
    }

    /// US1, US3, book/SR-003: before the gate every check passes; the release is journaled with who,
    /// plan key and digest; after publication the positions and the Fahrplan come from it.
    #[tokio::test]
    async fn sr_003_release_is_journaled_and_becomes_the_position() {
        let d = demo().await;
        let b = book(d.addr).await;
        assert_eq!(
            (
                b["gate_passed"].as_bool(),
                b["can_release"].as_bool(),
                b["halt"]["halted"].as_bool()
            ),
            (Some(false), Some(true), Some(false))
        );
        let ids: Vec<_> = b["checks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["id"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            ids,
            [
                "order-size",
                "day-buy",
                "price-limits",
                "units",
                "members",
                "gate",
                "halt"
            ]
        );
        assert!(
            b["checks"]
                .as_array()
                .unwrap()
                .iter()
                .all(|c| c["passed"] == true)
        );
        assert!(b["release"].is_null());
        let (s, text) = post(d.addr, "/api/v1/book/day-ahead/release", "{}", "alice").await;
        assert_eq!(s, 200, "{text}");
        let after = json_body(&text);
        let r = &after["release"];
        assert_eq!(
            (r["by"].as_str(), r["model"].as_str(), r["risk"].as_str()),
            (Some("alice"), Some("ensemble"), Some("balanced"))
        );
        assert_eq!(r["digest"].as_str().unwrap().len(), 64);
        let rec = journal(d.addr)
            .await
            .into_iter()
            .find(|r| r["kind"] == "released")
            .expect("a released record");
        assert_eq!(rec["who"], "alice");
        let text = rec["text"].as_str().unwrap();
        assert!(
            text.starts_with("day=2025-10-02 model=ensemble risk=balanced issued=2025-10-01T05:00:00Z round_trip=88 cycle_cost=0 max_order_mw=0 n1=true rules=sha256:")
                && text.contains(&format!("digest=sha256:{} routes=sha256:", r["digest"].as_str().unwrap()))
                // 028-umbrella-train/SR-003: the routes in full, so a restart restores them;
                // 049-ess-sender/SR-003: the submitter last, `-` for none.
                && text.contains(" route.nord=11XFLEXPOOLNORDQ|11XFLEXPOOL-TRDF|10YDE-EON------1|10XDE-EON-NETZ-C|9900000000011|- ")
                && text.contains(" route.sued=11XFLEXPOOLSUEDG|11XFLEXPOOL-TRDF|10YDE-EON------1|10XDE-EON-NETZ-C|9900000000011|9900000000029"),
            "{text}"
        );
        // Before publication: no positions, no Fahrplan.
        assert_eq!(
            send(
                d.addr,
                "GET",
                "/api/v1/book/day-ahead/schedule.csv",
                None,
                &[]
            )
            .await
            .0,
            425
        );
        advance(d.addr).await;
        advance(d.addr).await;
        let b = book(d.addr).await;
        let positions = b["positions"].as_array().unwrap();
        assert_eq!(positions.len(), 2);
        for p in positions {
            assert!(
                p["sold_mwh"].as_f64().unwrap() > 0.0 && p["bought_mwh"].as_f64().unwrap() > 0.0,
                "{p}"
            );
            assert!(p["filled"].as_u64().unwrap() > 0);
        }
        let (s, csv) = send(
            d.addr,
            "GET",
            "/api/v1/book/day-ahead/schedule.csv",
            None,
            &[],
        )
        .await;
        assert_eq!(s, 200);
        assert!(csv.contains("content-type: text/csv"), "{csv}");
        let body = csv.split("\r\n\r\n").nth(1).unwrap();
        let rows: Vec<&str> = body.lines().collect();
        assert_eq!(rows[0], "pool,start_utc,end_utc,mw");
        assert_eq!(rows.len(), 1 + 2 * 96, "one row per pool and quarter hour");
        // SC-003: the Fahrplan's MWh equal the positions.
        let sold: f64 = rows[1..]
            .iter()
            .filter(|r| r.starts_with("\"nord\""))
            .map(|r| r.rsplit(',').next().unwrap().parse::<f64>().unwrap())
            .filter(|v| *v > 0.0)
            .sum::<f64>()
            * 0.25;
        let want = positions.iter().find(|p| p["pool"] == "nord").unwrap()["sold_mwh"]
            .as_f64()
            .unwrap();
        assert!((sold - want).abs() < 0.01, "{sold} vs {want}");

        // fahrplan/SR-002: the nomination agrees with the CSV in every quarter, to the kW.
        let (s, text) = send(
            d.addr,
            "GET",
            "/api/v1/book/day-ahead/nomination",
            None,
            &[],
        )
        .await;
        assert_eq!(s, 200, "{text}");
        let n = json_body(&text);
        assert_eq!(
            (
                n["day"].as_str(),
                n["quarters"].as_u64(),
                n["resolution"].as_str()
            ),
            (Some("2025-10-02"), Some(96), Some("PT15M"))
        );
        assert_eq!(n["release"]["digest"], after["release"]["digest"]);
        let pools = n["pools"].as_array().unwrap();
        assert_eq!(pools.len(), 2);
        for p in pools {
            let id = p["pool"].as_str().unwrap();
            assert!(
                p["route"]["balance_group"]
                    .as_str()
                    .unwrap()
                    .starts_with("11X"),
                "{p}"
            );
            assert_eq!(p["route"]["sender"], p["route"]["balance_group"], "{p}");
            let (sell, buy) = (
                p["sell_kw"].as_array().unwrap(),
                p["buy_kw"].as_array().unwrap(),
            );
            assert_eq!((sell.len(), buy.len()), (96, 96));
            let csv: Vec<f64> = rows[1..]
                .iter()
                .filter(|r| r.starts_with(&format!("\"{id}\"")))
                .map(|r| r.rsplit(',').next().unwrap().parse().unwrap())
                .collect();
            for ((s, b), mw) in sell.iter().zip(buy).zip(&csv) {
                let (s, b) = (s.as_i64().unwrap(), b.as_i64().unwrap());
                assert!(
                    s >= 0 && b >= 0 && (s == 0 || b == 0),
                    "one direction: {s} {b}"
                );
                assert!(
                    ((s - b) as f64 - mw * 1000.0).abs() <= 0.5 + 1e-6,
                    "{id}: {s}-{b} vs {mw}"
                );
            }
        }
        let route = &positions.iter().find(|p| p["pool"] == "nord").unwrap()["route"];
        assert_eq!(route["tso"], "10XDE-EON-NETZ-C");
    }

    /// US2, book/SR-002, SR-003: a halt withdraws the release, refuses a new one and is journaled;
    /// a resume needs a reason; withdrawn orders stay withdrawn and nothing is traded.
    #[tokio::test]
    async fn sr_002_the_kill_switch_withdraws_and_refuses() {
        let d = demo().await;
        assert_eq!(
            post(d.addr, "/api/v1/book/day-ahead/release", "{}", "alice")
                .await
                .0,
            200
        );
        let (s, _) = post(d.addr, "/api/v1/book/halt", r#"{"reason":""}"#, "bob").await;
        assert_eq!(s, 400, "a reason is required");
        let (s, _) = post(
            d.addr,
            "/api/v1/book/halt",
            "{\"reason\":\"bad\\u0007\"}",
            "bob",
        )
        .await;
        assert_eq!(s, 400, "no control characters");
        let (s, text) = post(
            d.addr,
            "/api/v1/book/halt",
            r#"{"reason":"venue outage"}"#,
            "bob",
        )
        .await;
        assert_eq!(s, 200, "{text}");
        let h = json_body(&text);
        assert_eq!(
            (
                h["halted"].as_bool(),
                h["by"].as_str(),
                h["reason"].as_str()
            ),
            (Some(true), Some("bob"), Some("venue outage"))
        );
        let b = book(d.addr).await;
        assert_eq!(b["release"]["withdrawn_by"], "bob");
        assert_eq!(b["can_release"], false);
        assert!(
            b["checks"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["id"] == "halt" && c["passed"] == false)
        );
        let (s, text) = post(d.addr, "/api/v1/book/day-ahead/release", "{}", "alice").await;
        assert_eq!(s, 409, "{text}");
        assert!(text.contains("halt"), "{text}");
        let kinds: Vec<String> = journal(d.addr)
            .await
            .iter()
            .map(|r| r["kind"].as_str().unwrap_or("").to_owned())
            .collect();
        for k in ["released", "halted", "withdrawn"] {
            assert!(kinds.iter().any(|x| x == k), "{k} in {kinds:?}");
        }
        let (s, _) = send(d.addr, "GET", "/api/v1/book/halt", None, &[]).await;
        assert_eq!(s, 200);
        assert_eq!(
            post(
                d.addr,
                "/api/v1/book/resume",
                r#"{"reason":"venue back"}"#,
                "carol"
            )
            .await
            .0,
            200
        );
        assert_eq!(
            post(
                d.addr,
                "/api/v1/book/resume",
                r#"{"reason":"twice"}"#,
                "carol"
            )
            .await
            .0,
            409,
            "not halted"
        );
        let b = book(d.addr).await;
        assert!(
            !b["release"]["withdrawn_at"].is_null(),
            "withdrawn stays withdrawn"
        );
        advance(d.addr).await;
        advance(d.addr).await;
        let b = book(d.addr).await;
        assert!(
            b["positions"].as_array().unwrap().is_empty(),
            "nothing traded"
        );
        let (s, _) = send(
            d.addr,
            "GET",
            "/api/v1/book/day-ahead/nomination",
            None,
            &[],
        )
        .await;
        assert_eq!(
            s, 404,
            "fahrplan/SR-002: a withdrawn release is not nominated"
        );
        assert_eq!(
            send(
                d.addr,
                "GET",
                "/api/v1/book/day-ahead/schedule.csv",
                None,
                &[]
            )
            .await
            .0,
            404
        );
        // The handover lists the trading events.
        let (s, text) = send(d.addr, "GET", "/api/v1/handover?hours=24", None, &[]).await;
        assert_eq!(s, 200);
        assert!(
            json_body(&text)["trading"].as_array().unwrap().len() >= 4,
            "{text}"
        );
    }

    // ── 030-intraday-auction ─────────────────────────────────────────────────────────────────

    const IDA_OPEN: &str = "2025-10-01T13:00:00+02:00";
    const IDA_CLOSED: &str = "2025-10-01T15:10:00+02:00";
    const IDA_PUBLISHED: &str = "2025-10-01T15:30:00+02:00";

    /// IDA2 is decided from 15:20 to 22:00, IDA3 from 22:20 to 10:00 on the delivery day.
    const IDA2_OPEN: &str = "2025-10-01T15:30:00+02:00";
    const IDA3_OPEN: &str = "2025-10-01T22:30:00+02:00";
    const IDA3_PUBLISHED: &str = "2025-10-02T10:20:00+02:00";

    async fn release_ida(addr: SocketAddr, auction: &str) -> (u16, String) {
        let body = format!(r#"{{"auction":"{auction}"}}"#);
        post(addr, "/api/v1/book/intraday/release", &body, "alice").await
    }

    /// Releases the day-ahead plan and moves to the open IDA1 window.
    async fn release_da_then_open(addr: SocketAddr) -> serde_json::Value {
        let (s, text) = post(addr, "/api/v1/book/day-ahead/release", "{}", "alice").await;
        assert_eq!(s, 200, "{text}");
        advance_to(addr, IDA_OPEN).await;
        book(addr).await
    }

    fn check<'a>(checks: &'a serde_json::Value, id: &str) -> &'a serde_json::Value {
        checks
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .unwrap_or_else(|| panic!("no check {id}: {checks}"))
    }

    /// 030-intraday-auction/SR-002: IDA1 is offered only after the day-ahead results, with a gain
    /// per pool and the checks on the position after it; the gain threshold keeps a pool's
    /// position; without a day-ahead release, after the gate and under a halt it is refused.
    #[tokio::test]
    async fn ida_sr_002_offered_after_the_results_and_refused_without_them() {
        let d = demo().await;
        let b = book(d.addr).await;
        assert_eq!(
            b["intraday"][0]["state"], "unavailable",
            "{}",
            b["intraday"][0]
        );
        assert!(
            b["intraday"][0]["reason"]
                .as_str()
                .unwrap()
                .contains("day-ahead")
        );
        let (s, text) = release_ida(d.addr, "ida1").await;
        assert_eq!(s, 409, "nothing to correct before the day-ahead: {text}");
        assert!(text.contains("day-ahead"), "{text}");

        let (s, text) = post(d.addr, "/api/v1/book/day-ahead/release", "{}", "alice").await;
        assert_eq!(s, 200, "{text}");
        assert_eq!(
            book(d.addr).await["intraday"][0]["state"],
            "waiting",
            "released, the day-ahead results not out yet"
        );
        advance_to(d.addr, IDA_OPEN).await;
        let b = book(d.addr).await;
        let ida = &b["intraday"][0];
        assert_eq!(ida["state"], "open", "{ida}");
        assert_eq!(ida["can_release"], true, "{ida}");
        assert!(ida["issued_at"].as_str().is_some());
        let pools = ida["pools"].as_array().unwrap();
        assert!(!pools.is_empty());
        for p in pools {
            let g = &p["gain"];
            assert!(g["p10"].as_f64() <= g["expected"].as_f64(), "{p}");
            assert!(g["expected"].as_f64() <= g["p90"].as_f64(), "{p}");
            assert_eq!(p["kept"], p["orders"] == 0, "{p}");
        }
        // The order-size check compares the net position per quarter, not the change.
        let size = check(&ida["checks"], "order-size");
        assert_eq!(size["passed"], true);
        assert!(size["value"].as_f64().unwrap() > 0.0);
        assert_eq!(
            check(&ida["checks"], "price-limits")["detail"],
            "-9999 … 9999 EUR/MWh"
        );
        // Identical for every read: one plan per day-ahead release.
        assert_eq!(book(d.addr).await["intraday"][0], *ida);

        // A halt refuses it, naming the halt.
        let (s, _) = post(
            d.addr,
            "/api/v1/book/halt",
            r#"{"reason":"desk drill"}"#,
            "bob",
        )
        .await;
        assert_eq!(s, 200);
        let (s, text) = release_ida(d.addr, "ida1").await;
        assert_eq!(s, 409);
        assert!(text.contains("halt"), "{text}");
        let (s, _) = post(
            d.addr,
            "/api/v1/book/resume",
            r#"{"reason":"drill over"}"#,
            "bob",
        )
        .await;
        assert_eq!(s, 200);

        // After the gate it is closed.
        advance_to(d.addr, IDA_CLOSED).await;
        assert_eq!(book(d.addr).await["intraday"][0]["state"], "closed");
        let (s, text) = release_ida(d.addr, "ida1").await;
        assert_eq!(s, 409);
        assert!(text.contains("gate"), "{text}");
        assert!(
            journal(d.addr)
                .await
                .iter()
                .all(|r| r["kind"] != "released-ida1"),
            "nothing recorded"
        );

        // A threshold above every expected gain keeps every pool's position.
        let keep = start(
            proxied(),
            flexpoold::plan::Settings {
                ida_min_gain_eur: 100_000,
                ..Default::default()
            },
            "",
        )
        .await;
        let ida = release_da_then_open(keep.addr).await["intraday"][0].clone();
        assert_eq!(ida["min_gain_eur"], 100_000);
        assert!(
            ida["pools"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p["kept"] == true && p["orders"] == 0),
            "{ida}"
        );
        assert_eq!(ida["can_release"], false);
    }

    /// 030-intraday-auction/SR-002: the purchase limit counts the day-ahead and the IDA1
    /// purchases together, so an IDA1 change that passes alone is refused.
    #[tokio::test]
    async fn ida_sr_002_the_purchase_limit_counts_every_auction() {
        let free = demo().await;
        let b = release_da_then_open(free.addr).await;
        let da_buy = b["release"]["buy_eur"].as_f64().unwrap();
        let both = check(&b["intraday"][0]["checks"], "day-buy")["value"]
            .as_f64()
            .unwrap();
        assert!(both > da_buy.ceil() + 1.0, "IDA1 buys: {da_buy} → {both}");

        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a test limit"
        )]
        let limit = da_buy.ceil() as u64 + 1;
        let tight = start(
            proxied(),
            flexpoold::plan::Settings {
                max_day_buy_eur: limit,
                ..Default::default()
            },
            "",
        )
        .await;
        let b = release_da_then_open(tight.addr).await;
        assert!(b["release"].is_object(), "the day-ahead alone passes");
        let day_buy = check(&b["intraday"][0]["checks"], "day-buy");
        assert_eq!(day_buy["passed"], false, "{day_buy}");
        assert_eq!(b["intraday"][0]["can_release"], false);
        let (s, text) = release_ida(tight.addr, "ida1").await;
        assert_eq!(s, 409);
        assert!(text.contains("day-buy"), "{text}");
    }

    /// 030-intraday-auction/SR-001, 045-intraday-auctions/SR-004: the intraday release needs authentication and is no MCP tool.
    #[tokio::test]
    async fn ida_sr_001_the_release_is_authenticated_and_no_tool() {
        const TOKEN: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0";
        let d = start(
            AuthConfig {
                token_hashes: parse_hashes(&hash_hex(TOKEN)).unwrap(),
                ..Default::default()
            },
            flexpoold::plan::Settings::default(),
            "",
        )
        .await;
        let (s, _) = send(
            d.addr,
            "POST",
            "/api/v1/book/intraday/release",
            Some(("application/json", r#"{"auction":"ida1"}"#)),
            &[],
        )
        .await;
        assert_eq!(s, 401);
        // The operation carries no x-mcp, so no tool is generated from it.
        let bearer = format!("Bearer {TOKEN}");
        let (s, text) = send(
            d.addr,
            "GET",
            "/api/v1/openapi.json",
            None,
            &[("Authorization", &bearer)],
        )
        .await;
        assert_eq!(s, 200);
        let doc = json_body(&text);
        let op = &doc["paths"]["/api/v1/book/intraday/release"]["post"];
        assert!(op.is_object(), "documented");
        assert!(op.get("x-mcp").is_none(), "{op}");
        let tools = flexpoold::mcp::tools(&doc);
        assert!(!tools.is_empty());
        assert!(
            tools
                .iter()
                .all(|t| t.level == "read" && !t.name.contains("release")),
            "{tools:?}"
        );
    }

    /// 030-intraday-auction/SR-003: the release is journaled with its digest; after the results
    /// the position has both auctions, the nomination a new revision with the day-ahead digest
    /// unchanged, and the replay recomputes the IDA1 change identically.
    #[tokio::test]
    async fn ida_sr_003_released_journaled_nominated_and_replayed() {
        let d = demo().await;
        let b = release_da_then_open(d.addr).await;
        let da_digest = b["release"]["digest"].clone();
        let before = nomination(d.addr).await;
        let csv = |addr| async move {
            let (s, text) = send(
                addr,
                "GET",
                "/api/v1/book/day-ahead/schedule.csv",
                None,
                &[],
            )
            .await;
            assert_eq!(s, 200, "{text}");
            text.split("\r\n\r\n").nth(1).unwrap().to_owned()
        };
        let csv_da = csv(d.addr).await;
        let (s, text) = release_ida(d.addr, "ida1").await;
        assert_eq!(s, 200, "{text}");
        let release = json_body(&text)["intraday"][0]["release"].clone();
        let digest = release["digest"].as_str().unwrap().to_owned();
        assert_eq!(digest.len(), 64, "SHA-256: {release}");
        assert_eq!(release["by"], "alice");
        let rec = journal(d.addr)
            .await
            .into_iter()
            .find(|r| r["kind"] == "released-ida1")
            .expect("journaled");
        let line = rec["text"].as_str().unwrap();
        assert!(
            line.contains("auction=ida1") && line.contains(&digest),
            "{line}"
        );
        assert_eq!(json_body(&text)["intraday"][0]["can_release"], false);
        let (s, text) = release_ida(d.addr, "ida1").await;
        assert_eq!(s, 409, "one IDA1 release per day");
        assert!(text.contains("already released"), "{text}");

        advance_to(d.addr, IDA_PUBLISHED).await;
        let b = book(d.addr).await;
        assert_eq!(b["intraday"][0]["published"], true);
        for p in b["positions"].as_array().unwrap() {
            let auctions: Vec<&str> = p["auctions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|a| a["auction"].as_str().unwrap())
                .collect();
            assert_eq!(auctions, ["da", "ida1"], "{p}");
        }
        let after = nomination(d.addr).await;
        assert_eq!(after["release"]["digest"], da_digest);
        assert_ne!(
            after["revision"], before["revision"],
            "the IDA1 fills are nominated"
        );
        assert_ne!(
            csv(d.addr).await,
            csv_da,
            "the Fahrplan follows both auctions"
        );

        let (s, rep) = send(d.addr, "GET", "/api/v1/book/day-ahead/replay", None, &[]).await;
        assert_eq!(s, 200, "{rep}");
        let rep = json_body(&rep);
        assert_eq!(rep["identical"], true, "{rep}");
        assert_eq!(rep["intraday"][0]["digest_recorded"], digest.as_str());
        assert_eq!(rep["intraday"][0]["identical"], true, "{rep}");
    }

    /// 030-intraday-auction/SR-003, 045-intraday-auctions/SR-003: a halt before the gate withdraws the intraday release and
    /// keeps the day-ahead one; the position after the results is the day-ahead one.
    #[tokio::test]
    async fn ida_sr_003_a_halt_withdraws_every_open_release() {
        let d = demo().await;
        let b = release_da_then_open(d.addr).await;
        let da_digest = b["release"]["digest"].clone();
        let (s, text) = release_ida(d.addr, "ida1").await;
        assert_eq!(s, 200, "{text}");
        let (s, _) = post(
            d.addr,
            "/api/v1/book/halt",
            r#"{"reason":"price spike"}"#,
            "bob",
        )
        .await;
        assert_eq!(s, 200);
        let b = book(d.addr).await;
        assert_eq!(
            b["intraday"][0]["release"]["withdrawn_by"], "bob",
            "{}",
            b["intraday"][0]
        );
        assert!(
            b["release"]["withdrawn_at"].is_null(),
            "the day-ahead stays"
        );
        assert_eq!(b["release"]["digest"], da_digest);
        assert!(
            journal(d.addr)
                .await
                .iter()
                .any(|r| r["kind"] == "withdrawn" && r["text"].as_str().unwrap().contains("IDA1")),
        );
        advance_to(d.addr, IDA_PUBLISHED).await;
        for p in book(d.addr).await["positions"].as_array().unwrap() {
            assert!(
                p["auctions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|a| a["auction"] == "da"),
                "{p}"
            );
        }
        // The same for a later auction: the withdrawn one is no part of the position it corrects.
        let resume = r#"{"reason":"calm again"}"#;
        let (s, _) = post(d.addr, "/api/v1/book/resume", resume, "bob").await;
        assert_eq!(s, 200);
        let kept = schedule_rows(d.addr).await;
        let (s, text) = release_ida(d.addr, "ida2").await;
        assert_eq!(s, 200, "{text}");
        let halt = r#"{"reason":"again"}"#;
        let (s, _) = post(d.addr, "/api/v1/book/halt", halt, "carol").await;
        assert_eq!(s, 200);
        advance_to(d.addr, IDA3_OPEN).await;
        let b = book(d.addr).await;
        assert_eq!(b["intraday"][1]["release"]["withdrawn_by"], "carol");
        assert_eq!(schedule_rows(d.addr).await, kept);
        let (_, rep) = send(d.addr, "GET", "/api/v1/book/day-ahead/replay", None, &[]).await;
        let rep = json_body(&rep);
        let again = rep["intraday"].as_array().unwrap();
        assert!(
            again.len() == 2 && again.iter().all(|a| a["identical"] == true),
            "withdrawn decisions are still explained: {rep}"
        );

        // An auction that already filled stays filled.
        let d = demo().await;
        release_da_then_open(d.addr).await;
        release_ida(d.addr, "ida1").await;
        advance_to(d.addr, IDA_PUBLISHED).await;
        let filled = schedule_rows(d.addr).await;
        assert_ne!(filled, kept);
        let (s, text) = release_ida(d.addr, "ida2").await;
        assert_eq!(s, 200, "{text}");
        let (s, _) = post(d.addr, "/api/v1/book/halt", halt, "carol").await;
        assert_eq!(s, 200);
        advance_to(d.addr, IDA3_OPEN).await;
        let b = book(d.addr).await;
        assert!(b["intraday"][0]["release"]["withdrawn_at"].is_null());
        assert_eq!(b["intraday"][1]["release"]["withdrawn_by"], "carol");
        assert_eq!(schedule_rows(d.addr).await, filled);
    }

    /// 030-intraday-auction/SR-003: with journal.path the IDA1 release survives a restart and the
    /// restarted daemon replays it identically.
    #[tokio::test]
    async fn ida_sr_003_the_ida1_release_survives_a_restart() {
        let toml = std::fs::read_to_string(std::path::Path::new(PORTFOLIO).join("portfolio.toml"))
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let journal_path = dir.path().join("journal.jsonl");
        let mut d = start_journaled(&toml, &journal_path).await;
        release_da_then_open(d.addr).await;
        let (s, text) = release_ida(d.addr, "ida1").await;
        assert_eq!(s, 200, "{text}");
        let digest = json_body(&text)["intraday"][0]["release"]["digest"].clone();
        d.stop.take().unwrap().send(()).unwrap();
        let _ = (&mut d.done).await;

        let d = start_journaled(&toml, &journal_path).await;
        advance_to(d.addr, IDA_PUBLISHED).await;
        let b = book(d.addr).await;
        assert_eq!(
            b["intraday"][0]["release"]["digest"], digest,
            "{}",
            b["intraday"][0]
        );
        let (_, rep) = send(d.addr, "GET", "/api/v1/book/day-ahead/replay", None, &[]).await;
        assert_eq!(json_body(&rep)["intraday"][0]["identical"], true, "{rep}");
    }

    /// 045-intraday-auctions/SR-003: a halt that withdraws the day-ahead takes the intraday releases on
    /// top of it along, for good: releasing the day-ahead again and a restart bring none back.
    #[tokio::test]
    async fn ida_sr_003_a_withdrawn_release_stays_withdrawn_after_a_restart() {
        let toml = std::fs::read_to_string(std::path::Path::new(PORTFOLIO).join("portfolio.toml"))
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let journal_path = dir.path().join("journal.jsonl");
        let mut d = start_journaled(&toml, &journal_path).await;
        let digest = release_da_then_open(d.addr).await["release"]["digest"].clone();
        let (s, text) = release_ida(d.addr, "ida1").await;
        assert_eq!(s, 200, "{text}");
        d.stop.take().unwrap().send(()).unwrap();
        let _ = (&mut d.done).await;

        // The test clock starts over: the day-ahead gate is open again.
        let mut d = start_journaled(&toml, &journal_path).await;
        for (path, body) in [
            ("/api/v1/book/halt", r#"{"reason":"stop"}"#),
            ("/api/v1/book/resume", r#"{"reason":"go"}"#),
            ("/api/v1/book/day-ahead/release", "{}"),
        ] {
            let (s, text) = post(d.addr, path, body, "bob").await;
            assert_eq!(s, 200, "{path}: {text}");
        }
        d.stop.take().unwrap().send(()).unwrap();
        let _ = (&mut d.done).await;

        let d = start_journaled(&toml, &journal_path).await;
        advance_to(d.addr, IDA_PUBLISHED).await;
        let b = book(d.addr).await;
        assert_eq!(b["release"]["digest"], digest, "the day-ahead as before");
        assert!(b["intraday"][0]["release"].is_null(), "{}", b["intraday"]);
    }

    /// Releases the day-ahead and IDA1 to IDA3, each while it is open, up to IDA3's results.
    async fn release_every_auction(addr: SocketAddr) -> serde_json::Value {
        release_da_then_open(addr).await;
        for (auction, next) in [
            ("ida1", IDA2_OPEN),
            ("ida2", IDA3_OPEN),
            ("ida3", IDA3_PUBLISHED),
        ] {
            let (s, text) = release_ida(addr, auction).await;
            assert_eq!(s, 200, "{auction}: {text}");
            advance_to(addr, next).await;
        }
        book(addr).await
    }

    /// 045 US1, 045-intraday-auctions/SR-002, 045-intraday-auctions/SR-003: the auctions follow one
    /// another: each opens with the results of the one before and corrects the position it left,
    /// the third only from noon on.
    #[tokio::test]
    async fn ida_sr_002_the_third_auction_trades_only_from_noon() {
        let d = demo().await;
        let b = release_da_then_open(d.addr).await;
        let names = |b: &serde_json::Value| -> Vec<(String, String)> {
            b["intraday"]
                .as_array()
                .unwrap()
                .iter()
                .map(|a| {
                    let text = |k: &str| a[k].as_str().unwrap().to_owned();
                    (text("auction"), text("state"))
                })
                .collect()
        };
        let are = |b: &serde_json::Value, states: [&str; 3]| {
            let want: Vec<(String, String)> = ["ida1", "ida2", "ida3"]
                .iter()
                .zip(states)
                .map(|(a, s)| ((*a).to_owned(), s.to_owned()))
                .collect();
            assert_eq!(names(b), want);
        };
        are(&b, ["open", "waiting", "waiting"]);
        let (s, text) = release_ida(d.addr, "ida2").await;
        assert_eq!(s, 409, "{text}");
        assert!(text.contains("the results of the auction before"), "{text}");
        let (s, text) = release_ida(d.addr, "ida4").await;
        assert_eq!(s, 400, "{text}");

        let (s, text) = release_ida(d.addr, "ida1").await;
        assert_eq!(s, 200, "{text}");
        advance_to(d.addr, IDA2_OPEN).await;
        let b = book(d.addr).await;
        are(&b, ["closed", "open", "waiting"]);
        // The purchases of the day add up over every release.
        let bought = b["release"]["buy_eur"].as_f64().unwrap()
            + b["intraday"][0]["release"]["buy_eur"].as_f64().unwrap();
        let day_buy = check(&b["intraday"][1]["checks"], "day-buy")["value"]
            .as_f64()
            .unwrap();
        assert!(day_buy >= bought - 0.02, "{day_buy} < {bought}");

        // Nothing released in IDA2: IDA3 corrects what IDA1 left.
        advance_to(d.addr, IDA3_OPEN).await;
        let b = book(d.addr).await;
        are(&b, ["closed", "closed", "open"]);
        assert_eq!(b["intraday"][2]["from"], "2025-10-02T10:00:00Z");
        assert_eq!(check(&b["intraday"][2]["checks"], "units")["passed"], true);
        let before = schedule_rows(d.addr).await;
        let (s, text) = release_ida(d.addr, "ida3").await;
        assert_eq!(s, 200, "{text}");
        advance_to(d.addr, IDA3_PUBLISHED).await;
        let after = schedule_rows(d.addr).await;
        let morning = |rows: &[String]| -> Vec<String> {
            let noon = "2025-10-02T10:00:00Z";
            let before = |r: &&String| r.split(',').nth(1).is_some_and(|t| t < noon);
            rows.iter().filter(before).cloned().collect()
        };
        assert_ne!(before, after, "the Fahrplan follows IDA3");
        assert_eq!(morning(&before), morning(&after), "never before noon");
    }

    /// The rows of the Fahrplan CSV.
    async fn schedule_rows(addr: SocketAddr) -> Vec<String> {
        let path = "/api/v1/book/day-ahead/schedule.csv";
        let (s, text) = send(addr, "GET", path, None, &[]).await;
        assert_eq!(s, 200, "{text}");
        let body = text.split("\r\n\r\n").nth(1).unwrap();
        body.lines().skip(1).map(str::to_owned).collect()
    }

    /// 045-intraday-auctions/SR-001: every release names the position it starts from; a restarted
    /// daemon restores all of them, with the same nomination, and *Recompute* finds each identical.
    #[tokio::test]
    async fn ida_sr_001_every_release_is_restored_and_recomputed() {
        let toml = std::fs::read_to_string(std::path::Path::new(PORTFOLIO).join("portfolio.toml"))
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let journal_path = dir.path().join("journal.jsonl");
        let mut d = start_journaled(&toml, &journal_path).await;
        let b = release_every_auction(d.addr).await;
        for p in b["positions"].as_array().unwrap() {
            let traded = p["auctions"].as_array().unwrap();
            assert_eq!(traded.len(), 4, "{p}");
            let sum: f64 = traded.iter().map(|a| a["pnl"].as_f64().unwrap()).sum();
            assert!((sum - p["pnl"].as_f64().unwrap()).abs() < 0.05, "{p}");
        }
        let nominated = nomination(d.addr).await;
        let lines: Vec<String> = journal(d.addr)
            .await
            .iter()
            .filter(|r| r["kind"].as_str().unwrap().starts_with("released-ida"))
            .map(|r| r["text"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(lines.len(), 3);
        let bases: std::collections::BTreeSet<&str> = lines
            .iter()
            .flat_map(|l| l.split(' ').find(|f| f.starts_with("base=sha256:")))
            .collect();
        assert_eq!(bases.len(), 3, "three different positions: {lines:?}");
        d.stop.take().unwrap().send(()).unwrap();
        let _ = (&mut d.done).await;

        let d = start_journaled(&toml, &journal_path).await;
        advance_to(d.addr, IDA3_PUBLISHED).await;
        assert_eq!(
            nomination(d.addr).await["revision"],
            nominated["revision"],
            "the same position after a restart"
        );
        let (_, rep) = send(d.addr, "GET", "/api/v1/book/day-ahead/replay", None, &[]).await;
        let rep = json_body(&rep);
        let again = rep["intraday"].as_array().unwrap();
        assert_eq!(again.len(), 3, "{rep}");
        assert!(again.iter().all(|a| a["identical"] == true), "{rep}");
    }

    /// `days` days of quarter-hourly prices from 2025-11-02, `shift` higher at night: an auction that
    /// pays more than the one before is worth a re-plan.
    fn night_csv(days: u32, shift: f64) -> String {
        use std::fmt::Write as _;
        let first = time::macros::datetime!(2025-11-01 23:00 UTC);
        let mut out = String::from("start_utc,price_eur_mwh\n");
        for i in 0..days * 96 {
            let at = first + time::Duration::minutes(i64::from(i) * 15);
            let hour = f64::from(i % 96) / 4.0;
            let day = f64::from((i / 96) % 7);
            let wave = 40.0 * ((hour - 7.0) / 12.0 * std::f64::consts::TAU).sin();
            let night = if hour < 4.0 || hour >= 22.0 {
                shift
            } else {
                0.0
            };
            let price = 90.0 + wave + day + night + shift / 10.0 * f64::from(i % 5);
            let at = at
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap();
            let _ = writeln!(out, "{at},{price:.2}");
        }
        out
    }

    /// 045-intraday-auctions/SR-001: a release whose recorded position is no longer the day's is not
    /// restored; the day keeps the position before it, and *Recompute* says why.
    #[tokio::test]
    async fn ida_sr_001_a_release_on_another_position_is_not_restored() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
        write("da.csv", &night_csv(31, 0.0));
        let ida1 = night_csv(31, 60.0);
        write("ida1.csv", &ida1);
        write("ida2.csv", &night_csv(31, 120.0));
        write(
            "s.toml",
            "name = \"real\"\nday = \"2025-12-02\"\n[market]\nsource = \"file\"\nfile = \"da.csv\"\nida1 = \"ida1.csv\"\nida2 = \"ida2.csv\"\n",
        );
        let scenario = dir.path().join("s.toml");
        let mut d = start_scenario(&scenario).await;
        let (s, text) = post(d.addr, "/api/v1/book/day-ahead/release", "{}", "alice").await;
        assert_eq!(s, 200, "{text}");
        for (at, auction) in [
            ("2025-12-01T13:00:00+01:00", "ida1"),
            ("2025-12-01T15:20:00+01:00", "ida2"),
        ] {
            advance_to(d.addr, at).await;
            let (s, text) = release_ida(d.addr, auction).await;
            assert_eq!(s, 200, "{text}");
        }
        d.stop.take().unwrap().send(()).unwrap();
        let _ = (&mut d.done).await;

        // Other IDA1 results: its sales no longer fill, so IDA2 started from another position.
        let other: String = ida1
            .lines()
            .map(|l| match l.split_once(',') {
                Some((t, _)) if t >= "2025-12-01T23" && t.starts_with("2025-12") => {
                    format!("{t},-400.00\n")
                }
                _ => format!("{l}\n"),
            })
            .collect();
        write("ida1.csv", &other);
        let d = start_scenario(&scenario).await;
        advance_to(d.addr, "2025-12-01T22:20:00+01:00").await;
        let b = book(d.addr).await;
        assert!(b["intraday"][0]["release"].is_object(), "IDA1 stands");
        assert!(b["intraday"][1]["release"].is_null(), "{}", b["intraday"]);
        for p in b["positions"].as_array().unwrap() {
            let auctions = p["auctions"].as_array().unwrap();
            assert!(auctions.iter().all(|a| a["auction"] != "ida2"), "{p}");
        }
        let (_, rep) = send(d.addr, "GET", "/api/v1/book/day-ahead/replay", None, &[]).await;
        let rep = json_body(&rep);
        assert_eq!(rep["intraday"][0]["identical"], true, "{rep}");
        assert_eq!(rep["intraday"][1]["identical"], false, "{rep}");
        assert!(rep["intraday"][1]["problem"].is_string(), "{rep}");
    }

    /// 045 FR-007: an auction whose results never come was cancelled: its release trades nothing,
    /// and the next auction corrects the position before it.
    #[tokio::test]
    async fn ida_a_cancelled_auction_trades_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let csv = night_csv;
        // 31 days to 2025-12-02; IDA1 has none of the last, IDA2 is not in the scenario at all.
        for (name, text) in [
            ("da.csv", csv(31, 0.0)),
            ("ida1.csv", csv(30, 60.0)),
            ("ida3.csv", csv(31, 90.0)),
        ] {
            std::fs::write(dir.path().join(name), text).unwrap();
        }
        let scenario = dir.path().join("s.toml");
        std::fs::write(
            &scenario,
            "name = \"real\"\nday = \"2025-12-02\"\n[market]\nsource = \"file\"\nfile = \"da.csv\"\nida1 = \"ida1.csv\"\nida3 = \"ida3.csv\"\n",
        )
        .unwrap();
        let d = start_scenario(&scenario).await;
        let (s, text) = post(d.addr, "/api/v1/book/day-ahead/release", "{}", "alice").await;
        assert_eq!(s, 200, "{text}");
        advance_to(d.addr, "2025-12-01T13:00:00+01:00").await;
        let b = book(d.addr).await;
        assert_eq!(
            b["intraday"][0]["state"], "open",
            "not known to be cancelled"
        );
        assert_eq!(b["intraday"][1]["state"], "unavailable");
        let (s, text) = release_ida(d.addr, "ida2").await;
        assert_eq!(s, 404, "{text}");
        let (s, text) = release_ida(d.addr, "ida1").await;
        assert_eq!(s, 200, "{text}");
        let before = schedule_rows(d.addr).await;
        advance_to(d.addr, "2025-12-01T15:20:00+01:00").await;
        let b = book(d.addr).await;
        assert_eq!(b["intraday"][0]["state"], "cancelled", "{}", b["intraday"]);
        assert!(b["intraday"][0]["release"].is_object(), "still on record");
        assert_eq!(schedule_rows(d.addr).await, before, "its orders are void");
        advance_to(d.addr, "2025-12-01T22:20:00+01:00").await;
        let b = book(d.addr).await;
        assert_eq!(b["intraday"][2]["state"], "open", "{}", b["intraday"]);
        // Its purchases no longer count against the day.
        let day_buy = check(&b["intraday"][2]["checks"], "day-buy")["value"]
            .as_f64()
            .unwrap();
        let da_buy = b["release"]["buy_eur"].as_f64().unwrap();
        let void = b["intraday"][0]["release"]["buy_eur"].as_f64().unwrap();
        assert!(void > 0.0);
        let (s, text) = release_ida(d.addr, "ida3").await;
        assert_eq!(s, 200, "{text}");
        let own = json_body(&text)["intraday"][2]["release"]["buy_eur"]
            .as_f64()
            .unwrap();
        assert!(
            (day_buy - da_buy - own).abs() < 0.05,
            "{day_buy} {da_buy} {own}"
        );
    }

    /// 045-intraday-auctions/SR-007, 045-intraday-auctions/SR-008, 045-intraday-auctions/SR-005:
    /// what the last days earned stands next to what was expected, for days whose results are all
    /// out, and is computed once.
    #[tokio::test]
    async fn ida_sr_007_the_backtest_shows_expected_and_earned() {
        let d = demo().await;
        let path = "/api/v1/plan/intraday/backtest?model=blend";
        let get = || send(d.addr, "GET", path, None, &[]);
        let days = |v: &serde_json::Value| -> Vec<String> {
            let days = v["days"].as_array().unwrap().iter();
            days.map(|d| d.as_str().unwrap().to_owned()).collect()
        };
        // Yesterday's IDA3 has no results before 10:20: that day is not counted yet.
        let (s, text) = get().await;
        assert_eq!(s, 200, "{text}");
        assert!(text.contains("x-flexpool-cache: miss"), "{text}");
        assert_eq!(days(&json_body(&text)).len(), 13);
        advance_to(d.addr, "2025-10-01T10:20:00+02:00").await;
        let (_, text) = get().await;
        assert!(text.contains("x-flexpool-cache: miss"), "{text}");
        let v = json_body(&text);
        assert_eq!(days(&v).len(), 14, "{v}");
        assert_eq!(days(&v)[13], "2025-10-01");
        let auctions = v["auctions"].as_array().unwrap();
        assert_eq!(auctions.len(), 3);
        for a in auctions {
            assert_eq!(a["held"], 14, "{a}");
            assert!(a["expected"].as_f64().unwrap() > 0.0, "{a}");
            assert!(a["earned"].is_f64(), "{a}");
            assert!(a["won"].as_u64().unwrap() + a["lost"].as_u64().unwrap() <= 14);
        }
        // Later the same day nothing it covers has changed.
        advance_to(d.addr, IDA_OPEN).await;
        let (_, text) = get().await;
        assert!(text.contains("x-flexpool-cache: hit"), "{text}");
        assert_eq!(json_body(&text), v);
    }

    const FCR_GATE: &str = "2025-10-01T08:00:00+02:00";
    const AFRR_GATE: &str = "2025-10-01T09:00:00+02:00";
    const AFRR_RESULTS: &str = "2025-10-01T09:30:00+02:00";

    async fn release_balancing(addr: SocketAddr, user: &str) -> (u16, String) {
        post(addr, "/api/v1/book/balancing/release", "{}", user).await
    }

    fn bids(pool: &serde_json::Value) -> Vec<(usize, serde_json::Value)> {
        pool["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .flat_map(|(i, b)| {
                b["bids"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(move |x| (i, x.clone()))
            })
            .collect()
    }

    /// 031-balancing-bids/SR-002, US1: before the FCR gate the reserve group's bids are there —
    /// whole MW, within N-1 per direction and the FCR share, priced at or above their cost; a pool
    /// whose group has a single battery is skipped, saying why.
    #[tokio::test]
    async fn balancing_sr_002_offered_before_the_gates_within_the_checks() {
        let d = demo().await;
        let b = &book(d.addr).await["balancing"];
        assert_eq!(
            (
                b["state"].as_str(),
                b["fcr_open"].as_bool(),
                b["afrr_open"].as_bool()
            ),
            (Some("open"), Some(true), Some(true)),
            "{b}"
        );
        assert_eq!(b["can_release"], true, "{}", b["checks"]);
        assert!(
            b["checks"]
                .as_array()
                .unwrap()
                .iter()
                .all(|c| c["passed"] == true)
        );
        assert_eq!(b["skipped"][0]["pool"], "sued");
        assert_eq!(b["skipped"][0]["reason"], "n-minus-1");
        let nord = &b["pools"][0];
        assert_eq!(nord["pool"], "nord");
        // 20 + 10 + 15 MW of batteries; without the largest, 25 MW per direction.
        assert_eq!(
            (nord["group_mw"].as_f64(), nord["direction_mw"].as_f64()),
            (Some(45.0), Some(25.0))
        );
        let all = bids(nord);
        assert!(!all.is_empty());
        let mut per_block = vec![[0.0_f64; 3]; 6];
        for (blk, bid) in &all {
            let mw = bid["mw"].as_f64().unwrap();
            assert!(mw >= 1.0 && mw.fract() == 0.0, "whole MW: {bid}");
            let price: f64 = bid["price"].as_str().unwrap().parse().unwrap();
            assert!(
                price + 0.01 >= bid["cost"].as_f64().unwrap(),
                "at or above its cost: {bid}"
            );
            let k = match bid["product"].as_str().unwrap() {
                "fcr" => 0,
                "afrr-pos" => 1,
                "afrr-neg" => 2,
                other => panic!("{other}"),
            };
            assert_eq!(bid["energy_price"].is_null(), k == 0, "{bid}");
            per_block[*blk][k] += mw;
        }
        for r in per_block {
            assert!(r[0] + r[1] <= 25.0 && r[0] + r[2] <= 25.0, "N-1: {r:?}");
            assert!(r[0] <= 0.8 * 45.0, "FCR share: {r:?}");
        }
        assert!(b["expected_eur"].as_f64().unwrap() > 0.0);
    }

    /// 031-balancing-bids/SR-002: a halt and a passed gate refuse, naming why; between the gates only
    /// aFRR is released; a second release is refused.
    #[tokio::test]
    async fn balancing_sr_002_the_halt_and_the_gates_refuse() {
        let d = demo().await;
        let (s, _) = post(
            d.addr,
            "/api/v1/book/halt",
            r#"{"reason":"desk check"}"#,
            "bob",
        )
        .await;
        assert_eq!(s, 200);
        let (s, text) = release_balancing(d.addr, "alice").await;
        assert_eq!(s, 409, "{text}");
        assert!(text.contains("halt"), "{text}");
        assert_eq!(
            post(
                d.addr,
                "/api/v1/book/resume",
                r#"{"reason":"checked"}"#,
                "carol"
            )
            .await
            .0,
            200
        );

        advance_to(d.addr, FCR_GATE).await;
        let b = &book(d.addr).await["balancing"];
        assert_eq!(
            (b["fcr_open"].as_bool(), b["afrr_open"].as_bool()),
            (Some(false), Some(true))
        );
        let (s, text) = release_balancing(d.addr, "alice").await;
        assert_eq!(s, 200, "{text}");
        let r = &json_body(&text)["balancing"]["release"];
        assert_eq!(r["families"], serde_json::json!(["afrr"]), "{r}");
        let (s, text) = release_balancing(d.addr, "alice").await;
        assert_eq!(s, 409);
        assert!(text.contains("already released"), "{text}");

        let d = demo().await;
        advance_to(d.addr, AFRR_GATE).await;
        let b = &book(d.addr).await["balancing"];
        assert_eq!(b["state"], "closed");
        assert_eq!(b["can_release"], false);
        let (s, text) = release_balancing(d.addr, "alice").await;
        assert_eq!(s, 409);
        assert!(text.contains("gate"), "{text}");
        let kinds: Vec<String> = journal(d.addr)
            .await
            .iter()
            .map(|r| r["kind"].as_str().unwrap_or("").to_owned())
            .collect();
        assert!(
            !kinds.iter().any(|k| k == "released-balancing"),
            "nothing recorded: {kinds:?}"
        );
    }

    /// 031-balancing-bids/SR-001: the release needs an identity and is no MCP tool.
    #[tokio::test]
    async fn balancing_sr_001_the_release_is_authenticated_and_no_tool() {
        const TOKEN: &str = "1f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0";
        let d = start(
            AuthConfig {
                token_hashes: parse_hashes(&hash_hex(TOKEN)).unwrap(),
                ..Default::default()
            },
            flexpoold::plan::Settings::default(),
            "",
        )
        .await;
        let (s, _) = send(
            d.addr,
            "POST",
            "/api/v1/book/balancing/release",
            Some(("application/json", "{}")),
            &[],
        )
        .await;
        assert_eq!(s, 401);
        let bearer = format!("Bearer {TOKEN}");
        let (s, text) = send(
            d.addr,
            "GET",
            "/api/v1/openapi.json",
            None,
            &[("Authorization", &bearer)],
        )
        .await;
        assert_eq!(s, 200);
        let doc = json_body(&text);
        let op = &doc["paths"]["/api/v1/book/balancing/release"]["post"];
        assert!(op.is_object(), "documented");
        assert!(op.get("x-mcp").is_none(), "{op}");
        assert!(
            flexpoold::mcp::tools(&doc)
                .iter()
                .all(|t| t.level == "read" && !t.path.contains("balancing/release")),
        );
    }

    /// 031-balancing-bids/SR-003, US2: the release is journaled; the day-ahead plan keeps the
    /// released reserve — before the results all of it, after them only the awarded MW — and the
    /// day-ahead release records it.
    #[tokio::test]
    async fn balancing_sr_003_released_journaled_and_held_in_the_day_ahead_plan() {
        let d = demo().await;
        let (s, text) = release_balancing(d.addr, "alice").await;
        assert_eq!(s, 200, "{text}");
        let released = json_body(&text)["balancing"].clone();
        let digest = released["release"]["digest"].as_str().unwrap().to_owned();
        assert_eq!(
            released["release"]["families"],
            serde_json::json!(["fcr", "afrr"])
        );
        assert_eq!(released["release"]["by"], "alice");
        let rec = journal(d.addr)
            .await
            .into_iter()
            .find(|r| r["kind"] == "released-balancing")
            .expect("journaled");
        let text = rec["text"].as_str().unwrap();
        assert!(text.contains(&format!("digest=sha256:{digest}")), "{text}");
        assert!(text.contains(" n1=true rules=sha256:"), "{text}");

        // The plan keeps every released MW of power free in its direction.
        let held = |plan: &serde_json::Value| -> Vec<(String, String, f64, f64, f64)> {
            plan["pools"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|p| p["reserve"].as_array().unwrap().clone())
                .map(|r| {
                    (
                        r["start"].as_str().unwrap().to_owned(),
                        r["end"].as_str().unwrap().to_owned(),
                        r["fcr_mw"].as_f64().unwrap(),
                        r["afrr_pos_mw"].as_f64().unwrap(),
                        r["afrr_neg_mw"].as_f64().unwrap(),
                    )
                })
                .collect()
        };
        let (s, text) = send(d.addr, "GET", "/api/v1/plan/day-ahead", None, &[]).await;
        assert_eq!(s, 200, "{text}");
        let plan = json_body(&text);
        let nord = plan["pools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["pool"] == "nord")
            .unwrap();
        let power = nord["power_mw"].as_f64().unwrap();
        let reserve = held(&plan);
        let bid_blocks = released["pools"][0]["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|b| !b["bids"].as_array().unwrap().is_empty())
            .count();
        assert_eq!(
            reserve.len(),
            bid_blocks,
            "every block with a bid is held: {reserve:?}"
        );
        for step in nord["steps"].as_array().unwrap() {
            let t = step["start"].as_str().unwrap();
            let Some((_, _, f, p, n)) = reserve
                .iter()
                .find(|r| r.0.as_str() <= t && t < r.1.as_str())
            else {
                continue;
            };
            let net = step["discharge_mw"].as_f64().unwrap() - step["charge_mw"].as_f64().unwrap();
            assert!(
                net + f + p <= power + 1e-6,
                "up at {t}: {net} + {f} + {p} > {power}"
            );
            assert!(-net + f + n <= power + 1e-6, "down at {t}: {net} {f} {n}");
        }

        // After both results only the awarded bids are held.
        advance_to(d.addr, AFRR_RESULTS).await;
        let b = &book(d.addr).await["balancing"];
        let mut awarded = 0;
        let mut lost = 0;
        for (_, bid) in bids(&b["pools"][0]) {
            let a = &bid["award"];
            assert!(a.is_object(), "{bid}");
            if a["awarded"] == true {
                awarded += 1
            } else {
                lost += 1
            }
        }
        assert!(awarded > 0, "{b}");
        let (_, text) = send(d.addr, "GET", "/api/v1/plan/day-ahead", None, &[]).await;
        let after = held(&json_body(&text));
        let mw_after: f64 = after.iter().map(|r| r.2 + r.3 + r.4).sum();
        let mw_before: f64 = reserve.iter().map(|r| r.2 + r.3 + r.4).sum();
        assert!(
            if lost > 0 {
                mw_after < mw_before
            } else {
                mw_after == mw_before
            },
            "{lost} lost: {mw_before} → {mw_after}"
        );
        assert!(b["awarded_eur"].as_f64().unwrap() > 0.0);

        let (s, text) = post(d.addr, "/api/v1/book/day-ahead/release", "{}", "alice").await;
        assert_eq!(s, 200, "{text}");
        let rec = journal(d.addr)
            .await
            .into_iter()
            .find(|r| r["kind"] == "released")
            .expect("journaled");
        assert!(
            rec["text"].as_str().unwrap().contains(" reserve.nord="),
            "{rec}"
        );
        // The replay plans again with the recorded reserve and finds the same orders.
        let (s, rep) = send(d.addr, "GET", "/api/v1/book/day-ahead/replay", None, &[]).await;
        assert_eq!(s, 200, "{rep}");
        assert_eq!(json_body(&rep)["identical"], true, "{rep}");
    }

    /// 031-balancing-bids/SR-004, US3: the release replays identically, a halt withdraws what is
    /// still before its gate, and a restart restores the release from the journal.
    #[tokio::test]
    async fn balancing_sr_004_replayed_withdrawn_and_restored() {
        let toml = std::fs::read_to_string(std::path::Path::new(PORTFOLIO).join("portfolio.toml"))
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let journal_path = dir.path().join("journal.jsonl");
        let mut d = start_journaled(&toml, &journal_path).await;
        let (s, text) = release_balancing(d.addr, "alice").await;
        assert_eq!(s, 200, "{text}");
        let digest = json_body(&text)["balancing"]["release"]["digest"].clone();
        let (s, rep) = send(d.addr, "GET", "/api/v1/book/balancing/replay", None, &[]).await;
        assert_eq!(s, 200, "{rep}");
        let rep = json_body(&rep);
        assert_eq!(rep["identical"], true, "{rep}");
        assert_eq!(rep["digest_recorded"], rep["digest_recomputed"]);

        advance_to(d.addr, FCR_GATE).await;
        let (s, _) = post(
            d.addr,
            "/api/v1/book/halt",
            r#"{"reason":"venue outage"}"#,
            "bob",
        )
        .await;
        assert_eq!(s, 200);
        let b = &book(d.addr).await["balancing"];
        let w = &b["release"]["withdrawn"];
        assert_eq!(
            w.as_array().unwrap().len(),
            1,
            "only aFRR is before its gate: {w}"
        );
        assert_eq!(
            (w[0]["family"].as_str(), w[0]["by"].as_str()),
            (Some("afrr"), Some("bob"))
        );
        let texts: Vec<String> = journal(d.addr)
            .await
            .iter()
            .filter(|r| r["kind"] == "withdrawn")
            .map(|r| r["text"].as_str().unwrap().to_owned())
            .collect();
        assert!(
            texts
                .iter()
                .any(|t| t.starts_with("2025-10-02 balancing afrr:")),
            "{texts:?}"
        );
        // No plan keeps the withdrawn aFRR free any more.
        let (_, text) = send(d.addr, "GET", "/api/v1/plan/day-ahead", None, &[]).await;
        let plan = json_body(&text);
        for r in plan["pools"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|p| p["reserve"].as_array().unwrap())
        {
            assert_eq!(
                (r["afrr_pos_mw"].as_f64(), r["afrr_neg_mw"].as_f64()),
                (Some(0.0), Some(0.0)),
                "{r}"
            );
        }
        d.stop.take().unwrap().send(()).unwrap();
        let _ = (&mut d.done).await;

        let d = start_journaled(&toml, &journal_path).await;
        let b = &book(d.addr).await["balancing"];
        assert_eq!(b["release"]["digest"], digest, "{b}");
        assert_eq!(b["release"]["withdrawn"][0]["family"], "afrr");
        let (_, rep) = send(d.addr, "GET", "/api/v1/book/balancing/replay", None, &[]).await;
        assert_eq!(json_body(&rep)["identical"], true, "{rep}");
    }

    /// book/SR-002: a failing limit and a passed gate refuse the release, naming why; nothing recorded.
    #[tokio::test]
    async fn sr_002_limits_and_the_gate_refuse() {
        let d = start(
            proxied(),
            flexpoold::plan::Settings {
                max_day_buy_eur: 1,
                ..Default::default()
            },
            "",
        )
        .await;
        let b = book(d.addr).await;
        assert_eq!(b["can_release"], false);
        assert!(
            b["checks"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["id"] == "day-buy" && c["passed"] == false)
        );
        let (s, text) = post(d.addr, "/api/v1/book/day-ahead/release", "{}", "alice").await;
        assert_eq!(s, 409);
        assert!(
            text.contains("day-buy") && text.contains("conflict"),
            "{text}"
        );
        assert!(book(d.addr).await["release"].is_null());
        assert!(
            journal(d.addr)
                .await
                .iter()
                .all(|r| r["kind"] != "released")
        );
        let d = demo().await;
        advance(d.addr).await; // 12:00 gate
        let (s, text) = post(d.addr, "/api/v1/book/day-ahead/release", "{}", "alice").await;
        assert_eq!(s, 409);
        assert!(text.contains("gate"), "{text}");
    }

    /// 048-pool-envelope/SR-001, SR-002: the plan never promises more than the pool's batteries can
    /// deliver, and the book's check proves it.
    /// A 50 MW / 1 MWh battery and a 0.1 MW / 100 MWh one would plan as one 50.1 MW / 101 MWh
    /// battery, which discharges at full power for well over an hour; together they manage
    /// minutes. The plan plans on the battery both can carry their share of, and the check
    /// proves the split.
    #[tokio::test]
    async fn members_sr_001_the_plan_never_promises_more_than_the_batteries() {
        let mut config =
            ServiceConfig::from_resolved(&resolve(SERVICE_SCHEMA, None, Vec::new()).unwrap());
        config.auth = std::sync::Arc::new(proxied());
        let sandbox = flexpoold::sandbox::Sandbox::new(
            flexpoold::sandbox::load(std::path::Path::new(SCENARIO)).unwrap(),
        );
        let portfolio = flexpool_portfolio::parse(
            "[[owner]]\nid = \"o\"\nname = \"O\"\n\n[[pool]]\nid = \"mix\"\nname = \"Pool Mix\"\n\n\
             [[technical_unit]]\nid = \"tu\"\npool = \"mix\"\nname = \"TU\"\n",
            "id,kind,technical_unit,owner,rated_kw,energy_kwh,malo,sr_id,tr_id\n\
             fast,battery,tu,o,50000,1000,50000000013,C0000000011,\n\
             slow,battery,tu,o,100,100000,50000000021,C0000000029,\n",
        )
        .unwrap();
        let d = start_portfolio(
            config,
            flexpoold::plan::Settings::default(),
            sandbox,
            portfolio,
        )
        .await;
        let plan = day_plan(d.addr).await;
        let pool = &plan["pools"][0];
        let members = &pool["members"];
        assert_eq!(
            (members["batteries"].as_u64(), members["kinds"].as_u64()),
            (Some(2), Some(2))
        );
        assert_eq!(members["follows"], true, "{members}");
        assert!(members["short_mw"].as_f64().unwrap() < 0.1, "{members}");
        // Hours r = 101 / 50.1: 1 / r of the fast one, all 0.1 MW of the slow one.
        let shared = 1.0 / (101.0 / 50.1) + 0.1;
        assert!(
            (pool["power_mw"].as_f64().unwrap() - shared).abs() < 0.01,
            "{}",
            pool["power_mw"]
        );
        assert!(
            (members["held_back_mw"].as_f64().unwrap() - (50.1 - shared)).abs() < 0.01,
            "{members}"
        );
        let sold = pool["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["discharge_mw"].as_f64().unwrap())
            .fold(0.0, f64::max);
        assert!(sold <= shared + 0.01, "{sold}");
        let b = book(d.addr).await;
        let check = b["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "members")
            .unwrap();
        assert_eq!(check["passed"], true, "{check}");
        // The demo pools give up little.
        let d = demo().await;
        let plan = day_plan(d.addr).await;
        for p in plan["pools"].as_array().unwrap() {
            let m = &p["members"];
            assert_eq!(m["follows"], true, "{m}");
            assert!(m["first_short"].is_null(), "{m}");
            let rated = p["power_mw"].as_f64().unwrap() + m["held_back_mw"].as_f64().unwrap();
            assert!(
                m["held_back_mw"].as_f64().unwrap() < 0.03 * rated,
                "{m} of {rated}"
            );
        }
    }

    /// book/SR-004: the order-size limit is a hard limit of the plan; bad limits stop the start.
    #[tokio::test]
    async fn sr_004_order_size_is_a_hard_limit() {
        let d = start(
            proxied(),
            flexpoold::plan::Settings {
                max_order_mw: 5,
                ..Default::default()
            },
            "",
        )
        .await;
        let (s, text) = send(d.addr, "GET", "/api/v1/plan/day-ahead", None, &[]).await;
        assert_eq!(s, 200);
        let p = json_body(&text);
        for pool in p["pools"].as_array().unwrap() {
            for o in pool["orders"].as_array().unwrap() {
                assert!(
                    o["mw"].as_str().unwrap().parse::<f64>().unwrap() <= 5.0,
                    "{o}"
                );
            }
        }
        let b = book(d.addr).await;
        assert!(b["checks"][0]["passed"].as_bool().unwrap());
        for (k, v) in [
            ("FLEXPOOL_BOOK_MAX_ORDER_MW", "-1"),
            ("FLEXPOOL_BOOK_MAX_ORDER_MW", "20000"),
            ("FLEXPOOL_BOOK_MAX_DAY_BUY_EUR", "x"),
        ] {
            let problems = resolve(
                &flexpoold::schema(),
                None,
                vec![(k.to_owned(), v.to_owned())],
            )
            .unwrap_err();
            let text = problems
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ");
            assert!(text.contains("book.max_"), "{k}={v}: {text}");
        }
    }

    /// book/SR-005: text cells are quoted and a leading formula character neutralised — pool ids
    /// like `-west` pass the portfolio check, so the guard is needed, not just defence in depth.
    #[tokio::test]
    async fn sr_005_the_fahrplan_is_formula_neutral() {
        use flexpoold::book::cell;
        assert_eq!(cell("nord"), "\"nord\"");
        for evil in ["-west", "=HYPERLINK(\"x\")", "+1", "@SUM(A1)", "\tx", "\rx"] {
            let c = cell(evil);
            assert!(c.starts_with("\"'"), "{evil:?} → {c}");
        }
        assert_eq!(cell("a\"b"), "\"a\"\"b\"", "quotes are doubled");
        let d = demo().await;
        assert_eq!(
            post(d.addr, "/api/v1/book/day-ahead/release", "{}", "alice")
                .await
                .0,
            200
        );
        advance(d.addr).await;
        advance(d.addr).await;
        let (_, csv) = send(
            d.addr,
            "GET",
            "/api/v1/book/day-ahead/schedule.csv",
            None,
            &[],
        )
        .await;
        let body = csv.split("\r\n\r\n").nth(1).unwrap();
        assert!(
            body.lines().skip(1).all(|l| l.starts_with('"')),
            "pool cells are quoted"
        );
    }

    /// book/SR-001: without a token nothing is shown or released; text/plain is refused.
    #[tokio::test]
    async fn sr_001_the_book_needs_authentication_and_json() {
        const TOKEN: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0";
        let d = start(
            AuthConfig {
                token_hashes: parse_hashes(&hash_hex(TOKEN)).unwrap(),
                ..Default::default()
            },
            flexpoold::plan::Settings::default(),
            "",
        )
        .await;
        for (m, p) in [
            ("GET", "/api/v1/book/day-ahead"),
            ("GET", "/api/v1/book/halt"),
            ("GET", "/api/v1/book/day-ahead/schedule.csv"),
            ("GET", "/api/v1/book/day-ahead/nomination"),
        ] {
            let (s, text) = send(d.addr, m, p, None, &[]).await;
            assert_eq!(s, 401, "{p}");
            assert!(!text.contains("checks") && !text.contains("halted"));
        }
        let (s, _) = send(
            d.addr,
            "POST",
            "/api/v1/book/day-ahead/release",
            Some(("application/json", "{}")),
            &[],
        )
        .await;
        assert_eq!(s, 401);
        let bearer = format!("Bearer {TOKEN}");
        let (s, _) = send(
            d.addr,
            "POST",
            "/api/v1/book/halt",
            Some(("text/plain", r#"{"reason":"x"}"#)),
            &[("Authorization", &bearer)],
        )
        .await;
        assert_eq!(s, 415);
        let (s, text) = send(
            d.addr,
            "GET",
            "/api/v1/book/halt",
            None,
            &[("Authorization", &bearer)],
        )
        .await;
        assert_eq!(s, 200);
        assert_eq!(
            json_body(&text)["halted"],
            false,
            "nothing was halted by the refused request"
        );
        // A page on another origin cannot release in a trusted trader's name (004 origin check).
        let d = demo().await;
        let (s, text) = send(
            d.addr,
            "POST",
            "/api/v1/book/day-ahead/release",
            Some(("application/json", "{}")),
            &[
                ("Origin", "https://evil.example"),
                ("Sec-Fetch-Site", "cross-site"),
            ],
        )
        .await;
        assert!(s == 400 || s == 403, "{text}");
        assert!(book(d.addr).await["release"].is_null(), "nothing released");
    }

    async fn advance_to(addr: SocketAddr, to: &str) {
        let body = format!("{{\"to\":\"{to}\"}}");
        let (s, text) = send(
            addr,
            "POST",
            "/api/v1/sandbox/clock/advance",
            Some(("application/json", &body)),
            &[],
        )
        .await;
        assert_eq!(s, 200, "{text}");
    }

    async fn delivery(addr: SocketAddr) -> serde_json::Value {
        let (s, text) = send(addr, "GET", "/api/v1/book/day-ahead/delivery", None, &[]).await;
        assert_eq!(s, 200, "{text}");
        json_body(&text)
    }

    async fn deviation_alarms(addr: SocketAddr) -> Vec<String> {
        let (_, text) = send(addr, "GET", "/api/v1/alarms", None, &[]).await;
        json_body(&text)["alarms"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|a| a["id"].as_str().map(str::to_owned))
            .filter(|id| id.starts_with("alarm.delivery-deviation/"))
            .collect()
    }

    /// delivery US1, SC-001: released and filled, the sandbox batteries follow the Fahrplan — every
    /// pool within 5 % of its scheduled energy, fully measured, no deviation alarm.
    #[tokio::test]
    async fn delivery_sc_001_the_batteries_follow_the_schedule() {
        let d = demo().await;
        assert_eq!(
            send(d.addr, "GET", "/api/v1/book/day-ahead/delivery", None, &[])
                .await
                .0,
            404,
            "nothing traded yet"
        );
        assert_eq!(
            post(d.addr, "/api/v1/book/day-ahead/release", "{}", "alice")
                .await
                .0,
            200
        );
        assert_eq!(
            send(d.addr, "GET", "/api/v1/book/day-ahead/delivery", None, &[])
                .await
                .0,
            425,
            "not published yet"
        );
        advance(d.addr).await;
        advance(d.addr).await;
        let v = delivery(d.addr).await;
        assert!(
            v["pools"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p["completed"] == 0),
            "delivery has not begun"
        );
        advance_to(d.addr, "2025-10-02T18:30:00+02:00").await; // before the evening fault
        let started = std::time::Instant::now();
        let v = delivery(d.addr).await;
        assert!(started.elapsed().as_secs_f64() < 1.0, "SC-003");
        for p in v["pools"].as_array().unwrap() {
            assert_eq!(p["completed"], 74, "{}", p["name"]);
            let scheduled = p["scheduled_mwh"].as_f64().unwrap();
            let off = p["short_mwh"].as_f64().unwrap() + p["long_mwh"].as_f64().unwrap();
            assert!(
                scheduled > 10.0 && off <= 0.05 * scheduled,
                "{}: {off} of {scheduled}",
                p["name"]
            );
            assert_eq!(p["lowest_share"], 1.0);
        }
        assert!(deviation_alarms(d.addr).await.is_empty());
    }

    /// delivery US2, SC-002, delivery/SR-003: the demo's tripped battery is a measured shortfall in
    /// the quarter it happens, raises the deviation alarm, and the alarm clears when it is back.
    #[tokio::test]
    async fn delivery_sr_003_a_tripped_battery_raises_the_deviation_alarm() {
        let d = demo().await;
        assert_eq!(
            post(d.addr, "/api/v1/book/day-ahead/release", "{}", "alice")
                .await
                .0,
            200
        );
        advance(d.addr).await;
        advance(d.addr).await;
        advance_to(d.addr, "2025-10-02T19:00:00+02:00").await; // the 18:45 quarter completed
        let v = delivery(d.addr).await;
        let nord = v["pools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["pool"] == "nord")
            .unwrap()
            .clone();
        let unit = nord["units"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(unit["start"], "2025-10-02T16:45:00Z");
        assert_eq!(unit["share"], 1.0, "a tripped battery still reports");
        assert!(unit["deviation_mwh"].as_f64().unwrap() < -1.0, "{unit}");
        assert!(nord["short_mwh"].as_f64().unwrap() > 1.0);
        assert!(
            nord["value_eur"].as_f64().unwrap() < 0.0,
            "a shortfall costs"
        );
        assert_eq!(
            deviation_alarms(d.addr).await,
            ["alarm.delivery-deviation/nord"]
        );
        // Back at 19:30: the next completed quarter is within tolerance and the alarm clears.
        advance_to(d.addr, "2025-10-02T19:45:00+02:00").await;
        let (_, text) = send(d.addr, "GET", "/api/v1/alarms", None, &[]).await;
        let alarms = json_body(&text)["alarms"].clone();
        let a = alarms
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == "alarm.delivery-deviation/nord")
            .unwrap()
            .clone();
        // ISA-18.2: cleared, it waits as returned-unacknowledged until someone has seen it.
        assert_eq!(
            a["state"], "returned-unacknowledged",
            "cleared after the trip: {a}"
        );
        let (_, text) = send(d.addr, "GET", "/api/v1/alarms", None, &[]).await;
        let recent = json_body(&text)["recent"].clone();
        assert!(
            recent
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["alarm"] == "alarm.delivery-deviation/nord" && r["kind"] == "raised"),
            "journaled"
        );
    }

    /// delivery/SR-001 and delivery/SR-002: the delivery needs authentication; live telemetry refuses
    /// dispatch.
    #[tokio::test]
    async fn delivery_sr_001_sr_002_authenticated_and_never_dispatched_live() {
        const TOKEN: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0";
        let d = start(
            AuthConfig {
                token_hashes: parse_hashes(&hash_hex(TOKEN)).unwrap(),
                ..Default::default()
            },
            flexpoold::plan::Settings::default(),
            "",
        )
        .await;
        let (s, text) = send(d.addr, "GET", "/api/v1/book/day-ahead/delivery", None, &[]).await;
        assert_eq!(s, 401);
        assert!(!text.contains("pools"));
        let dir = std::path::Path::new(PORTFOLIO);
        let portfolio = std::sync::Arc::new(
            flexpool_portfolio::parse(
                &std::fs::read_to_string(dir.join("portfolio.toml")).unwrap(),
                &std::fs::read_to_string(dir.join("assets.csv")).unwrap(),
            )
            .unwrap(),
        );
        let live = flexpoold::telemetry::Telemetry::for_parts(portfolio, None);
        let asset = flexpool_core::AssetId::parse("bess-kiel-1".to_owned()).unwrap();
        let schedule =
            flexpool_telemetry::sim::Dispatch::new(vec![(0, 1000.0)], 900, 50.0, 30_000.0, 0.88);
        assert!(
            !live.dispatch(vec![(asset, schedule)]),
            "real devices are never dispatched"
        );
    }

    /// begruendung SC-001, begruendung/SR-003: a release replays identical from its record alone —
    /// before and after the gate; a record naming other settings or another rule pack is not
    /// reported identical but names the difference (the replay never uses today's inputs).
    #[tokio::test]
    async fn explanation_sr_003_releases_replay_from_the_record_alone() {
        use flexpool_alarms::{Action, Kind};
        let mut config =
            ServiceConfig::from_resolved(&resolve(SERVICE_SCHEMA, None, Vec::new()).unwrap());
        config.auth = std::sync::Arc::new(proxied());
        let sandbox = flexpoold::sandbox::Sandbox::new(
            flexpoold::sandbox::load(std::path::Path::new(SCENARIO)).unwrap(),
        );
        let dir = std::path::Path::new(PORTFOLIO);
        let portfolio = std::sync::Arc::new(
            flexpool_portfolio::parse(
                &std::fs::read_to_string(dir.join("portfolio.toml")).unwrap(),
                &std::fs::read_to_string(dir.join("assets.csv")).unwrap(),
            )
            .unwrap(),
        );
        // Live telemetry, so the journal is the file (the sandbox keeps its journal in memory);
        // forecasts and prices still come from the scenario.
        let telemetry =
            flexpoold::telemetry::Telemetry::for_parts(std::sync::Arc::clone(&portfolio), None);
        let alarms =
            flexpoold::alarms::Alarms::open(std::sync::Arc::clone(&telemetry), None, None).unwrap();
        let app = flexpoold::router(
            &config,
            flexpoold::Parts {
                sandbox: Some(sandbox),
                portfolio: Some(portfolio),
                telemetry: Some(telemetry),
                alarms: Some(std::sync::Arc::clone(&alarms)),
                ..Default::default()
            },
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = oneshot::channel();
        let done = tokio::spawn(serve(listener, app, Limits::default(), async {
            let _ = rx.await;
        }));
        let d = Daemon {
            addr,
            stop: Some(tx),
            done,
        };
        assert_eq!(
            send(d.addr, "GET", "/api/v1/book/day-ahead/replay", None, &[])
                .await
                .0,
            404
        );
        assert_eq!(
            post(d.addr, "/api/v1/book/day-ahead/release", "{}", "alice")
                .await
                .0,
            200
        );
        let replay = |q: String| async move {
            let (s, text) = send(
                addr,
                "GET",
                &format!("/api/v1/book/day-ahead/replay{q}"),
                None,
                &[],
            )
            .await;
            assert_eq!(s, 200, "{text}");
            json_body(&text)
        };
        let r = replay(String::new()).await;
        assert_eq!(
            (r["identical"].as_bool(), r["by"].as_str()),
            (Some(true), Some("alice")),
            "{r}"
        );
        assert_eq!(r["digest_recorded"], r["digest_recomputed"]);
        assert_eq!(r["rules_recorded"], r["rules_now"]);
        advance(d.addr).await;
        advance(d.addr).await;
        assert_eq!(
            replay(String::new()).await["identical"],
            true,
            "after the gate and publication: the forecast as of the record"
        );
        // Forged records (in-process): the real digest with other settings, and another rule pack.
        let text = alarms.records_of(Kind::Released)[0]
            .body
            .text
            .clone()
            .unwrap();
        let other_settings = text.replace("round_trip=88", "round_trip=80");
        let zeros = "0".repeat(64);
        let rules_at = text.find("rules=sha256:").unwrap() + "rules=sha256:".len();
        let other_rules = format!("{}{zeros}{}", &text[..rules_at], &text[rules_at + 64..]);
        let forged = alarms
            .act(
                "mallory",
                Action::Trading {
                    kind: Kind::Released,
                    text: other_settings,
                },
            )
            .unwrap()
            .unwrap();
        let r = replay(format!("?seq={}", forged.seq)).await;
        assert_eq!(
            r["identical"], false,
            "the record's 80 % is used, not today's 88 %: {r}"
        );
        assert_eq!(r["settings"]["round_trip_percent"], 80);
        assert!(
            r["differences"]
                .as_array()
                .unwrap()
                .iter()
                .any(|x| x.as_str().unwrap().starts_with("orders")),
            "{r}"
        );
        let latest = alarms
            .act(
                "mallory",
                Action::Trading {
                    kind: Kind::Released,
                    text: other_rules,
                },
            )
            .unwrap()
            .unwrap();
        let r = replay(String::new()).await;
        assert_eq!(r["seq"], latest.seq, "the latest release of the day");
        assert_eq!(r["identical"], false);
        assert!(
            r["differences"]
                .as_array()
                .unwrap()
                .iter()
                .any(|x| x.as_str().unwrap().starts_with("rules")),
            "{r}"
        );
        assert_eq!(
            r["digest_recorded"], r["digest_recomputed"],
            "the orders themselves still match"
        );
    }

    /// begruendung US1, SC-003: why a sell, a buy and an idle quarter — facts, binding limits, rules
    /// with sources; an unknown unit or pool is refused.
    #[tokio::test]
    async fn explanation_why_gives_the_facts_of_a_unit() {
        let d = demo().await;
        let (_, text) = send(d.addr, "GET", "/api/v1/plan/day-ahead", None, &[]).await;
        let plan = json_body(&text);
        let nord = plan["pools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["pool"] == "nord")
            .unwrap()
            .clone();
        let orders = nord["orders"].as_array().unwrap();
        let sell = orders.iter().find(|o| o["side"] == "sell").unwrap()["start"]
            .as_str()
            .unwrap()
            .to_owned();
        let buy = orders.iter().find(|o| o["side"] == "buy").unwrap()["start"]
            .as_str()
            .unwrap()
            .to_owned();
        let idle = nord["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["start"].as_str().unwrap().to_owned())
            .find(|s| !orders.iter().any(|o| o["start"] == s.as_str()))
            .unwrap();
        let why = |start: String| async move {
            let started = std::time::Instant::now();
            let (s, text) = send(
                d.addr,
                "GET",
                &format!("/api/v1/plan/day-ahead/why?pool=nord&start={start}"),
                None,
                &[],
            )
            .await;
            assert_eq!(s, 200, "{text}");
            // SC-003 is 1 s; the parallel test run shares the CPU, so the fastest of three counts.
            let mut fastest = started.elapsed().as_secs_f64();
            for _ in 0..2 {
                if fastest < 1.0 {
                    break;
                }
                let again = std::time::Instant::now();
                let _ = send(
                    d.addr,
                    "GET",
                    &format!("/api/v1/plan/day-ahead/why?pool=nord&start={start}"),
                    None,
                    &[],
                )
                .await;
                fastest = fastest.min(again.elapsed().as_secs_f64());
            }
            assert!(fastest < 1.0, "SC-003: {fastest} s");
            json_body(&text)
        };
        let w = why(sell).await;
        assert_eq!(w["order"]["side"], "sell");
        assert_eq!(
            w["order"]["limit"]
                .as_str()
                .unwrap()
                .parse::<f64>()
                .unwrap(),
            w["low"].as_f64().unwrap(),
            "a sell's limit is the lowest scenario price"
        );
        assert!(w["soc_after_pct"].as_f64().unwrap() < w["soc_before_pct"].as_f64().unwrap());
        let q = w["quantiles"].as_array().unwrap();
        assert!(q.windows(2).all(|p| p[0].as_f64() <= p[1].as_f64()));
        let rules = w["rules"].as_array().unwrap();
        assert!(
            rules.iter().any(|r| r["id"] == "da.price-limits"
                && r["url"].as_str().unwrap().starts_with("https://"))
        );
        let w = why(buy).await;
        assert_eq!(w["order"]["side"], "buy");
        assert_eq!(
            w["order"]["limit"]
                .as_str()
                .unwrap()
                .parse::<f64>()
                .unwrap(),
            w["high"].as_f64().unwrap()
        );
        assert!(w["soc_after_pct"].as_f64().unwrap() > w["soc_before_pct"].as_f64().unwrap());
        let w = why(idle).await;
        assert!(w["order"].is_null());
        let (s, _) = send(
            d.addr,
            "GET",
            "/api/v1/plan/day-ahead/why?pool=nord&start=2025-10-02T16:31:00Z",
            None,
            &[],
        )
        .await;
        assert_eq!(s, 400);
        let (s, _) = send(
            d.addr,
            "GET",
            "/api/v1/plan/day-ahead/why?pool=nope&start=2025-10-02T16:30:00Z",
            None,
            &[],
        )
        .await;
        assert_eq!(s, 404);
    }

    /// begruendung/SR-001: why and replay need authentication.
    #[tokio::test]
    async fn explanation_sr_001_why_and_replay_need_authentication() {
        const TOKEN: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0";
        let d = start(
            AuthConfig {
                token_hashes: parse_hashes(&hash_hex(TOKEN)).unwrap(),
                ..Default::default()
            },
            flexpoold::plan::Settings::default(),
            "",
        )
        .await;
        for path in [
            "/api/v1/plan/day-ahead/why?pool=nord&start=2025-10-02T16:30:00Z",
            "/api/v1/book/day-ahead/replay",
        ] {
            let (s, text) = send(d.addr, "GET", path, None, &[]).await;
            assert_eq!(s, 401, "{path}");
            assert!(!text.contains("water_value") && !text.contains("digest"));
        }
    }

    async fn plan_of(addr: SocketAddr, risk: &str, pool: &str) -> serde_json::Value {
        let (s, text) = send(
            addr,
            "GET",
            &format!("/api/v1/plan/day-ahead?risk={risk}"),
            None,
            &[],
        )
        .await;
        assert_eq!(s, 200, "{text}");
        json_body(&text)["pools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["pool"] == pool)
            .unwrap()
            .clone()
    }

    fn first_sell(pool: &serde_json::Value) -> String {
        pool["orders"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["side"] == "sell")
            .unwrap()["start"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    async fn what_if(addr: SocketAddr, query: &str) -> (u16, serde_json::Value, String) {
        let (s, text) = send(
            addr,
            "GET",
            &format!("/api/v1/plan/day-ahead/what-if?{query}"),
            None,
            &[],
        )
        .await;
        let body = text.split_once("\r\n\r\n").map_or("", |(_, b)| b);
        let v = serde_json::from_str(body).unwrap_or(serde_json::Value::Null);
        (s, v, body.to_owned())
    }

    async fn offered(addr: SocketAddr, query: &str) -> Vec<String> {
        let (s, text) = send(
            addr,
            "GET",
            &format!("/api/v1/plan/day-ahead/why?{query}"),
            None,
            &[],
        )
        .await;
        assert_eq!(s, 200, "{text}");
        serde_json::from_value(json_body(&text)["what_ifs"].clone()).unwrap()
    }

    /// 042-zeitstrahl-lanes/SR-002, FR-001, FR-002: each pool lists the what-ifs *Warum?* offers;
    /// asked without a unit, the answer names the unit that changes most and equals the same
    /// question asked at that unit; and nothing about the plan or the release changes.
    #[tokio::test]
    async fn zeitstrahl_sr_002_a_what_if_without_a_unit_names_the_largest_change() {
        let (asked, fresh) = (demo().await, demo().await);
        let view = |addr| async move {
            let (s, text) = send(addr, "GET", "/api/v1/plan/day-ahead", None, &[]).await;
            assert_eq!(s, 200, "{text}");
            json_body(&text)
        };
        let before = view(asked.addr).await;
        let pool = plan_of(asked.addr, "balanced", "nord").await;
        let listed: Vec<String> = serde_json::from_value(pool["what_ifs"].clone()).unwrap();
        let q = format!("pool=nord&start={}", first_sell(&pool));
        assert_eq!(listed, offered(asked.addr, &q).await, "FR-001");
        for change in &listed {
            let (s, any, text) = what_if(asked.addr, &format!("pool=nord&change={change}")).await;
            assert_eq!(s, 200, "{change}: {text}");
            let delta = |u: &serde_json::Value| {
                (u["variant_mw"].as_f64().unwrap() - u["plan_mw"].as_f64().unwrap()).abs()
            };
            let units = any["units"].as_array().unwrap();
            let most = units.iter().map(delta).fold(0.0, f64::max);
            assert!(
                (delta(&any["at"]) - most).abs() < 1e-9,
                "{change}: at is the largest change"
            );
            let first = units
                .iter()
                .position(|u| (delta(u) - most).abs() < 1e-9)
                .unwrap();
            assert_eq!(
                any["at"]["start"], units[first]["start"],
                "{change}: the first on a tie"
            );
            let at = any["at"]["start"].as_str().unwrap();
            let (s, one, _) = what_if(
                asked.addr,
                &format!("pool=nord&change={change}&start={}", at.replace('+', "%2B")),
            )
            .await;
            assert_eq!(s, 200);
            assert_eq!(
                (&one["at"], &one["units"]),
                (&any["at"], &any["units"]),
                "{change}"
            );
        }
        let (s, _, text) = what_if(asked.addr, "pool=nord&change=no-such-thing").await;
        assert_eq!(s, 400, "{text}");
        assert_eq!(view(asked.addr).await, before, "the plan view");
        assert_eq!(view(asked.addr).await, view(fresh.addr).await);
        let release = |addr| async move {
            let (s, text) = post(addr, "/api/v1/book/day-ahead/release", "{}", "alice").await;
            assert_eq!(s, 200, "{text}");
            json_body(&text)["release"]["digest"].clone()
        };
        assert_eq!(release(asked.addr).await, release(fresh.addr).await);
    }

    /// Each unit's net position (sell positive) as the plan view shows it.
    fn nets(pool: &serde_json::Value) -> Vec<f64> {
        pool["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["discharge_mw"].as_f64().unwrap() - s["charge_mw"].as_f64().unwrap())
            .collect()
    }

    fn side(units: &serde_json::Value, key: &str) -> Vec<f64> {
        units
            .as_array()
            .unwrap()
            .iter()
            .map(|u| u[key].as_f64().unwrap())
            .collect()
    }

    fn close(a: &[f64], b: &[f64]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.011)
    }

    /// 036-what-if US1, SC-002, 036-what-if/SR-003: another risk is exactly the plan at that risk
    /// on the same scenarios — the base the plan as served; the same question, the same answer.
    #[tokio::test]
    async fn what_if_sr_003_another_risk_is_the_plan_at_that_risk() {
        let d = demo().await;
        let balanced = plan_of(d.addr, "balanced", "nord").await;
        let neutral = plan_of(d.addr, "neutral", "nord").await;
        let start = first_sell(&balanced);
        let q = format!("pool=nord&start={start}");
        assert_eq!(
            offered(d.addr, &q).await,
            ["risk:neutral", "risk:cautious"],
            "no reserve, no limit, no cycle cost: only the risks"
        );
        let (s, w, text) = what_if(d.addr, &format!("{q}&change=risk:neutral")).await;
        assert_eq!(s, 200, "{text}");
        assert_eq!(
            (w["change"].as_str(), w["risk"].as_str()),
            (Some("risk:neutral"), Some("balanced"))
        );
        assert!(
            close(&side(&w["units"], "plan_mw"), &nets(&balanced)),
            "{w}"
        );
        assert!(
            close(&side(&w["units"], "variant_mw"), &nets(&neutral)),
            "{w}"
        );
        for (k, pool) in [("plan", &balanced), ("variant", &neutral)] {
            assert_eq!(w[k]["expected"], pool["revenue"]["expected"], "{k}");
            assert_eq!(w[k]["cvar10"], pool["revenue"]["cvar10"], "{k}");
        }
        assert_eq!(
            w["at"]["start"].as_str().map(|s| s.replace("+00:00", "Z")),
            Some(start.replace("+00:00", "Z"))
        );
        assert!(
            w["at"]["plan_mw"].as_f64().unwrap() > 0.0,
            "the asked unit sells"
        );
        assert_ne!(w["plan"], w["variant"], "the risk setting changes the plan");
        let (_, _, again) = what_if(d.addr, &format!("{q}&change=risk:neutral")).await;
        assert_eq!(again, text, "the same question, the same answer");
    }

    /// 036-what-if US2, US3, 036-what-if/SR-002: no-reserve only while reserve is held, and then
    /// the energy plan without it earns at least as much (at neutral risk); a change not offered
    /// is refused naming the offered ones; the what-if needs authentication.
    #[tokio::test]
    async fn what_if_sr_002_only_offered_changes_and_authenticated() {
        let d = demo().await;
        let sell = first_sell(&plan_of(d.addr, "neutral", "nord").await);
        let q = format!("risk=neutral&pool=nord&start={sell}");
        let (s, _, text) = what_if(d.addr, &format!("{q}&change=no-reserve")).await;
        assert_eq!(s, 400, "{text}");
        assert!(
            text.contains("offered: risk:balanced, risk:cautious"),
            "{text}"
        );
        for bad in ["risk:neutral", "risk:bold", "everything", ""] {
            let (s, _, text) = what_if(d.addr, &format!("{q}&change={bad}")).await;
            assert_eq!(s, 400, "{bad}: {text}");
        }

        let (s, text) = release_balancing(d.addr, "alice").await;
        assert_eq!(s, 200, "{text}");
        assert!(offered(d.addr, &q).await.contains(&"no-reserve".to_owned()));
        let (s, w, text) = what_if(d.addr, &format!("{q}&change=no-reserve")).await;
        assert_eq!(s, 200, "{text}");
        let (plan, free) = (
            w["plan"]["expected"].as_f64().unwrap(),
            w["variant"]["expected"].as_f64().unwrap(),
        );
        assert!(
            free >= plan - 0.01,
            "holding reserve costs energy revenue: {plan} → {free}"
        );
        assert_eq!(
            w["plan"]["expected"],
            plan_of(d.addr, "neutral", "nord").await["revenue"]["expected"],
            "the base holds the reserve, as the plan does"
        );

        const TOKEN: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0";
        let locked = start(
            AuthConfig {
                token_hashes: parse_hashes(&hash_hex(TOKEN)).unwrap(),
                ..Default::default()
            },
            flexpoold::plan::Settings::default(),
            "",
        )
        .await;
        let (s, _, text) = what_if(locked.addr, &format!("{q}&change=risk:balanced")).await;
        assert_eq!(s, 401, "{text}");
        assert!(!text.contains("variant"));
    }

    /// 036-what-if US3: the buttons come from the facts — an order-size limit below the rated
    /// power and a cycle cost each add theirs, and each answers.
    #[tokio::test]
    async fn what_if_the_offer_follows_the_settings() {
        let d = start(
            proxied(),
            flexpoold::plan::Settings {
                max_order_mw: 5,
                cycle_cost: 12,
                ..Default::default()
            },
            "",
        )
        .await;
        let start = first_sell(&plan_of(d.addr, "balanced", "nord").await);
        let q = format!("pool=nord&start={start}");
        assert_eq!(
            offered(d.addr, &q).await,
            [
                "risk:neutral",
                "risk:cautious",
                "no-order-limit",
                "no-cycle-cost"
            ]
        );
        let (s, w, text) = what_if(d.addr, &format!("{q}&change=no-order-limit")).await;
        assert_eq!(s, 200, "{text}");
        let most = |k: &str| {
            side(&w["units"], k)
                .iter()
                .fold(0.0_f64, |m, v| m.max(v.abs()))
        };
        assert!(most("plan_mw") <= 5.0 + 1e-9, "{w}");
        assert!(
            most("variant_mw") > 5.0,
            "without the limit the pool uses its power: {w}"
        );
        let (s, _, text) = what_if(d.addr, &format!("{q}&change=no-cycle-cost")).await;
        assert_eq!(s, 200, "{text}");
    }

    /// 036-what-if US4, 036-what-if/SR-001: a what-if is a question, never a plan — after every
    /// offered what-if the plan view, the controls and the release equal a daemon never asked.
    #[tokio::test]
    async fn what_if_sr_001_a_question_changes_nothing() {
        let (asked, fresh) = (demo().await, demo().await);
        for d in [&asked, &fresh] {
            let (s, text) = release_balancing(d.addr, "alice").await;
            assert_eq!(s, 200, "{text}");
        }
        let view = |addr| async move {
            let (s, text) = send(addr, "GET", "/api/v1/plan/day-ahead", None, &[]).await;
            assert_eq!(s, 200, "{text}");
            json_body(&text)
        };
        let before = view(asked.addr).await;
        let pool = plan_of(asked.addr, "balanced", "nord").await;
        let q = format!("pool=nord&start={}", first_sell(&pool));
        let offer = offered(asked.addr, &q).await;
        assert!(offer.len() >= 3, "{offer:?}");
        for change in &offer {
            let (s, _, text) = what_if(asked.addr, &format!("{q}&change={change}")).await;
            assert_eq!(s, 200, "{change}: {text}");
        }
        assert_eq!(view(asked.addr).await, before, "the plan view");
        assert_eq!(view(asked.addr).await, view(fresh.addr).await);
        assert_eq!(
            controls(asked.addr).await["fingerprint"],
            controls(fresh.addr).await["fingerprint"]
        );
        let release = |addr| async move {
            let (s, text) = post(addr, "/api/v1/book/day-ahead/release", "{}", "alice").await;
            assert_eq!(s, 200, "{text}");
            json_body(&text)["release"]["digest"].clone()
        };
        assert_eq!(release(asked.addr).await, release(fresh.addr).await);
        assert!(
            !journal(asked.addr)
                .await
                .iter()
                .any(|r| r["text"].as_str().is_some_and(|t| t.contains("what-if"))),
            "not journaled"
        );
    }

    async fn outlook(addr: SocketAddr, pool: &str) -> serde_json::Value {
        let v = delivery(addr).await;
        v["pools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["pool"] == pool)
            .unwrap()["outlook"]
            .clone()
    }

    /// imbalance SC-001..003, 012-imbalance/SR-003: the trip is seen within a minute — the alarm dated at
    /// 18:46, not 19:00; the running quarter projected short; buy proposals equal to Kiel's share on
    /// the 0.1 MW step; nothing proposed without an impairment.
    #[tokio::test]
    async fn imbalance_sr_003_the_trip_is_seen_within_a_minute_with_bounded_proposals() {
        let d = demo().await;
        assert_eq!(
            post(d.addr, "/api/v1/book/day-ahead/release", "{}", "alice")
                .await
                .0,
            200
        );
        advance(d.addr).await;
        advance(d.addr).await;
        assert!(
            outlook(d.addr, "nord").await.is_null(),
            "no outlook before the delivery day"
        );
        advance_to(d.addr, "2025-10-02T18:30:00+02:00").await;
        let o = outlook(d.addr, "nord").await;
        assert!(o["impaired"].as_array().unwrap().is_empty(), "SC-003: {o}");
        assert!(
            o["units"]
                .as_array()
                .unwrap()
                .iter()
                .all(|u| u["proposal"].is_null())
        );
        advance_to(d.addr, "2025-10-02T18:46:00+02:00").await;
        let (_, text) = send(d.addr, "GET", "/api/v1/alarms", None, &[]).await;
        let alarms = json_body(&text)["alarms"].clone();
        let a = alarms
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == "alarm.delivery-deviation/nord")
            .expect("raised within a minute")
            .clone();
        assert_eq!(a["raised_at"], "2025-10-02T16:46:00Z", "SC-001");
        advance_to(d.addr, "2025-10-02T18:50:00+02:00").await;
        let o = outlook(d.addr, "nord").await;
        assert_eq!(o["unit_start"], "2025-10-02T16:45:00Z");
        assert!(o["projected_deviation_mwh"].as_f64().unwrap() < -3.0, "{o}");
        let imp = o["impaired"].as_array().unwrap();
        assert_eq!(imp.len(), 1);
        assert_eq!(
            (imp[0]["asset"].as_str(), imp[0]["measured_mw"].as_f64()),
            (Some("bess-kiel-1"), Some(0.0))
        );
        // Kiel's rated power: its share of a later quarter hour can exceed the running one's.
        let rated = 15.0;
        assert!(imp[0]["setpoint_mw"].as_f64().unwrap() <= rated);
        // 048-pool-envelope/SR-001: the setpoint is Kiel's share of the shared battery the plan was
        // made on, min(P, E / r) over the pool's sum, never its share of the rated power.
        let dir = std::path::Path::new(PORTFOLIO);
        let portfolio = flexpool_portfolio::parse(
            &std::fs::read_to_string(dir.join("portfolio.toml")).unwrap(),
            &std::fs::read_to_string(dir.join("assets.csv")).unwrap(),
        )
        .unwrap();
        let (ids, members): (Vec<String>, Vec<flexpool_plan::Member>) = portfolio
            .assets()
            .filter(|a| {
                a.kind == flexpool_portfolio::AssetKind::Battery
                    && portfolio.pool_of(a).is_some_and(|p| p.as_str() == "nord")
            })
            .map(|a| {
                let mw = |d: rust_decimal::Decimal| d.to_string().parse::<f64>().unwrap() / 1000.0;
                (
                    a.id.as_str().to_owned(),
                    flexpool_plan::Member {
                        power_mw: mw(a.rated_kw.value()),
                        energy_mwh: mw(a.energy_kwh.unwrap().value()),
                    },
                )
            })
            .unzip();
        let shares = flexpool_plan::shares(&members);
        let kiel = shares[ids.iter().position(|i| i == "bess-kiel-1").unwrap()];
        // The running quarter hour (16:45 UTC) is the day's 76th: the day starts 22:00 UTC.
        let n = nomination(d.addr).await;
        let nord = n["pools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["pool"] == "nord")
            .unwrap();
        let kw = |k: &str| nord[k][75].as_f64().unwrap();
        let scheduled = (kw("sell_kw") - kw("buy_kw")) / 1000.0;
        assert!(scheduled.abs() > 1.0, "the pool discharges: {scheduled}");
        let setpoint = imp[0]["setpoint_mw"].as_f64().unwrap();
        assert!(
            (setpoint - scheduled * kiel).abs() < 0.02,
            "{setpoint} MW, not {kiel} of {scheduled} MW"
        );
        // Batteries short of the pool's hours give up share; the others, Kiel among them, carry it.
        let power: f64 = members.iter().map(|m| m.power_mw).sum();
        assert!(kiel > 15.0 / power, "Kiel counts its full power");
        assert!(
            members
                .iter()
                .zip(&shares)
                .any(|(m, s)| *s < m.power_mw / power - 1e-6),
            "some battery is held back"
        );
        let units = o["units"].as_array().unwrap();
        assert_eq!(units.len(), 4);
        for u in units {
            let p = &u["proposal"];
            assert_eq!(p["side"], "buy", "a shortfall is bought back: {u}");
            let mw: f64 = p["mw"].as_str().unwrap().parse().unwrap();
            let need = -u["expected_deviation_mw"].as_f64().unwrap();
            assert!(
                mw <= need + 1e-9 && need - mw < 0.1 && need <= rated + 1e-9,
                "SC-002 {u}"
            );
            assert!(
                ((mw * 10.0).round() - mw * 10.0).abs() < 1e-9,
                "on the volume step"
            );
        }
        let sued = outlook(d.addr, "sued").await;
        assert!(
            sued["units"]
                .as_array()
                .unwrap()
                .iter()
                .all(|u| u["proposal"].is_null())
        );
    }

    /// 012-imbalance/SR-002: a silent battery is unknown — not short, no proposal from it.
    #[tokio::test]
    async fn imbalance_sr_002_a_silent_battery_is_unknown_not_short() {
        let dir = tempfile::tempdir().unwrap();
        let scenario = dir.path().join("offline.toml");
        let text = std::fs::read_to_string(SCENARIO).unwrap()
            + "\n[[fault]]\nasset = \"bess-hamburg-2\"\nkind = \"offline\"\nfrom = \"2025-10-02T18:40:00+02:00\"\nto = \"2025-10-02T18:44:00+02:00\"\n";
        std::fs::write(&scenario, text).unwrap();
        let d = start_in(
            proxied(),
            flexpoold::plan::Settings::default(),
            "",
            &scenario,
        )
        .await;
        assert_eq!(
            post(d.addr, "/api/v1/book/day-ahead/release", "{}", "alice")
                .await
                .0,
            200
        );
        advance(d.addr).await;
        advance(d.addr).await;
        advance_to(d.addr, "2025-10-02T18:42:00+02:00").await;
        let o = outlook(d.addr, "nord").await;
        let imp = o["impaired"].as_array().unwrap();
        let hh = imp
            .iter()
            .find(|i| i["asset"] == "bess-hamburg-2")
            .unwrap_or_else(|| panic!("silent battery listed: {o}"))
            .clone();
        assert!(
            hh["measured_mw"].is_null() && hh["quality"] == "offline",
            "{hh}"
        );
        assert!(
            o["unknown_mw"].as_f64().unwrap() > 1.0,
            "its setpoint is unknown: {o}"
        );
        for u in o["units"].as_array().unwrap() {
            assert_eq!(
                u["expected_deviation_mw"].as_f64().unwrap(),
                0.0,
                "not short: {u}"
            );
            assert!(u["proposal"].is_null(), "no proposal from an unknown: {u}");
        }
    }

    /// 012-imbalance/SR-001: the outlook and its proposals leave only through the authenticated
    /// delivery route; a remote caller without a token gets a 401 that carries none of it.
    #[tokio::test]
    async fn imbalance_sr_001_a_remote_caller_gets_no_outlook() {
        let d = start(proxied(), flexpoold::plan::Settings::default(), "").await;
        assert_eq!(
            post(d.addr, "/api/v1/book/day-ahead/release", "{}", "alice")
                .await
                .0,
            200
        );
        advance(d.addr).await;
        advance(d.addr).await;
        advance_to(d.addr, "2025-10-02T18:50:00+02:00").await;
        let local = outlook(d.addr, "nord").await;
        assert!(!local["units"].as_array().unwrap().is_empty(), "{local}");
        let fwd = [("X-Forwarded-For", "203.0.113.9")];
        let (status, text) =
            send(d.addr, "GET", "/api/v1/book/day-ahead/delivery", None, &fwd).await;
        assert_eq!(status, 401, "{text}");
        assert_eq!(json_body(&text)["code"], "unauthorized");
        for leak in ["outlook", "proposal", "impaired", "bess-", "nord"] {
            assert!(!text.contains(leak), "{leak} in {text}");
        }
    }

    // ── 033: the conduit to the real-time plane ────────────────────────────

    const RT_PLANNING: [u8; 32] = [7; 32];
    const RT_CORE: [u8; 32] = [9; 32];

    async fn start_rt() -> Daemon {
        let mut config =
            ServiceConfig::from_resolved(&resolve(SERVICE_SCHEMA, None, Vec::new()).unwrap());
        config.auth = std::sync::Arc::new(proxied());
        let sandbox = flexpoold::sandbox::Sandbox::new(
            flexpoold::sandbox::load(std::path::Path::new(SCENARIO)).unwrap(),
        );
        let dir = std::path::Path::new(PORTFOLIO);
        let portfolio = flexpool_portfolio::parse(
            &std::fs::read_to_string(dir.join("portfolio.toml")).unwrap(),
            &std::fs::read_to_string(dir.join("assets.csv")).unwrap(),
        )
        .unwrap();
        let app = flexpoold::router(
            &config,
            flexpoold::Parts {
                sandbox: Some(sandbox),
                portfolio: Some(std::sync::Arc::new(portfolio)),
                rt: flexpoold::rt::Keys {
                    signing: Some(factlog::SigningKey::from_bytes(&RT_PLANNING)),
                    core: Some(factlog::SigningKey::from_bytes(&RT_CORE).public_key()),
                },
                ..Default::default()
            },
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = oneshot::channel();
        let done = tokio::spawn(serve(listener, app, Limits::default(), async {
            let _ = rx.await;
        }));
        Daemon {
            addr,
            stop: Some(tx),
            done,
        }
    }

    fn rt_report(seq: u64, t: i64, mode: flexpool_rt::Mode) -> flexpool_rt::Report {
        flexpool_rt::Report {
            core: "test-core".into(),
            node: 2,
            voters: 3,
            reachable: 2,
            seq,
            t,
            journal_head: "test".into(),
            planning_contact: Some(t),
            plans: Vec::new(),
            groups: vec![flexpool_rt::GroupReport {
                id: "nord-rg1".into(),
                mode,
                since: t,
                manual: None,
                afrr_pos_kw: 5_000,
                afrr_neg_kw: 5_000,
                quarters: Vec::new(),
                seconds: Vec::new(),
            }],
            events: Vec::new(),
        }
    }

    async fn post_report(
        addr: SocketAddr,
        key: [u8; 32],
        r: &flexpool_rt::Report,
    ) -> (u16, String) {
        post_report_as(addr, key, flexpool_rt::REPORT_CONTEXT, r).await
    }

    async fn post_report_as(
        addr: SocketAddr,
        key: [u8; 32],
        context: &str,
        r: &flexpool_rt::Report,
    ) -> (u16, String) {
        let body = serde_json::to_string(r).unwrap();
        let sig = factlog::SigningKey::from_bytes(&key)
            .sign(context, body.as_bytes())
            .to_string();
        send(
            addr,
            "POST",
            "/api/v1/rt/reports",
            Some(("application/json", &body)),
            &[(flexpool_rt::SIGNATURE_HEADER, &sig)],
        )
        .await
    }

    /// 033-afrr-loop/SR-001: the plan carries the awarded aFRR only, signed with rt.signing_key,
    /// within the batteries' ratings; without a balancing release there is none.
    #[tokio::test]
    async fn rt_sr_001_the_plan_is_signed_awarded_and_within_ratings() {
        let d = start_rt().await;
        let path = "/api/v1/rt/plan?day=2025-10-02";
        assert_eq!(send(d.addr, "GET", path, None, &[]).await.0, 404);
        assert_eq!(release_balancing(d.addr, "alice").await.0, 200);
        advance_to(d.addr, AFRR_RESULTS).await;
        let (s, text) = send(d.addr, "GET", path, None, &[]).await;
        assert_eq!(s, 200, "{text}");
        let (head, body) = text.split_once("\r\n\r\n").unwrap();
        let sig = head
            .lines()
            .find_map(|l| l.strip_prefix(&format!("{}: ", flexpool_rt::SIGNATURE_HEADER)))
            .expect("signed");
        let sig: factlog::Signature = sig.parse().unwrap();
        let planner = factlog::SigningKey::from_bytes(&RT_PLANNING).public_key();
        planner
            .verify(flexpool_rt::PLAN_CONTEXT, body.as_bytes(), &sig)
            .expect("the plan verifies");
        assert!(
            planner
                .verify(flexpool_rt::REPORT_CONTEXT, body.as_bytes(), &sig)
                .is_err(),
            "a plan's signature is never a report's"
        );
        let plan = flexpool_rt::parse(body.as_bytes()).expect("a plan");
        assert_eq!(plan.day, "2025-10-02");
        let g = plan
            .groups
            .iter()
            .find(|g| g.id == "nord-rg1")
            .expect("RG Nord 1");
        let rated: i64 = g.batteries.iter().map(|b| b.rated_kw).sum();
        assert!(
            g.quarters
                .iter()
                .any(|q| q.afrr_pos_kw > 0 || q.afrr_neg_kw > 0),
            "awarded"
        );
        for q in &g.quarters {
            assert!(q.afrr_pos_kw <= rated && q.afrr_neg_kw <= rated);
            assert_eq!(q.afrr_pos_kw % 1_000, 0, "whole MW awarded");
            for (kw, b) in q.operating_kw.iter().zip(&g.batteries) {
                assert!(kw.abs() <= b.rated_kw);
            }
        }
    }

    /// 033-afrr-loop/SR-006: with aFRR awarded and no verified report, the core counts as silent.
    #[tokio::test]
    async fn rt_sr_006_no_report_while_awarded_is_a_silent_core() {
        let d = start_rt().await;
        assert_eq!(release_balancing(d.addr, "alice").await.0, 200);
        advance_to(d.addr, AFRR_RESULTS).await;
        let (s, text) = send(d.addr, "GET", "/api/v1/rt/plan?day=2025-10-02", None, &[]).await;
        assert_eq!(s, 200, "{text}");
        let plan = flexpool_rt::parse(text.split_once("\r\n\r\n").unwrap().1.as_bytes()).unwrap();
        let awarded = plan
            .groups
            .iter()
            .flat_map(|g| &g.quarters)
            .find(|q| q.afrr_pos_kw > 0 || q.afrr_neg_kw > 0)
            .expect("an awarded quarter")
            .start;
        let silent = |text: &str| {
            json_body(text)["alarms"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a["id"] == "alarm.rt-silent/flexrtd")
        };
        let (_, text) = send(d.addr, "GET", "/api/v1/alarms", None, &[]).await;
        assert!(!silent(&text), "nothing awarded yet: not silent");
        let into = (awarded + time::Duration::minutes(1))
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
        advance_to(d.addr, &into).await;
        let (_, text) = send(d.addr, "GET", "/api/v1/alarms", None, &[]).await;
        assert!(silent(&text), "{text}");
    }

    /// A core without a plan alarms only for the group that holds aFRR then, not for the others.
    #[tokio::test]
    async fn rt_plan_expired_names_only_the_awarded_group() {
        let d = start_rt().await;
        assert_eq!(release_balancing(d.addr, "alice").await.0, 200);
        advance_to(d.addr, AFRR_RESULTS).await;
        let (_, text) = send(d.addr, "GET", "/api/v1/rt/plan?day=2025-10-02", None, &[]).await;
        let plan = flexpool_rt::parse(text.split_once("\r\n\r\n").unwrap().1.as_bytes()).unwrap();
        let awarded = plan
            .groups
            .iter()
            .find(|g| g.id == "nord-rg1")
            .and_then(|g| {
                g.quarters
                    .iter()
                    .find(|q| q.afrr_pos_kw > 0 || q.afrr_neg_kw > 0)
            })
            .expect("an awarded quarter")
            .start
            + time::Duration::minutes(1);
        let mut r = rt_report(1, awarded.unix_timestamp(), flexpool_rt::Mode::NoPlan);
        let mut sued = r.groups[0].clone();
        sued.id = "sued-rg1".into();
        r.groups.push(sued);
        assert_eq!(post_report(d.addr, RT_CORE, &r).await.0, 204);
        let into = awarded
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
        advance_to(d.addr, &into).await;
        let (_, text) = send(d.addr, "GET", "/api/v1/alarms", None, &[]).await;
        let ids: Vec<String> = json_body(&text)["alarms"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|a| a["id"].as_str().map(str::to_owned))
            .filter(|id| id.starts_with("alarm.rt-plan-expired/"))
            .collect();
        assert_eq!(ids, ["alarm.rt-plan-expired/nord-rg1"], "{text}");
    }

    /// 033-afrr-loop/SR-006: reports verify against the core's key and only grow; a lost setpoint
    /// in one raises the P1 alarm; the view is the only MCP tool.
    #[tokio::test]
    async fn rt_sr_006_reports_are_verified_ordered_and_alarm() {
        let d = start_rt().await;
        let t = time::macros::datetime!(2025-10-01 07:00 +02:00).unix_timestamp();
        assert_eq!(
            post_report(
                d.addr,
                [1; 32],
                &rt_report(10, t, flexpool_rt::Mode::Following)
            )
            .await
            .0,
            401,
            "another key"
        );
        assert_eq!(
            post_report_as(
                d.addr,
                RT_CORE,
                flexpool_rt::PLAN_CONTEXT,
                &rt_report(10, t, flexpool_rt::Mode::Following)
            )
            .await
            .0,
            401,
            "the core's key, but a plan's signature"
        );
        assert_eq!(
            post_report(
                d.addr,
                RT_CORE,
                &rt_report(10, t, flexpool_rt::Mode::Following)
            )
            .await
            .0,
            204
        );
        assert_eq!(
            post_report(
                d.addr,
                RT_CORE,
                &rt_report(10, t, flexpool_rt::Mode::Following)
            )
            .await
            .0,
            409,
            "not newer"
        );
        assert_eq!(
            post_report(
                d.addr,
                RT_CORE,
                &rt_report(11, t, flexpool_rt::Mode::SetpointLost)
            )
            .await
            .0,
            204
        );
        let (s, text) = send(d.addr, "GET", "/api/v1/rt", None, &[]).await;
        assert_eq!(s, 200, "{text}");
        let view = json_body(&text);
        assert_eq!(view["core"]["id"], "test-core", "{view}");
        assert_eq!(
            (
                view["core"]["node"].as_u64(),
                view["core"]["voters"].as_u64()
            ),
            (Some(2), Some(3)),
            "the leading node and its group (034-rt-failover/FR-007)"
        );
        // The engine sees the condition on its next step.
        advance_to(d.addr, "2025-10-01T07:05:00+02:00").await;
        let (_, text) = send(d.addr, "GET", "/api/v1/alarms", None, &[]).await;
        assert!(
            json_body(&text)["alarms"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a["id"] == "alarm.rt-setpoint-lost/nord-rg1"),
            "{text}"
        );
        let (_, text) = send(d.addr, "GET", "/api/v1/openapi.json", None, &[]).await;
        let doc = json_body(&text);
        assert_eq!(
            doc["paths"]["/api/v1/rt"]["get"]["x-mcp"]["tool"],
            "get_realtime"
        );
        assert!(
            doc["paths"]["/api/v1/rt/plan"]["get"]
                .get("x-mcp")
                .is_none()
        );
        assert!(
            doc["paths"]["/api/v1/rt/reports"]["post"]
                .get("x-mcp")
                .is_none()
        );
    }

    // ── 035: the Abruf in the book ──────────────────────────────────────────

    fn quarter(
        group: &str,
        start: &str,
        delivered_neg_wh: u64,
        accepted_neg_wh: u64,
    ) -> flexpool_rt::QuarterVerdict {
        flexpool_rt::QuarterVerdict {
            group: group.into(),
            start: time::OffsetDateTime::parse(
                start,
                &time::format_description::well_known::Rfc3339,
            )
            .unwrap()
            .unix_timestamp(),
            seconds: 900,
            allowed: 900,
            acceptable: 0,
            outside: 0,
            passed: true,
            requested_pos_wh: 0,
            requested_neg_wh: accepted_neg_wh,
            delivered_pos_wh: 0,
            delivered_neg_wh,
            accepted_pos_wh: 0,
            accepted_neg_wh,
        }
    }

    fn unit_at<'a>(v: &'a serde_json::Value, pool: &str, start: &str) -> &'a serde_json::Value {
        let p = v["pools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["pool"] == pool)
            .unwrap();
        p["units"]
            .as_array()
            .unwrap()
            .iter()
            .find(|u| {
                time::OffsetDateTime::parse(
                    u["start"].as_str().unwrap(),
                    &time::format_description::well_known::Rfc3339,
                )
                .unwrap()
                    == time::OffsetDateTime::parse(
                        start,
                        &time::format_description::well_known::Rfc3339,
                    )
                    .unwrap()
            })
            .unwrap_or_else(|| panic!("no unit at {start} in {p}"))
    }

    /// 035-afrr-energy US1, US3, SR-001, SR-002: one verified report brings every quarter; the
    /// accepted energy is part of the schedule, so an activation leaves the deviation where it
    /// was and raises no alarm; delivery beyond the channel stays a deviation; a group the
    /// portfolio does not know credits no pool; a forged report changes nothing.
    #[tokio::test]
    async fn afrr_sr_001_sr_002_the_accepted_abruf_is_part_of_the_schedule() {
        let d = start_rt().await;
        assert_eq!(
            post(d.addr, "/api/v1/book/day-ahead/release", "{}", "alice")
                .await
                .0,
            200
        );
        advance(d.addr).await;
        advance(d.addr).await;
        advance_to(d.addr, "2025-10-02T18:30:00+02:00").await;
        let before = delivery(d.addr).await;
        let dev = |v: &serde_json::Value, at: &str| {
            unit_at(v, "nord", at)["deviation_mwh"].as_f64().unwrap()
        };
        let (q1700, q1715, q1730, q1815) = (
            "2025-10-02T17:00:00+02:00",
            "2025-10-02T17:15:00+02:00",
            "2025-10-02T17:30:00+02:00",
            "2025-10-02T18:15:00+02:00",
        );
        assert_eq!(deviation_alarms(d.addr).await, Vec::<String>::new());
        assert!(unit_at(&before, "nord", q1700)["afrr_mwh"].is_null());

        // A forged report: refused, nothing booked.
        let mut forged = rt_report(1, 0, flexpool_rt::Mode::Following);
        forged.groups[0].quarters = vec![quarter("nord-rg1", q1700, 5_000_000, 5_000_000)];
        assert_eq!(post_report(d.addr, [1; 32], &forged).await.0, 401);
        assert!(unit_at(&delivery(d.addr).await, "nord", q1700)["afrr_mwh"].is_null());

        // One report with four quarters: 5 MWh of negative aFRR accepted at 17:00; 8 delivered
        // and 5 accepted at 17:15; a group nobody knows at 17:30; 5 MWh accepted in the last
        // completed quarter, 18:15, which would be an alarm if it counted as a deviation.
        let mut r = rt_report(2, 0, flexpool_rt::Mode::Following);
        r.groups[0].quarters = vec![
            quarter("nord-rg1", q1700, 5_000_000, 5_000_000),
            quarter("nord-rg1", q1715, 8_000_000, 5_000_000),
            quarter("elsewhere-rg9", q1730, 5_000_000, 5_000_000),
            quarter("nord-rg1", q1815, 5_000_000, 5_000_000),
        ];
        assert_eq!(post_report(d.addr, RT_CORE, &r).await.0, 204);
        let after = delivery(d.addr).await;
        let u = unit_at(&after, "nord", q1700);
        assert_eq!(u["afrr_mwh"], -5.0, "{u}");
        assert!(
            (dev(&after, q1700) - dev(&before, q1700)).abs() < 0.01,
            "an Abruf is not an imbalance: {u}"
        );
        let excess = dev(&after, q1715) - dev(&before, q1715);
        assert!(
            (excess + 3.0).abs() < 0.01,
            "only the accepted part is schedule: {excess}"
        );
        for p in after["pools"].as_array().unwrap() {
            let u = unit_at(&after, p["pool"].as_str().unwrap(), q1730);
            assert!(
                u["afrr_mwh"].is_null(),
                "an unknown group credits no pool: {u}"
            );
        }
        let nord = after["pools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["pool"] == "nord")
            .unwrap();
        assert_eq!(nord["afrr_mwh"], -15.0, "{nord}");
        assert!(
            (dev(&after, q1815) - dev(&before, q1815)).abs() < 0.01,
            "{after}"
        );
        assert_eq!(
            deviation_alarms(d.addr).await,
            Vec::<String>::new(),
            "an Abruf raises no deviation alarm"
        );
        // A quarter reported again with other numbers: the latest report wins.
        let mut again = rt_report(3, 0, flexpool_rt::Mode::Following);
        again.groups[0].quarters = vec![quarter("nord-rg1", q1700, 4_000_000, 4_000_000)];
        assert_eq!(post_report(d.addr, RT_CORE, &again).await.0, 204);
        let latest = delivery(d.addr).await;
        assert_eq!(unit_at(&latest, "nord", q1700)["afrr_mwh"], -4.0);
        // The real-time card shows the last quarter's energy.
        let (_, text) = send(d.addr, "GET", "/api/v1/rt", None, &[]).await;
        let q = &json_body(&text)["groups"][0]["quarter"];
        assert_eq!(
            (q["accepted_mwh"].as_f64(), q["delivered_mwh"].as_f64()),
            (Some(-4.0), Some(-4.0)),
            "{q}"
        );
    }

    /// 035-afrr-energy FR-003: an Abruf in the running quarter is expected, not an imbalance.
    /// The sandbox batteries deliver what the core reports; the projection expects it, so no
    /// battery is impaired, the projection stays where it was and nothing is proposed.
    #[tokio::test]
    async fn a_running_abruf_is_expected_not_projected_as_an_imbalance() {
        let d = start_rt().await;
        assert_eq!(
            post(d.addr, "/api/v1/book/day-ahead/release", "{}", "alice")
                .await
                .0,
            200
        );
        advance(d.addr).await;
        advance(d.addr).await;
        advance_to(d.addr, "2025-10-02T18:31:00+02:00").await;
        let before = outlook(d.addr, "nord").await;
        assert_eq!(before["impaired"], serde_json::json!([]), "{before}");

        // 4 MW of negative aFRR since 18:30, every second in the allowed band.
        let q = time::OffsetDateTime::parse(
            "2025-10-02T18:30:00+02:00",
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap()
        .unix_timestamp();
        let mut r = rt_report(1, q + 60, flexpool_rt::Mode::Following);
        r.groups[0].seconds = (q..=q + 60)
            .map(|t| flexpool_rt::Second {
                t,
                target_kw: Some(-4_000),
                setpoint_kw: -4_000,
                low_kw: -4_000,
                high_kw: -4_000,
                reserve_kw: Some(-4_000),
                band: Some(flexpool_rt::Band::Allowed),
            })
            .collect();
        assert_eq!(post_report(d.addr, RT_CORE, &r).await.0, 204);
        let after = outlook(d.addr, "nord").await;
        assert_eq!(after["impaired"], serde_json::json!([]), "{after}");
        let moved = after["projected_deviation_mwh"].as_f64().unwrap()
            - before["projected_deviation_mwh"].as_f64().unwrap();
        assert!(moved.abs() < 0.01, "the Abruf is no imbalance: {moved}");
        assert!(
            after["units"]
                .as_array()
                .unwrap()
                .iter()
                .all(|u| u["proposal"].is_null()),
            "{after}"
        );
    }
}

/// The `flexpoold` binary's own commands (001 US-4).
mod binary {
    #![allow(clippy::unwrap_used, reason = "tests fail loudly")]

    use std::io::Write as _;
    use std::process::Command;

    fn flexpoold_bin() -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_flexpoold"));
        c.env_remove("FLEXPOOL_CONFIG");
        c
    }

    #[test]
    fn check_config_lists_every_problem_and_exits_2() {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(b"http.listen = \"nope\"\nhttp.bogus = 1\n")
            .unwrap();
        let out = flexpoold_bin()
            .args(["check-config", "--config"])
            .arg(f.path())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("2 configuration problem(s)"), "{err}");
        assert!(err.contains("http.listen") && err.contains("http.bogus"));
    }

    #[test]
    fn check_config_shows_sources_and_json() {
        let out = flexpoold_bin()
            .args(["check-config", "--json"])
            .env("FLEXPOOL_LOG_LEVEL", "debug")
            .output()
            .unwrap();
        assert!(out.status.success());
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let level = &json["entries"]["log.level"];
        assert_eq!(level["value"], "debug");
        assert_eq!(level["source"]["at"], "FLEXPOOL_LOG_LEVEL");
    }

    /// The example configuration is valid, names every key and gives each its default.
    #[test]
    fn the_example_configuration_is_complete_and_valid() {
        let example = concat!(env!("CARGO_MANIFEST_DIR"), "/../../flexpoold.example.toml");
        let out = flexpoold_bin()
            .env_remove("RUST_LOG")
            .env_remove("LOG_FORMAT")
            .args(["check-config", "--json", "--config", example])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        for setting in flexpoold::schema() {
            let entry = &json["entries"][setting.key];
            assert_eq!(
                entry["source"]["kind"], "file",
                "{} is missing",
                setting.key
            );
            if !setting.secret {
                assert_eq!(
                    entry["value"].as_str(),
                    setting.default,
                    "{} differs from its default",
                    setting.key
                );
            }
        }
    }
}

/// The flexibility market end to end (FX3) and erasure (N6), over HTTP: signed inbound events,
/// an offer drafted and sent by a person, an order, a settlement, an erasure.
mod market_api {
    use super::*;
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};

    const SECRET: &str = "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw";
    const CP: &str = "ea1.2026-11.netz-nord.example:cp-hh-nord";
    const SOURCE: &str = "https://estate.example/tenants/swm/fms";

    type Received = Arc<Mutex<Vec<(http::HeaderMap, String)>>>;

    async fn receiver() -> (String, Received) {
        let got: Received = Arc::default();
        let g = Arc::clone(&got);
        let app = axum::Router::new().route(
            "/hook",
            post(move |headers: http::HeaderMap, body: String| {
                let g = Arc::clone(&g);
                async move {
                    g.lock().unwrap().push((headers, body));
                    http::StatusCode::NO_CONTENT
                }
            }),
        );
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/hook", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        (url, got)
    }

    fn demo() -> Arc<flexpool_portfolio::Portfolio> {
        let dir = std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/portfolios/demo"
        ));
        Arc::new(flexpoold::portfolio::load(dir).unwrap().0)
    }

    async fn start(hook: &str) -> Daemon {
        start_in(hook, &tempfile::tempdir().unwrap().keep()).await.0
    }

    /// A daemon whose journal (and the outbox's spool beside it) lives in `dir`, with the handle
    /// that stops its outbox (a restart stops both).
    async fn start_in(hook: &str, dir: &std::path::Path) -> (Daemon, tokio::task::AbortHandle) {
        start_for(hook, dir, "dso.example").await
    }

    /// [`start_in`] with the market configured for `operator` only.
    async fn start_for(
        hook: &str,
        dir: &std::path::Path,
        operator: &str,
    ) -> (Daemon, tokio::task::AbortHandle) {
        let journal = dir.join("journal.jsonl");
        // The grid operator's market and the erasure receiver are two receivers on one test server.
        let market = format!("{operator}={hook}");
        let market_secret = format!("{operator}={SECRET}");
        let erasure = format!("{hook}?erasure");
        let env = [
            (
                "FLEXPOOL_EVENTS_SOURCE",
                "https://estate.example/tenants/swm/flexpool",
            ),
            ("FLEXPOOL_FLEX_MARKETS", market.as_str()),
            ("FLEXPOOL_FLEX_MARKET_SECRETS", market_secret.as_str()),
            ("FLEXPOOL_ERASURE_WEBHOOKS", erasure.as_str()),
            ("FLEXPOOL_ERASURE_WEBHOOK_SECRET", SECRET),
            ("FLEXPOOL_EVENTS_INBOUND_SECRETS", SECRET),
            ("FLEXPOOL_FLEX_DOMAIN", "agr.example"),
            ("FLEXPOOL_FLEX_PRICE_EUR_PER_MWH", "120"),
        ]
        .map(|(k, v)| (k.to_owned(), v.to_owned()));
        let resolved = flexpool_service::config::resolve(&flexpoold::schema(), None, env).unwrap();
        assert!(
            flexpoold::cross_check(&resolved).is_empty(),
            "{:?}",
            flexpoold::cross_check(&resolved)
        );
        let portfolio = demo();
        let telemetry = flexpoold::telemetry::Telemetry::for_parts(Arc::clone(&portfolio), None);
        let alarms =
            flexpoold::alarms::Alarms::open(Arc::clone(&telemetry), Some(&journal), None).unwrap();
        let (market, erasures, outbox) =
            flexpoold::market_parts(&resolved, &portfolio, Some(telemetry), Some(alarms), false)
                .unwrap();
        let worker = tokio::spawn(outbox.unwrap().run()).abort_handle();
        let mut config = flexpool_service::config::ServiceConfig::from_resolved(&resolved);
        config.auth = Arc::new(loopback_auth());
        let app = flexpoold::router(
            &config,
            flexpoold::Parts {
                portfolio: Some(portfolio),
                market: Some(market),
                erasures: Some(erasures),
                ..Default::default()
            },
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = oneshot::channel();
        let done = tokio::spawn(serve(listener, app, Limits::default(), async {
            let _ = rx.await;
        }));
        (
            Daemon {
                addr,
                stop: Some(tx),
                done,
            },
            worker,
        )
    }

    /// POSTs `body`, signed with `SECRET` unless `signed` is false.
    async fn post_events(addr: SocketAddr, body: &str, signed: bool) -> (u16, String) {
        let ts = time::OffsetDateTime::now_utc().unix_timestamp();
        let head = if signed {
            sign(SECRET, ts, body)
        } else {
            String::new()
        };
        post_raw(addr, body, &head).await
    }

    /// Standard Webhooks headers for `body`, signed with `secret` at `ts`.
    fn sign(secret: &str, ts: i64, body: &str) -> String {
        let id = "msg_1";
        let sig = standardwebhooks::Webhook::new(secret)
            .unwrap()
            .sign(id, ts, body.as_bytes())
            .unwrap();
        format!("webhook-id: {id}\r\nwebhook-timestamp: {ts}\r\nwebhook-signature: {sig}\r\n")
    }

    async fn post_raw(addr: SocketAddr, body: &str, head: &str) -> (u16, String) {
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(
            format!(
                "POST /api/v1/events HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/cloudevents+json\r\n{head}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        )
        .await
        .unwrap();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out).await;
        let text = String::from_utf8_lossy(&out).into_owned();
        (
            text.split(' ')
                .nth(1)
                .and_then(|c| c.parse().ok())
                .unwrap_or(0),
            text,
        )
    }

    fn fixture(name: &str) -> Value {
        let path = format!(
            "{}/fixtures/profiles/{name}.example.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn event(id: &str, dataschema: &str, classification: &str, data: Value) -> Value {
        json!({"specversion": "1.0", "id": id, "source": SOURCE, "type": "de.fms.flex.anything", "dataschema": dataschema,
            "time": "2026-11-29T10:00:00Z", "dataclassification": classification, "data": data,
            "traceparent": "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"})
    }

    /// The example request, moved to the demo's congestion point and to the day after tomorrow.
    fn flex_request() -> Value {
        let day = time::OffsetDateTime::now_utc().date() + time::Duration::days(2);
        let expires = (time::OffsetDateTime::now_utc() + time::Duration::days(1))
            .replace_nanosecond(0)
            .unwrap()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
        let mut r = fixture("flex-request@1");
        r["market"]["congestion_point"] = json!(CP);
        r["market"]["period"]["date"] = json!(day.to_string());
        r["expiration"] = json!(expires);
        // The demo homes are small: ask for less consumption, 0 to 200 kW, 17:00 to 18:15.
        r["isps"] = json!([{"start": 69, "duration": 5, "disposition": "requested", "min_power": -200000, "max_power": 0}]);
        r
    }

    async fn get_json(addr: SocketAddr, path: &str) -> Value {
        let (status, text) = request(addr, "GET", path, b"").await;
        assert_eq!(status, 200, "{path}: {text}");
        json_body(&text)
    }

    /// 013-flex-market/SR-002 (a repeat is a duplicate), SR-011 (sent_by, sent_at).
    #[tokio::test]
    async fn a_request_becomes_an_offer_a_person_sends_then_order_settlement_and_erasure() {
        let (hook, got) = receiver().await;
        let d = start(&hook).await;
        let req = event(
            "req-1",
            "urn:open-utility-stack:flex-request:1",
            "internal",
            flex_request(),
        );
        let body = req.to_string();

        // G8: an unsigned event is refused; CE-6: no classification is refused.
        assert_eq!(post_events(d.addr, &body, false).await.0, 401);
        let mut bare = req.clone();
        bare.as_object_mut().unwrap().remove("dataclassification");
        let (status, text) = post_events(d.addr, &bare.to_string(), true).await;
        assert_eq!(status, 400, "{text}");
        assert!(text.contains("dataclassification"));

        // A signed request drafts an offer; the resend is a duplicate (CE-1).
        let (status, text) = post_events(d.addr, &body, true).await;
        assert_eq!(status, 200, "{text}");
        let outcome = &json_body(&text)["events"][0];
        assert_eq!(outcome["outcome"], "accepted", "{outcome}");
        assert!(
            outcome["detail"].as_str().unwrap().contains("drafted"),
            "{outcome}"
        );
        let (_, again) = post_events(d.addr, &body, true).await;
        assert_eq!(json_body(&again)["events"][0]["outcome"], "duplicate");

        let offers = get_json(d.addr, "/api/v1/flex/offers").await;
        let offer = &offers[0];
        assert_eq!(offer["status"], "draft");
        assert_eq!(
            offer["market_configured"], true,
            "the operator's market is configured"
        );
        let id = offer["message_id"].as_str().unwrap().to_owned();
        assert!(
            offer["document"]["options"][0]["isps"][0]["power"]
                .as_i64()
                .unwrap()
                < 0,
            "less consumption"
        );
        assert!(
            got.lock().unwrap().is_empty(),
            "nothing leaves before a person sends it"
        );

        // A person sends it; it leaves signed, as flex-offer@1, caused by the request.
        let (status, text) = request(
            d.addr,
            "POST",
            &format!("/api/v1/flex/offers/{id}/send"),
            b"",
        )
        .await;
        assert_eq!(status, 200, "{text}");
        let sent_view = json_body(&text);
        assert_eq!(sent_view["status"], "sent");
        assert!(
            sent_view["sent_by"].is_string() && sent_view["sent_at"].is_string(),
            "{sent_view}"
        );
        let (status, _) = request(
            d.addr,
            "POST",
            &format!("/api/v1/flex/offers/{id}/send"),
            b"",
        )
        .await;
        assert_eq!(status, 409, "sent once");
        let end = Instant::now() + Duration::from_secs(5);
        while got.lock().unwrap().len() < 2 {
            assert!(
                Instant::now() < end,
                "the prognosis and the offer never arrived"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        // 013-flex-market/SR-015: the D-Prognosis leaves first, for the whole day.
        let (headers, first) = got.lock().unwrap()[0].clone();
        standardwebhooks::Webhook::new(SECRET)
            .unwrap()
            .verify(first.as_bytes(), &headers)
            .unwrap();
        let prognosis: Value = serde_json::from_str(&first).unwrap();
        assert_eq!(
            prognosis["dataschema"],
            "urn:open-utility-stack:flex-prognosis:1"
        );
        assert_eq!(prognosis["data"]["revision"], 1);
        // The person who sent it leaves as a pseudonym or a token fingerprint, never a name or address.
        let authid = prognosis["authid"].as_str().unwrap();
        assert!(
            matches!(prognosis["authtype"].as_str(), Some("user" | "api_key")),
            "{prognosis}"
        );
        assert!(
            (authid.starts_with("user:") || authid.starts_with("token:")) && !authid.contains('@'),
            "{authid}"
        );
        assert_eq!(prognosis["data"]["isps"][0]["start"], 1);
        let covered: u64 = prognosis["data"]["isps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["duration"].as_u64().unwrap())
            .sum();
        assert!([92, 96, 100].contains(&covered), "the whole day: {covered}");
        let sent_view = get_json(d.addr, "/api/v1/flex/offers").await;
        assert_eq!(sent_view[0]["prognosis"]["message_id"], prognosis["id"]);
        let (headers, sent) = got.lock().unwrap()[1].clone();
        standardwebhooks::Webhook::new(SECRET)
            .unwrap()
            .verify(sent.as_bytes(), &headers)
            .unwrap();
        let sent: Value = serde_json::from_str(&sent).unwrap();
        assert_eq!(sent["dataschema"], "urn:open-utility-stack:flex-offer:1");
        assert_eq!(sent["dataclassification"], "confidential");
        assert_eq!(
            (sent["causationid"].as_str(), sent["subject"].as_str()),
            (Some("req-1"), Some(CP))
        );
        assert_eq!(
            sent["traceparent"], req["traceparent"],
            "the trace that started the chain"
        );
        assert_eq!(sent["id"], json!(id));

        // The operator orders the option.
        let doc = &offer["document"];
        let mut order = fixture("flex-order@1");
        order["market"] = doc["market"].clone();
        order["market"]["sender"] = json!("dso.example");
        order["market"]["recipient"] = json!("agr.example");
        order["market"]["message_id"] = json!("c1d2e3f4-a5b6-4c7d-8e9f-0a1b2c3d4e5f");
        order["market"]
            .as_object_mut()
            .unwrap()
            .remove("conversation_id");
        order["flex_offer"] = json!(id);
        order["baseline"] = json!({"method": "dprognosis@1"});
        order["isps"] = doc["options"][0]["isps"].clone();
        let (status, text) = post_events(
            d.addr,
            &event(
                "ord-1",
                "urn:open-utility-stack:flex-order:1",
                "confidential",
                order.clone(),
            )
            .to_string(),
            true,
        )
        .await;
        assert_eq!(status, 200, "{text}");
        assert_eq!(
            json_body(&text)["events"][0]["outcome"],
            "accepted",
            "{text}"
        );

        // A settlement's id must be <message_id>/<client_reference>; without measurements it is held.
        let mut settlement = fixture("flex-settlement@1");
        settlement["market"] = order["market"].clone();
        settlement["market"]["message_id"] = json!("e9f8a7b6-c5d4-4e3f-a2b1-c0d9e8f7a6b5");
        let wrong = event(
            "set-1",
            "urn:open-utility-stack:flex-settlement:1",
            "confidential",
            settlement.clone(),
        );
        assert_eq!(post_events(d.addr, &wrong.to_string(), true).await.0, 400);
        let right = event(
            "e9f8a7b6-c5d4-4e3f-a2b1-c0d9e8f7a6b5/DSO-2026-1201-0042",
            "urn:open-utility-stack:flex-settlement:1",
            "confidential",
            settlement,
        );
        let (status, text) = post_events(d.addr, &right.to_string(), true).await;
        assert_eq!(status, 200, "{text}");
        let settled = get_json(d.addr, "/api/v1/flex/settlements").await;
        assert_eq!(
            settled[0]["verdict"]["verdict"], "unverifiable",
            "{settled}"
        );

        // An erasure names a home battery by its Marktlokation: it leaves the offers at once.
        let split = offer["split"].as_array().unwrap();
        let asset = split[0]["asset"].as_str().unwrap();
        let portfolio = demo();
        let malo = portfolio
            .assets()
            .find(|a| a.id.as_str() == asset)
            .unwrap()
            .malo
            .clone()
            .unwrap();
        let erasure = json!({"profile": "erasure@1", "subject": {"kind": "party", "id": "p-7", "scheme": "esales"},
            "also_known_as": [{"kind": "metering-point", "id": malo}], "basis": "request", "erased_at": "2026-11-29T09:30:00Z"});
        let mut er = event(
            "er-1",
            "urn:open-utility-stack:erasure:1",
            "confidential",
            erasure,
        );
        er["dataregulation"] = json!("GDPR");
        er["datacategory"] = json!("standard");
        let (status, text) = post_events(d.addr, &er.to_string(), true).await;
        assert_eq!(status, 200, "{text}");
        assert!(text.contains(&format!("remove {asset}")), "{text}");
        let erasures = get_json(d.addr, "/api/v1/erasures").await;
        assert_eq!(erasures[0]["status"], "action-required");
        // A revision replaces the request for this congestion point and day.
        let mut req2 = flex_request();
        req2["market"]["message_id"] = json!("3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e60");
        req2["revision"] = json!(2);
        let (status, text) = post_events(
            d.addr,
            &event(
                "req-2",
                "urn:open-utility-stack:flex-request:1",
                "internal",
                req2.clone(),
            )
            .to_string(),
            true,
        )
        .await;
        assert_eq!(status, 200, "{text}");
        let requests = get_json(d.addr, "/api/v1/flex/requests").await;
        let first = requests
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["message_id"] != "3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e60")
            .unwrap();
        assert_eq!(first["status"], "superseded");
        // The same revision again, in another event: a subordinate sequence.
        req2["market"]["message_id"] = json!("3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e61");
        let (status, text) = post_events(
            d.addr,
            &event(
                "req-3",
                "urn:open-utility-stack:flex-request:1",
                "internal",
                req2,
            )
            .to_string(),
            true,
        )
        .await;
        assert_eq!(status, 400, "{text}");
        assert!(text.contains("subordinate"), "{text}");
        let offers = get_json(d.addr, "/api/v1/flex/offers").await;
        let second = offers
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["request"] == "3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e60")
            .unwrap();
        assert!(
            second["split"]
                .as_array()
                .unwrap()
                .iter()
                .all(|s| s["asset"] != asset),
            "the erased unit is not offered"
        );
    }

    /// OPS-1: probes answer anyone; metrics need a token from afar and count by route template.
    #[tokio::test]
    async fn probes_are_open_and_metrics_count_by_route() {
        let (hook, _) = receiver().await;
        let d = start(&hook).await;
        let _ = get_json(d.addr, "/api/v1/flex/offers").await;
        let remote = |path: &str| {
            format!(
                "GET {path} HTTP/1.1\r\nHost: localhost\r\nX-Forwarded-For: 203.0.113.9\r\nConnection: close\r\n\r\n"
            )
        };
        for (path, status) in [("/livez", "200"), ("/readyz", "200"), ("/metrics", "401")] {
            let mut s = TcpStream::connect(d.addr).await.unwrap();
            s.write_all(remote(path).as_bytes()).await.unwrap();
            let mut out = Vec::new();
            let _ = s.read_to_end(&mut out).await;
            let text = String::from_utf8_lossy(&out);
            assert!(
                text.starts_with(&format!("HTTP/1.1 {status}")),
                "{path}: {text}"
            );
        }
        let (status, text) = request(d.addr, "GET", "/metrics", b"").await;
        assert_eq!(status, 200, "{text}");
        assert!(text.contains("flexpool_http_server_requests_total{method=\"GET\",route=\"/api/v1/flex/offers\",status=\"200\"}"), "{text}");
        assert!(text.contains("flexpool_http_server_request_duration_seconds_bucket{method=\"GET\",route=\"/api/v1/flex/offers\",le=\"+Inf\"}"), "{text}");
        assert!(text.contains("flexpool_outbox_deliveries"), "{text}");
    }

    /// 027-durable-outbox/SR-005: resend is a person's decision — no MCP tool; the list is read.
    #[test]
    fn resend_has_no_mcp_tool() {
        let doc = serde_json::to_value(flexpoold::openapi()).unwrap();
        let paths = &doc["paths"];
        assert!(
            paths["/api/v1/flex/deliveries/resend"]["post"]
                .get("x-mcp")
                .is_none()
        );
        assert_eq!(
            paths["/api/v1/flex/deliveries"]["get"]["x-mcp"],
            json!({"tool": "list_flex_deliveries", "level": "read"})
        );
    }

    /// 013-flex-market/SR-001: only a valid signature by a configured secret, made within
    /// the tolerance over exactly this body, proves the sender; a correct digest proves nothing.
    #[tokio::test]
    async fn a_signature_is_the_only_proof_of_origin() {
        let (hook, _got) = receiver().await;
        let d = start(&hook).await;
        let body = event(
            "req-sig",
            "urn:open-utility-stack:flex-request:1",
            "internal",
            flex_request(),
        )
        .to_string();
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let other = "whsec_QmFkU2VjcmV0Rm9yVGhpc1Rlc3RPbmx5MDA=";
        assert_eq!(
            post_raw(d.addr, &body, &sign(other, now, &body)).await.0,
            401,
            "unknown secret"
        );
        let grown = format!("{body} ");
        assert_eq!(
            post_raw(d.addr, &grown, &sign(SECRET, now, &body)).await.0,
            401,
            "a byte added after signing"
        );
        assert_eq!(
            post_raw(d.addr, &body, &sign(SECRET, now - 600, &body))
                .await
                .0,
            401,
            "a stale timestamp"
        );
        let mut settlement = event(
            "s-1/x",
            "urn:open-utility-stack:flex-settlement:1",
            "confidential",
            fixture("flex-settlement@1"),
        );
        settlement["data"]["settlement_digest"] =
            json!("sha256:d562cf9b2746a1e4ce52762045a20b46a865556708f0f0586f5c9972c22ae151");
        assert_eq!(
            post_events(d.addr, &settlement.to_string(), false).await.0,
            401,
            "a digest is no signature"
        );
        assert!(
            get_json(d.addr, "/api/v1/flex/requests")
                .await
                .as_array()
                .unwrap()
                .is_empty(),
            "nothing stored"
        );
        assert_eq!(
            post_events(d.addr, &body, true).await.0,
            200,
            "the configured secret, now"
        );
    }

    /// 013-flex-market/SR-008: an erased unit leaves an open draft at once: the draft is built
    /// again from the remaining batteries and the old one withdrawn.
    #[tokio::test]
    async fn an_erasure_rebuilds_an_open_draft() {
        let (hook, got) = receiver().await;
        let d = start(&hook).await;
        let body = event(
            "req-er",
            "urn:open-utility-stack:flex-request:1",
            "internal",
            flex_request(),
        )
        .to_string();
        assert_eq!(post_events(d.addr, &body, true).await.0, 200);
        let old = get_json(d.addr, "/api/v1/flex/offers").await[0].clone();
        let asset = old["split"][0]["asset"].as_str().unwrap().to_owned();
        let malo = demo()
            .assets()
            .find(|a| a.id.as_str() == asset)
            .unwrap()
            .malo
            .clone()
            .unwrap();
        let mut er = event(
            "er-draft",
            "urn:open-utility-stack:erasure:1",
            "confidential",
            json!({"profile": "erasure@1", "subject": {"kind": "party", "id": "p-9", "scheme": "esales"},
                "also_known_as": [{"kind": "metering-point", "id": malo}], "basis": "request", "erased_at": "2026-11-29T09:30:00Z"}),
        );
        er["dataregulation"] = json!("GDPR");
        er["datacategory"] = json!("standard");
        let (status, text) = post_events(d.addr, &er.to_string(), true).await;
        assert_eq!(status, 200, "{text}");
        let offers = get_json(d.addr, "/api/v1/flex/offers").await;
        let offers = offers.as_array().unwrap();
        let request = get_json(d.addr, "/api/v1/flex/requests").await[0].clone();
        // The other homes carry the same offer: its id covers the content, not the split.
        if request["offer"] != old["message_id"] {
            let withdrawn = offers
                .iter()
                .find(|o| o["message_id"] == old["message_id"])
                .unwrap();
            assert_eq!(withdrawn["status"], "withdrawn");
        }
        let new = offers
            .iter()
            .find(|o| o["message_id"] == request["offer"])
            .unwrap();
        assert_eq!(new["status"], "draft");
        assert!(
            new["split"]
                .as_array()
                .unwrap()
                .iter()
                .all(|s| s["asset"] != asset.as_str()),
            "{new}"
        );
        // 013-flex-market/SR-017: the unit waits for a person, so `pending` leaves at once.
        let end = Instant::now() + Duration::from_secs(5);
        let pending = loop {
            let found = got.lock().unwrap().iter().find_map(|(_, body)| {
                let e: Value = serde_json::from_str(body).ok()?;
                (e["data"]["outcome"] == "pending").then_some(e)
            });
            if let Some(e) = found {
                break e;
            }
            assert!(Instant::now() < end, "no pending confirmation");
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert_eq!(
            pending["dataschema"],
            "urn:open-utility-stack:erasure:1:confirmation"
        );
        assert!(pending["data"]["expected_by"].is_string(), "{pending}");
        assert!(
            pending["id"].as_str().unwrap().ends_with("/pending"),
            "{pending}"
        );
        assert_eq!(
            get_json(d.addr, "/api/v1/erasures").await[0]["confirmation"]["outcome"],
            "pending"
        );
    }

    /// 013-flex-market/SR-005 and SR-007: a remote caller without a token reads nothing of
    /// the market, the erasures or MCP, and cannot send an offer.
    #[tokio::test]
    async fn remote_callers_need_a_token() {
        let (hook, got) = receiver().await;
        let d = start(&hook).await;
        let body = event(
            "req-remote",
            "urn:open-utility-stack:flex-request:1",
            "internal",
            flex_request(),
        )
        .to_string();
        assert_eq!(post_events(d.addr, &body, true).await.0, 200);
        let id = get_json(d.addr, "/api/v1/flex/offers").await[0]["message_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let remote = |method: &str, path: String, body: &str| {
            format!(
                "{method} {path} HTTP/1.1\r\nHost: localhost\r\nX-Forwarded-For: 203.0.113.9\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
        };
        for raw in [
            remote("GET", "/api/v1/flex/offers".into(), ""),
            remote("GET", "/api/v1/erasures".into(), ""),
            remote(
                "POST",
                "/mcp".into(),
                r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
            ),
            remote("POST", format!("/api/v1/flex/offers/{id}/send"), "{}"),
            // 027-durable-outbox/SR-005: listing and resending need a token too.
            remote("GET", "/api/v1/flex/deliveries".into(), ""),
            remote(
                "POST",
                "/api/v1/flex/deliveries/resend".into(),
                r#"{"id":1}"#,
            ),
        ] {
            let mut s = TcpStream::connect(d.addr).await.unwrap();
            s.write_all(raw.as_bytes()).await.unwrap();
            let mut out = Vec::new();
            let _ = s.read_to_end(&mut out).await;
            let text = String::from_utf8_lossy(&out);
            assert!(text.starts_with("HTTP/1.1 401"), "{raw}: {text}");
        }
        assert_eq!(
            get_json(d.addr, "/api/v1/flex/offers").await[0]["status"],
            "draft"
        );
        assert!(got.lock().unwrap().is_empty(), "nothing was sent");
    }

    /// 013-flex-market/SR-009: a body over the limit is refused before it is read.
    #[tokio::test]
    async fn an_oversized_event_body_is_refused() {
        let (hook, _got) = receiver().await;
        let d = start(&hook).await;
        let body = format!("[{}]", "0,".repeat(1024 * 1024) + "0");
        let head = sign(
            SECRET,
            time::OffsetDateTime::now_utc().unix_timestamp(),
            &body,
        );
        let mut s = TcpStream::connect(d.addr).await.unwrap();
        // The daemon answers before the body is read and may close while it is still sent.
        let _ = s
            .write_all(
                format!(
                    "POST /api/v1/events HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/cloudevents+json\r\n{head}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            )
            .await;
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out).await;
        let text = String::from_utf8_lossy(&out);
        assert!(text.starts_with("HTTP/1.1 413"), "{text}");
        assert!(
            get_json(d.addr, "/api/v1/flex/requests")
                .await
                .as_array()
                .unwrap()
                .is_empty()
        );
    }

    /// A draft whose request expired cannot be sent.
    #[tokio::test]
    async fn an_expired_request_cannot_be_answered() {
        let (hook, _got) = receiver().await;
        let d = start(&hook).await;
        let mut r = flex_request();
        let soon = (time::OffsetDateTime::now_utc() + time::Duration::seconds(1))
            .replace_nanosecond(0)
            .unwrap()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
        r["expiration"] = json!(soon);
        let body = event(
            "req-exp",
            "urn:open-utility-stack:flex-request:1",
            "internal",
            r,
        )
        .to_string();
        assert_eq!(post_events(d.addr, &body, true).await.0, 200);
        let offers = get_json(d.addr, "/api/v1/flex/offers").await;
        let id = offers[0]["message_id"].as_str().unwrap().to_owned();
        tokio::time::sleep(Duration::from_millis(2100)).await;
        let requests = get_json(d.addr, "/api/v1/flex/requests").await;
        assert_eq!(requests[0]["status"], "expired");
        let (status, text) = request(
            d.addr,
            "POST",
            &format!("/api/v1/flex/offers/{id}/send"),
            b"",
        )
        .await;
        assert_eq!(status, 409, "{text}");
        assert!(text.contains("expired"), "{text}");
    }

    async fn mcp(addr: SocketAddr, message: &Value) -> (u16, String) {
        let body = message.to_string();
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(
            format!(
                "POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        )
        .await
        .unwrap();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out).await;
        let text = String::from_utf8_lossy(&out).into_owned();
        (
            text.split(' ')
                .nth(1)
                .and_then(|c| c.parse().ok())
                .unwrap_or(0),
            text,
        )
    }

    /// AUT-1: the MCP tools are exactly the declared read operations, and a call answers what
    /// the REST endpoint answers.
    /// 013-flex-market/SR-005: no tool sends, releases or halts; every tool reads.
    #[tokio::test]
    async fn mcp_serves_the_declared_read_tools_only() {
        let (hook, _) = receiver().await;
        let d = start(&hook).await;
        let (status, text) = mcp(d.addr, &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}}})).await;
        assert_eq!(status, 200, "{text}");
        let init = json_body(&text);
        assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(init["result"]["serverInfo"]["name"], "flexpoold");
        assert_eq!(
            mcp(
                d.addr,
                &json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
            )
            .await
            .0,
            202
        );

        let (_, text) = mcp(
            d.addr,
            &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        )
        .await;
        let list = json_body(&text);
        let tools = list["result"]["tools"].as_array().unwrap();
        assert!(tools.len() >= 10);
        assert!(
            tools
                .iter()
                .all(|t| t["annotations"]["readOnlyHint"] == true
                    && t["_meta"]["x-mcp"]["level"] == "read")
        );
        let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(
            names.contains(&"get_portfolio")
                && names.contains(&"list_flex_offers")
                && names.contains(&"list_erasures"),
            "{names:?}"
        );
        // 040-energybench/SR-004: the evidence is read; the bid stays the planner's, no propose tool.
        assert!(
            names.contains(&"get_forecast_board")
                && names.contains(&"get_plan_backtest")
                && names.contains(&"get_intraday_backtest"),
            "{names:?}"
        );
        // 048-pool-envelope/SR-003: the members check is read with the plan; nothing releases.
        assert!(names.contains(&"get_day_ahead_plan"), "{names:?}");
        assert!(!names.iter().any(|n| n.contains("send")
            || n.contains("release")
            || n.contains("halt")
            || n.contains("propose")
            || n.contains("submit")));

        let (_, text) = mcp(d.addr, &json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "get_portfolio", "arguments": {}}})).await;
        let call = json_body(&text);
        assert_eq!(call["result"]["isError"], false, "{call}");
        let (_, rest) = request(d.addr, "GET", "/api/v1/portfolio", b"").await;
        assert_eq!(
            call["result"]["structuredContent"],
            json_body(&rest),
            "the tool answers what REST answers"
        );
        let (_, text) = mcp(
            d.addr,
            &json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": {"name": "get_asset", "arguments": {"id": "bess-kiel-1"}}}),
        )
        .await;
        assert_eq!(
            json_body(&text)["result"]["structuredContent"]["asset"]["id"],
            "bess-kiel-1"
        );

        let (_, text) = mcp(d.addr, &json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "release_book", "arguments": {}}})).await;
        assert_eq!(
            json_body(&text)["error"]["code"],
            -32602,
            "an undeclared operation is no tool"
        );
        let (_, text) = mcp(d.addr, &json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {"name": "get_asset", "arguments": {"id": "x", "evil": 1}}})).await;
        assert_eq!(json_body(&text)["error"]["code"], -32602);
    }

    /// 027-durable-outbox: what the market sends survives a restart, exactly as recorded.
    mod outbox {
        use super::*;
        use std::sync::atomic::{AtomicU16, Ordering};

        /// A receiver answering `status` (shared, so a test can heal it); it keeps the bodies it
        /// accepted and counts every attempt.
        async fn switchable(status: u16) -> (String, Received, Arc<AtomicU16>, Arc<AtomicU16>) {
            let got: Received = Arc::default();
            let answer = Arc::new(AtomicU16::new(status));
            let attempts = Arc::new(AtomicU16::new(0));
            let (g, a, n) = (Arc::clone(&got), Arc::clone(&answer), Arc::clone(&attempts));
            let app = axum::Router::new().route(
                "/hook",
                post(move |headers: http::HeaderMap, body: String| {
                    let (g, a, n) = (Arc::clone(&g), Arc::clone(&a), Arc::clone(&n));
                    async move {
                        n.fetch_add(1, Ordering::SeqCst);
                        let code = a.load(Ordering::SeqCst);
                        if code < 300 {
                            g.lock().unwrap().push((headers, body));
                        }
                        http::StatusCode::from_u16(code).unwrap()
                    }
                }),
            );
            let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/hook?token=s3cr3t-token", l.local_addr().unwrap());
            tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
            (url, got, answer, attempts)
        }

        async fn request_json(addr: SocketAddr, path: &str, body: &str) -> (u16, String) {
            let mut s = TcpStream::connect(addr).await.unwrap();
            s.write_all(
                format!("POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                    .as_bytes(),
            )
            .await
            .unwrap();
            let mut out = Vec::new();
            let _ = s.read_to_end(&mut out).await;
            let text = String::from_utf8_lossy(&out).into_owned();
            (
                text.split(' ')
                    .nth(1)
                    .and_then(|c| c.parse().ok())
                    .unwrap_or(0),
                text,
            )
        }

        async fn stop(mut d: Daemon, worker: tokio::task::AbortHandle) {
            worker.abort();
            d.stop.take().unwrap().send(()).unwrap();
            let _ = (&mut d.done).await;
        }

        async fn until(what: &str, mut f: impl FnMut() -> bool) {
            let end = Instant::now() + Duration::from_secs(10);
            while !f() {
                assert!(Instant::now() < end, "timed out waiting for {what}");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }

        fn journal(dir: &std::path::Path) -> Vec<Value> {
            std::fs::read_to_string(dir.join("journal.jsonl"))
                .unwrap_or_default()
                .lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect()
        }

        fn of_kind(dir: &std::path::Path, kind: &str) -> Vec<Value> {
            journal(dir)
                .into_iter()
                .filter(|r| r["kind"] == kind)
                .collect()
        }

        fn spool(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
            std::fs::read_dir(dir.join("outbox"))
                .map(|d| d.flatten().map(|e| e.path()).collect())
                .unwrap_or_default()
        }

        fn sha(body: &str) -> String {
            use sha2::Digest as _;
            format!(
                "sha256:{}",
                sha2::Sha256::digest(body.as_bytes())
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()
            )
        }

        /// Posts a request (`message_id`, `revision`) and sends its draft; the offer id and status.
        async fn offer_and_send(
            addr: SocketAddr,
            event_id: &str,
            message_id: &str,
            revision: u64,
        ) -> (String, u16, String) {
            let mut r = flex_request();
            r["market"]["message_id"] = json!(message_id);
            r["revision"] = json!(revision);
            let ev = event(
                event_id,
                "urn:open-utility-stack:flex-request:1",
                "internal",
                r,
            );
            let (status, text) = post_events(addr, &ev.to_string(), true).await;
            assert_eq!(status, 200, "{text}");
            let offers = get_json(addr, "/api/v1/flex/offers").await;
            let id = offers
                .as_array()
                .unwrap()
                .iter()
                .find(|o| o["request"] == message_id)
                .unwrap()["message_id"]
                .as_str()
                .unwrap()
                .to_owned();
            let (status, text) =
                request(addr, "POST", &format!("/api/v1/flex/offers/{id}/send"), b"").await;
            (id, status, text)
        }

        /// 027-durable-outbox/SR-001, 027-durable-outbox/SR-003, 027-durable-outbox/SR-004: owed
        /// before a restart, delivered once after it with the recorded bytes; a spool file nothing
        /// owes is removed at start; the spool empties; the same offer cannot be sent again and a
        /// new D-Prognosis takes the next revision.
        #[tokio::test]
        async fn a_sent_offer_survives_a_restart() {
            let (hook, got, answer, attempts) = switchable(503).await;
            let dir = tempfile::tempdir().unwrap();
            let (d, w) = start_in(&hook, dir.path()).await;
            let message_id = flex_request()["market"]["message_id"]
                .as_str()
                .unwrap()
                .to_owned();
            let (offer, status, text) = offer_and_send(d.addr, "req-1", &message_id, 1).await;
            assert_eq!(status, 200, "{text}");
            until("both first attempts", || {
                attempts.load(Ordering::SeqCst) >= 2
            })
            .await;
            stop(d, w).await;

            let owed = of_kind(dir.path(), "owed");
            assert_eq!(owed.len(), 2, "prognosis and offer are owed");
            assert!(of_kind(dir.path(), "delivered").is_empty());
            assert_eq!(spool(dir.path()).len(), 2);

            let orphan = dir.path().join("outbox").join("orphan.json");
            std::fs::write(&orphan, "{}").unwrap();
            answer.store(204, Ordering::SeqCst);
            let (d, w) = start_in(&hook, dir.path()).await;
            assert!(
                !orphan.exists(),
                "a spool file nothing owes is removed at start"
            );
            until("both deliveries", || got.lock().unwrap().len() >= 2).await;
            until("both outcomes", || {
                of_kind(dir.path(), "delivered").len() == 2
            })
            .await;
            let bodies: Vec<String> = got.lock().unwrap().iter().map(|(_, b)| b.clone()).collect();
            for o in &owed {
                let body = bodies
                    .iter()
                    .find(|b| serde_json::from_str::<Value>(b).unwrap()["id"] == o["event"])
                    .expect("owed event delivered");
                assert_eq!(json!(sha(body)), o["digest"], "exactly the recorded bytes");
            }
            assert!(bodies.iter().any(|b| b.contains(&offer)));
            assert!(
                spool(dir.path()).is_empty(),
                "the spool empties once delivered"
            );
            let deliveries = get_json(d.addr, "/api/v1/flex/deliveries").await;
            assert!(
                deliveries
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|x| x["status"] == "delivered"),
                "{deliveries}"
            );
            // 028-umbrella-train US4: each delivery names whom it is for.
            assert!(
                deliveries
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|x| x["audience"] == "market" && x["operator"] == "dso.example"),
                "{deliveries}"
            );

            // The market forgot its draft; the same request drafts the same offer id again.
            let (again, status, text) = offer_and_send(d.addr, "req-1", &message_id, 1).await;
            assert_eq!(again, offer);
            assert_eq!(status, 409, "{text}");
            assert!(text.contains("already sent"), "{text}");
            // A revised request for the same point and day: its D-Prognosis is revision 2.
            let (_, status, text) =
                offer_and_send(d.addr, "req-2", "3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e60", 2).await;
            assert_eq!(status, 200, "{text}");
            until("the new prognosis", || got.lock().unwrap().len() >= 4).await;
            let prognosis = got
                .lock()
                .unwrap()
                .iter()
                .map(|(_, b)| serde_json::from_str::<Value>(b).unwrap())
                .rfind(|e| e["dataschema"] == "urn:open-utility-stack:flex-prognosis:1")
                .unwrap();
            assert_eq!(prognosis["data"]["revision"], 2);
            stop(d, w).await;
        }

        /// 027-durable-outbox/SR-002, 027-durable-outbox/SR-005: altered or removed spooled bytes
        /// are never sent; the failure is listed and resendable once the bytes match again; a
        /// delivered event is not resent.
        #[tokio::test]
        async fn altered_bytes_are_not_sent() {
            let (hook, got, answer, attempts) = switchable(503).await;
            let dir = tempfile::tempdir().unwrap();
            let (d, w) = start_in(&hook, dir.path()).await;
            let message_id = flex_request()["market"]["message_id"]
                .as_str()
                .unwrap()
                .to_owned();
            let (offer, status, text) = offer_and_send(d.addr, "req-1", &message_id, 1).await;
            assert_eq!(status, 200, "{text}");
            until("both first attempts", || {
                attempts.load(Ordering::SeqCst) >= 2
            })
            .await;
            stop(d, w).await;

            let offer_file = spool(dir.path())
                .into_iter()
                .find(|p| std::fs::read_to_string(p).unwrap().contains("flex-offer"))
                .unwrap();
            let original = std::fs::read_to_string(&offer_file).unwrap();
            std::fs::write(&offer_file, original.replace("\"power\":", "\"power\": ")).unwrap();
            let prognosis_file = spool(dir.path())
                .into_iter()
                .find(|p| p != &offer_file)
                .unwrap();
            std::fs::remove_file(&prognosis_file).unwrap();

            answer.store(200, Ordering::SeqCst);
            let (d, w) = start_in(&hook, dir.path()).await;
            until("both failures", || of_kind(dir.path(), "failed").len() == 2).await;
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert!(
                got.lock().unwrap().is_empty(),
                "nothing left: one altered, one removed"
            );
            assert!(
                of_kind(dir.path(), "failed")
                    .iter()
                    .any(|r| r["text"] == "the spooled bytes are missing"),
                "the removed file is named"
            );
            assert!(
                got.lock()
                    .unwrap()
                    .iter()
                    .all(|(_, b)| !b.contains(&format!("\"id\":\"{offer}\""))),
                "the altered offer never left"
            );
            assert!(
                of_kind(dir.path(), "failed")
                    .iter()
                    .any(|r| r["text"] == "the spooled bytes do not match the journal")
            );
            let list = get_json(d.addr, "/api/v1/flex/deliveries").await;
            let row = list
                .as_array()
                .unwrap()
                .iter()
                .find(|x| x["event_id"] == json!(offer))
                .unwrap()
                .clone();
            assert_eq!(row["status"], "failed");
            let resend = |id: &Value| json!({"id": id}).to_string();
            let (status, text) = request_json(
                d.addr,
                "/api/v1/flex/deliveries/resend",
                &resend(&row["id"]),
            )
            .await;
            assert_eq!(status, 409, "not as recorded: {text}");

            std::fs::write(&offer_file, &original).unwrap();
            let (status, text) = request_json(
                d.addr,
                "/api/v1/flex/deliveries/resend",
                &resend(&row["id"]),
            )
            .await;
            assert_eq!(status, 200, "{text}");
            until("the resent offer", || {
                got.lock()
                    .unwrap()
                    .iter()
                    .any(|(_, b)| b.contains(&format!("\"id\":\"{offer}\"")))
            })
            .await;
            until("the delivered offer", || {
                of_kind(dir.path(), "delivered").len() == 1
            })
            .await;
            let list = get_json(d.addr, "/api/v1/flex/deliveries").await;
            let delivered = list
                .as_array()
                .unwrap()
                .iter()
                .find(|x| x["event_id"] == json!(offer) && x["status"] == "delivered")
                .unwrap();
            let (status, _) = request_json(
                d.addr,
                "/api/v1/flex/deliveries/resend",
                &resend(&delivered["id"]),
            )
            .await;
            assert_eq!(status, 409, "it arrived");
            stop(d, w).await;
        }

        /// 027-durable-outbox/SR-003: an erasure confirmation arrives and afterwards neither the journal nor the
        /// spool names the person; no receiver URL or its token is journaled.
        #[tokio::test]
        async fn an_erasure_confirmation_leaves_no_trace() {
            let (hook, got, _, _) = switchable(200).await;
            let dir = tempfile::tempdir().unwrap();
            let (d, w) = start_in(&hook, dir.path()).await;
            let erasure = json!({"profile": "erasure@1", "subject": {"kind": "party", "id": "p-secret-ref-42", "scheme": "esales"},
                "also_known_as": [{"kind": "unit", "id": "unit-never-held"}], "basis": "request", "erased_at": "2026-11-29T09:30:00Z"});
            let mut er = event(
                "er-42",
                "urn:open-utility-stack:erasure:1",
                "confidential",
                erasure,
            );
            er["dataregulation"] = json!("GDPR");
            er["datacategory"] = json!("standard");
            let (status, text) = post_events(d.addr, &er.to_string(), true).await;
            assert_eq!(status, 200, "{text}");
            until("the confirmation", || !got.lock().unwrap().is_empty()).await;
            assert!(
                got.lock().unwrap()[0].1.contains("p-secret-ref-42"),
                "the receiver gets it"
            );
            until("its outcome", || {
                !of_kind(dir.path(), "delivered").is_empty()
            })
            .await;
            let text = std::fs::read_to_string(dir.path().join("journal.jsonl")).unwrap();
            for secret in ["p-secret-ref-42", "s3cr3t-token", "127.0.0.1", "/hook"] {
                assert!(!text.contains(secret), "the journal holds {secret}");
            }
            assert!(spool(dir.path()).is_empty());
            stop(d, w).await;
        }

        /// 027-durable-outbox/SR-001: outside scenario mode, webhooks without a journal file refuse
        /// the start.
        #[test]
        fn webhooks_need_a_journal() {
            let secret = format!("dso.example={SECRET}");
            let env = [
                (
                    "FLEXPOOL_FLEX_MARKETS",
                    "dso.example=https://dso.example/hook",
                ),
                ("FLEXPOOL_FLEX_MARKET_SECRETS", secret.as_str()),
            ]
            .map(|(k, v)| (k.to_owned(), v.to_owned()));
            let resolved =
                flexpool_service::config::resolve(&flexpoold::schema(), None, env).unwrap();
            let portfolio = demo();
            let telemetry =
                flexpoold::telemetry::Telemetry::for_parts(Arc::clone(&portfolio), None);
            let alarms =
                flexpoold::alarms::Alarms::open(Arc::clone(&telemetry), None, None).unwrap();
            let err = flexpoold::market_parts(
                &resolved,
                &portfolio,
                Some(telemetry),
                Some(alarms),
                false,
            )
            .err()
            .unwrap();
            assert!(
                err.contains("flex.markets") && err.contains("journal.path"),
                "{err}"
            );
        }

        /// 027-durable-outbox/SR-006, FR-012: a durable pager refuses when 1,000 wait and drops
        /// nothing; the alarm pager still drops the oldest.
        #[test]
        fn a_full_outbox_refuses_and_pages_still_drop() {
            let cfg = |durable| flexpoold::pager::PagerConfig {
                receivers: flexpoold::pager::Receiver::each(
                    &["https://dso.example/hook".into()],
                    SECRET,
                    &flexpoold::pager::Audience::market("dso.example"),
                ),
                max_priority: 3,
                desk_url: None,
                sandbox: false,
                source: "https://estate.example/tenants/swm/flexpool".into(),
                durable,
            };
            let durable = flexpoold::pager::Pager::new(cfg(true)).unwrap();
            let key = durable.receivers();
            for i in 0..flexpoold::pager::MAX_PENDING {
                let e = json!({"id": format!("e{i}"), "type": "t", "subject": "s"});
                durable
                    .queue_recorded(&e, &e.to_string(), &key, Default::default())
                    .unwrap();
            }
            let e = json!({"id": "one-too-many", "type": "t", "subject": "s"});
            assert!(
                durable
                    .queue_recorded(&e, &e.to_string(), &key, Default::default())
                    .is_err()
            );
            let all = durable.deliveries();
            assert_eq!(all.len(), flexpoold::pager::MAX_PENDING);
            assert!(
                all.iter()
                    .all(|d| d.status == flexpoold::pager::Status::Pending)
            );

            let pages = flexpoold::pager::Pager::new(cfg(false)).unwrap();
            for i in 0..=flexpoold::pager::MAX_PENDING {
                pages.enqueue(
                    &json!({"id": format!("p{i}"), "type": "t", "subject": "s"}),
                    None,
                );
            }
            assert!(
                pages
                    .deliveries()
                    .iter()
                    .any(|d| d.status == flexpoold::pager::Status::Dropped && d.event_id == "p0")
            );
        }
        /// 028-umbrella-train/SR-001: an offer for an operator without a configured market is refused before
        /// anything is recorded; the offer stays a draft and nothing leaves.
        #[tokio::test]
        async fn sr_001_an_offer_without_its_operators_market_is_refused() {
            let (hook, got) = receiver().await;
            let dir = tempfile::tempdir().unwrap();
            let (d, w) = start_for(&hook, dir.path(), "other.example").await;
            let req = event(
                "req-r",
                "urn:open-utility-stack:flex-request:1",
                "internal",
                flex_request(),
            );
            assert_eq!(post_events(d.addr, &req.to_string(), true).await.0, 200);
            let offers = get_json(d.addr, "/api/v1/flex/offers").await;
            let id = offers[0]["message_id"].as_str().unwrap().to_owned();
            // The desk knows before anyone clicks (028-umbrella-train US4).
            assert_eq!(offers[0]["recipient"], "dso.example");
            assert_eq!(offers[0]["market_configured"], false);
            let (status, text) = request(
                d.addr,
                "POST",
                &format!("/api/v1/flex/offers/{id}/send"),
                b"",
            )
            .await;
            assert_eq!(status, 409, "{text}");
            assert!(
                text.contains("dso.example") && text.contains("flex.markets"),
                "{text}"
            );
            assert_eq!(
                get_json(d.addr, "/api/v1/flex/offers").await[0]["status"],
                "draft"
            );
            assert!(of_kind(dir.path(), "owed").is_empty(), "nothing recorded");
            assert!(spool(dir.path()).is_empty(), "nothing spooled");
            tokio::time::sleep(Duration::from_millis(200)).await;
            assert!(got.lock().unwrap().is_empty(), "nothing left");
            stop(d, w).await;
        }

        /// 028-umbrella-train/SR-001, 028-umbrella-train/SR-002: each grid operator's market gets only its own events, signed with
        /// the secret that operator issued; an erasure confirmation reaches only its receiver.
        #[tokio::test]
        async fn sr_001_002_each_receiver_gets_only_its_events_under_its_own_secret() {
            const SECRET_B: &str = "whsec_QmFkU2VjcmV0Rm9yVGhpc1Rlc3RPbmx5MDA=";
            let (a, got_a) = receiver().await;
            let (b, got_b) = receiver().await;
            let (e, got_e) = receiver().await;
            let dir = tempfile::tempdir().unwrap();
            let portfolio = demo();
            let telemetry =
                flexpoold::telemetry::Telemetry::for_parts(Arc::clone(&portfolio), None);
            let alarms = flexpoold::alarms::Alarms::open(
                telemetry,
                Some(&dir.path().join("journal.jsonl")),
                None,
            )
            .unwrap();
            use flexpoold::pager::{Audience, Receiver};
            let receivers = vec![
                Receiver {
                    url: a.clone(),
                    secret: SECRET.into(),
                    audience: Audience::market("dso-a.example"),
                },
                Receiver {
                    url: b.clone(),
                    secret: SECRET_B.into(),
                    audience: Audience::market("dso-b.example"),
                },
                Receiver {
                    url: e.clone(),
                    secret: SECRET.into(),
                    audience: Audience::Erasure,
                },
            ];
            let pager = flexpoold::pager::Pager::new(flexpoold::pager::PagerConfig {
                receivers,
                max_priority: 3,
                desk_url: None,
                sandbox: false,
                source: "https://estate.example/tenants/swm/flexpool".into(),
                durable: true,
            })
            .unwrap();
            let outbox = flexpoold::outbox::Outbox::new(Arc::clone(&pager), alarms);
            let worker = tokio::spawn(Arc::clone(&pager).run());
            let offer =
                json!({"id": "offer-a", "type": "de.flexpool.flex.offer.sent", "subject": "cp"});
            // UFTP domains are compared without case.
            outbox
                .emit(&offer, &Audience::market("DSO-A.example"), None)
                .unwrap();
            let confirmation =
                json!({"id": "erasure-1", "type": "de.flexpool.erasure.confirmed", "subject": "s"});
            outbox
                .emit(&confirmation, &Audience::Erasure, None)
                .unwrap();
            until("both deliveries", || {
                got_a.lock().unwrap().len() == 1 && got_e.lock().unwrap().len() == 1
            })
            .await;
            tokio::time::sleep(Duration::from_millis(200)).await;
            assert!(
                got_b.lock().unwrap().is_empty(),
                "dso-b never sees dso-a's offer"
            );
            assert_eq!(
                got_a.lock().unwrap().len(),
                1,
                "the erasure confirmation is not dso-a's"
            );
            let (headers, body) = got_a.lock().unwrap()[0].clone();
            assert!(
                standardwebhooks::Webhook::new(SECRET)
                    .unwrap()
                    .verify(body.as_bytes(), &headers)
                    .is_ok()
            );
            assert!(
                standardwebhooks::Webhook::new(SECRET_B)
                    .unwrap()
                    .verify(body.as_bytes(), &headers)
                    .is_err()
            );
            let owed = of_kind(dir.path(), "owed");
            let key_a = flexpoold::pager::receiver_key(&a);
            assert_eq!(owed[0]["receivers"], json!([key_a]), "owed to dso-a only");
            // An operator without a market: refused before anything is recorded.
            assert_eq!(
                outbox.emit(
                    &json!({"id": "offer-c", "type": "t", "subject": "cp"}),
                    &Audience::market("dso-c.example"),
                    None
                ),
                Err(flexpoold::outbox::Refused::NoReceiver(Audience::market(
                    "dso-c.example"
                )))
            );
            assert_eq!(of_kind(dir.path(), "owed").len(), 2);
            worker.abort();
        }

        /// 028-umbrella-train/SR-002, 028-umbrella-train/SR-005: one secret on two markets, a market without a secret and the
        /// removed keys are refused.
        #[test]
        fn sr_002_005_market_configuration_is_checked() {
            let check = |pairs: &[(&str, &str)]| -> Vec<String> {
                let env = pairs
                    .iter()
                    .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()));
                match flexpool_service::config::resolve(&flexpoold::schema(), None, env) {
                    Err(p) => p.iter().map(ToString::to_string).collect(),
                    Ok(r) => flexpoold::cross_check(&r)
                        .iter()
                        .map(ToString::to_string)
                        .collect(),
                }
            };
            let shared = format!("a.example={SECRET},b.example={SECRET}");
            let problems = check(&[
                (
                    "FLEXPOOL_FLEX_MARKETS",
                    "a.example=https://a.example/e,b.example=https://b.example/e",
                ),
                ("FLEXPOOL_FLEX_MARKET_SECRETS", &shared),
            ]);
            assert!(
                problems
                    .iter()
                    .any(|p| p.contains("flex.market_secrets") && p.contains("shares its secret")),
                "{problems:?}"
            );
            assert!(
                problems.iter().all(|p| !p.contains("MfKQ9r8G")),
                "no secret echoed: {problems:?}"
            );
            let problems = check(&[("FLEXPOOL_FLEX_MARKETS", "a.example=https://a.example/e")]);
            assert!(
                problems
                    .iter()
                    .any(|p| p.contains("no secret for a.example")),
                "{problems:?}"
            );
            let problems = check(&[("FLEXPOOL_FLEX_MARKETS", "https://a.example/e")]);
            assert!(
                problems.iter().any(|p| p.contains("not domain=URL")),
                "{problems:?}"
            );
            let problems = check(&[("FLEXPOOL_EVENTS_WEBHOOKS", "x")]);
            assert!(
                problems.iter().any(|p| p.contains("unknown setting")),
                "{problems:?}"
            );
        }

        fn outbox_over(
            dir: &std::path::Path,
        ) -> (Arc<flexpoold::outbox::Outbox>, Arc<flexpoold::pager::Pager>) {
            let portfolio = demo();
            let telemetry =
                flexpoold::telemetry::Telemetry::for_parts(Arc::clone(&portfolio), None);
            let alarms =
                flexpoold::alarms::Alarms::open(telemetry, Some(&dir.join("journal.jsonl")), None)
                    .unwrap();
            let pager = flexpoold::pager::Pager::new(flexpoold::pager::PagerConfig {
                receivers: flexpoold::pager::Receiver::each(
                    &["https://dso.example/hook".into()],
                    SECRET,
                    &flexpoold::pager::Audience::market("dso.example"),
                ),
                max_priority: 3,
                desk_url: None,
                sandbox: false,
                source: "https://estate.example/tenants/swm/flexpool".into(),
                durable: true,
            })
            .unwrap();
            (
                flexpoold::outbox::Outbox::new(Arc::clone(&pager), alarms),
                pager,
            )
        }

        /// 027-durable-outbox/SR-006: with 1,000 waiting, an event is refused before anything is
        /// recorded, and every waiting delivery stays.
        #[test]
        fn a_full_outbox_records_nothing() {
            let dir = tempfile::tempdir().unwrap();
            let (outbox, pager) = outbox_over(dir.path());
            let key = pager.receivers();
            for i in 0..flexpoold::pager::MAX_PENDING {
                let e = json!({"id": format!("e{i}"), "type": "t", "subject": "s"});
                pager
                    .queue_recorded(&e, &e.to_string(), &key, Default::default())
                    .unwrap();
            }
            let offer =
                json!({"id": "offer-x", "type": "de.flexpool.flex.offer.sent", "subject": "cp"});
            assert_eq!(
                outbox.emit(
                    &offer,
                    &flexpoold::pager::Audience::market("dso.example"),
                    None
                ),
                Err(flexpoold::outbox::Refused::Full)
            );
            assert!(of_kind(dir.path(), "owed").is_empty(), "nothing recorded");
            assert!(spool(dir.path()).is_empty(), "nothing spooled");
            assert_eq!(pager.deliveries().len(), flexpoold::pager::MAX_PENDING);
        }

        /// 027-durable-outbox/SR-001: storage that cannot be written refuses the send; the offer
        /// stays a draft and nothing leaves.
        #[tokio::test]
        async fn unwritable_storage_keeps_the_draft() {
            let (hook, got, _, attempts) = switchable(200).await;
            let dir = tempfile::tempdir().unwrap();
            // The spool's place is taken by a file: it cannot become a directory.
            std::fs::write(dir.path().join("outbox"), "not a directory").unwrap();
            let (d, w) = start_in(&hook, dir.path()).await;
            let message_id = flex_request()["market"]["message_id"]
                .as_str()
                .unwrap()
                .to_owned();
            let (_, status, text) = offer_and_send(d.addr, "req-1", &message_id, 1).await;
            assert_eq!(status, 503, "{text}");
            assert!(text.contains("could not be recorded"), "{text}");
            let offers = get_json(d.addr, "/api/v1/flex/offers").await;
            assert_eq!(offers[0]["status"], "draft");
            assert!(of_kind(dir.path(), "owed").is_empty());
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert_eq!(attempts.load(Ordering::SeqCst), 0, "nothing left");
            assert!(got.lock().unwrap().is_empty());
            stop(d, w).await;
        }
        /// 027-durable-outbox (edge case): what is owed to a receiver no longer configured waits,
        /// listed as pending with the reason, and goes nowhere else.
        #[tokio::test]
        async fn a_removed_receiver_keeps_its_events_waiting() {
            let (first, _, _, attempts) = switchable(503).await;
            let dir = tempfile::tempdir().unwrap();
            let (d, w) = start_in(&first, dir.path()).await;
            let message_id = flex_request()["market"]["message_id"]
                .as_str()
                .unwrap()
                .to_owned();
            let (_, status, text) = offer_and_send(d.addr, "req-1", &message_id, 1).await;
            assert_eq!(status, 200, "{text}");
            until("both first attempts", || {
                attempts.load(Ordering::SeqCst) >= 2
            })
            .await;
            stop(d, w).await;

            let (other, got, _, _) = switchable(200).await;
            let (d, w) = start_in(&other, dir.path()).await;
            let list = get_json(d.addr, "/api/v1/flex/deliveries").await;
            let rows = list.as_array().unwrap();
            assert_eq!(rows.len(), 2, "{list}");
            assert!(
                rows.iter().all(|r| r["status"] == "pending"
                    && r["last_error"]
                        .as_str()
                        .unwrap()
                        .contains("no longer configured")),
                "{list}"
            );
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert!(
                got.lock().unwrap().is_empty(),
                "nothing goes to another receiver"
            );
            stop(d, w).await;
        }
    }
}

/// 013-flex-market US3: the demo's grid operator plays the whole loop on the test clock,
/// through the signed inbound path, in the real daemon.
mod sandbox_dso {
    use super::*;
    use serde_json::Value;

    const DEMO: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/portfolios/demo"
    );
    const SCENARIO: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/scenarios/demo.toml"
    );

    struct Daemon(std::process::Child, SocketAddr);
    impl Drop for Daemon {
        fn drop(&mut self) {
            let _ = self.0.kill();
        }
    }

    async fn daemon() -> Daemon {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let addr: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
        let child = std::process::Command::new(env!("CARGO_BIN_EXE_flexpoold"))
            .env("FLEXPOOL_HTTP_LISTEN", addr.to_string())
            .env("FLEXPOOL_SANDBOX_SCENARIO", SCENARIO)
            .env("FLEXPOOL_PORTFOLIO_DIR", DEMO)
            .env("FLEXPOOL_LOG_LEVEL", "warn")
            .env_remove("FLEXPOOL_CONFIG")
            .spawn()
            .unwrap();
        let d = Daemon(child, addr);
        for _ in 0..100 {
            if TcpStream::connect(addr).await.is_ok()
                && request(addr, "GET", "/healthz", b"").await.0 == 200
            {
                return d;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("flexpoold did not start");
    }

    async fn get(addr: SocketAddr, path: &str) -> Value {
        let (status, text) = request(addr, "GET", path, b"").await;
        assert_eq!(status, 200, "{path}: {text}");
        json_body(&text)
    }

    /// Waits up to 8 s (the loop runs every 2 s) for `path` to list something.
    async fn first(addr: SocketAddr, path: &str) -> Value {
        for _ in 0..80 {
            let v = get(addr, path).await;
            if let Some(x) = v.as_array().and_then(|a| a.first()) {
                return x.clone();
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("{path} stayed empty");
    }

    async fn advance(addr: SocketAddr, to: &str) {
        let body = format!(r#"{{"to":"{to}"}}"#);
        let (status, text) = request_json(addr, "/api/v1/sandbox/clock/advance", &body).await;
        assert_eq!(status, 200, "{text}");
    }

    async fn request_json(addr: SocketAddr, path: &str, body: &str) -> (u16, String) {
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(
            format!("POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                .as_bytes(),
        )
        .await
        .unwrap();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out).await;
        let text = String::from_utf8_lossy(&out).into_owned();
        (
            text.split(' ')
                .nth(1)
                .and_then(|c| c.parse().ok())
                .unwrap_or(0),
            text,
        )
    }

    #[tokio::test]
    async fn request_offer_order_and_a_disputed_settlement() {
        let d = daemon().await;
        assert!(
            get(d.1, "/api/v1/flex/requests")
                .await
                .as_array()
                .unwrap()
                .is_empty()
        );
        advance(d.1, "2025-10-01T16:00:00+02:00").await;
        let req = first(d.1, "/api/v1/flex/requests").await;
        assert_eq!(req["sender"], "dso.sandbox.example");
        assert_eq!(req["status"], "open");
        let offer = first(d.1, "/api/v1/flex/offers").await;
        assert_eq!(offer["status"], "draft");
        let power = offer["document"]["options"][0]["isps"][0]["power"]
            .as_i64()
            .unwrap();
        assert!(
            (-600_000..=-200_000).contains(&power),
            "inside the band: {power}"
        );
        assert!(
            offer["share"].as_i64().unwrap() < 64,
            "the homes hold too little for 600 kW"
        );

        let id = offer["message_id"].as_str().unwrap();
        let (status, text) =
            request(d.1, "POST", &format!("/api/v1/flex/offers/{id}/send"), b"").await;
        assert_eq!(status, 200, "{text}");
        let order = first(d.1, "/api/v1/flex/orders").await;
        assert_eq!(order["flex_offer"], id);

        advance(d.1, "2025-10-02T20:15:00+02:00").await;
        let s = first(d.1, "/api/v1/flex/settlements").await;
        assert_eq!(s["verdict"]["verdict"], "disputed", "{s}");
        assert_eq!(
            (s["verdict"]["isp"].as_u64(), s["verdict"]["field"].as_str()),
            (Some(72), Some("power_deficiency")),
            "{s}"
        );
    }
}

/// 032-pq-evidence: rehearsals of the PQ operating test on the sandbox, their evidence and record.
mod pq_api {
    use super::*;
    use flexpool_service::auth::{AuthConfig, hash_hex, parse_hashes, parse_networks};
    use flexpool_service::config::{SERVICE_SCHEMA, ServiceConfig, resolve};
    use sha2::{Digest, Sha256};

    const SCENARIO: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/scenarios/demo.toml"
    );
    const PORTFOLIO: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/portfolios/demo"
    );

    fn proxied() -> AuthConfig {
        AuthConfig {
            trusted: parse_networks("127.0.0.1/32").unwrap(),
            proxy_user_header: Some(http::HeaderName::from_static("x-forwarded-user")),
            ..Default::default()
        }
    }

    /// A daemon over the demo portfolio: with `scenario` the sandbox, without it live telemetry.
    async fn start(auth: AuthConfig, scenario: Option<&std::path::Path>) -> Daemon {
        start_with_journal(auth, scenario).await.0
    }

    /// [`start`] with the journal it writes to.
    async fn start_with_journal(
        auth: AuthConfig,
        scenario: Option<&std::path::Path>,
    ) -> (Daemon, std::sync::Arc<flexpoold::alarms::Alarms>) {
        let mut config =
            ServiceConfig::from_resolved(&resolve(SERVICE_SCHEMA, None, Vec::new()).unwrap());
        config.auth = std::sync::Arc::new(auth);
        let dir = std::path::Path::new(PORTFOLIO);
        let portfolio = std::sync::Arc::new(
            flexpool_portfolio::parse(
                &std::fs::read_to_string(dir.join("portfolio.toml")).unwrap(),
                &std::fs::read_to_string(dir.join("assets.csv")).unwrap(),
            )
            .unwrap(),
        );
        let sandbox = scenario
            .map(|s| flexpoold::sandbox::Sandbox::new(flexpoold::sandbox::load(s).unwrap()));
        let telemetry = flexpoold::telemetry::Telemetry::for_parts(
            std::sync::Arc::clone(&portfolio),
            sandbox.clone(),
        );
        let alarms =
            flexpoold::alarms::Alarms::open(std::sync::Arc::clone(&telemetry), None, None).unwrap();
        let app = flexpoold::router(
            &config,
            flexpoold::Parts {
                sandbox,
                portfolio: Some(portfolio),
                telemetry: Some(telemetry),
                alarms: Some(std::sync::Arc::clone(&alarms)),
                ..Default::default()
            },
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = oneshot::channel();
        let done = tokio::spawn(serve(listener, app, Limits::default(), async {
            let _ = rx.await;
        }));
        (
            Daemon {
                addr,
                stop: Some(tx),
                done,
            },
            alarms,
        )
    }

    async fn demo() -> Daemon {
        start(proxied(), Some(std::path::Path::new(SCENARIO))).await
    }

    async fn send(
        addr: SocketAddr,
        method: &str,
        path: &str,
        body: Option<&str>,
        headers: &[(&str, &str)],
    ) -> (u16, String) {
        let mut s = TcpStream::connect(addr).await.unwrap();
        let mut extra: String = headers
            .iter()
            .map(|(k, v)| format!("{k}: {v}\r\n"))
            .collect();
        if let Some(b) = body {
            extra.push_str(&format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                b.len()
            ));
        }
        s.write_all(
            format!(
                "{method} {path} HTTP/1.1\r\nHost: localhost\r\n{extra}Connection: close\r\n\r\n{}",
                body.unwrap_or("")
            )
            .as_bytes(),
        )
        .await
        .unwrap();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out).await;
        let text = String::from_utf8_lossy(&out).into_owned();
        (
            text.split(' ')
                .nth(1)
                .and_then(|c| c.parse().ok())
                .unwrap_or(0),
            text,
        )
    }

    async fn rehearse(addr: SocketAddr, body: &str) -> (u16, String) {
        send(
            addr,
            "POST",
            "/api/v1/pq/rehearsals",
            Some(body),
            &[("X-Forwarded-User", "alice")],
        )
        .await
    }

    fn body(text: &str) -> &str {
        text.split_once("\r\n\r\n").map_or("", |(_, b)| b)
    }

    /// 032-pq-evidence/SR-002, SR-004, US1: the demo's reserve group passes FCR and aFRR at what
    /// it may market; the live telemetry is the same before and after; nothing is per asset.
    #[tokio::test]
    async fn pq_sr_002_the_demo_group_passes_and_the_live_telemetry_is_untouched() {
        let d = demo().await;
        let (_, groups) = send(d.addr, "GET", "/api/v1/pq/groups", None, &[]).await;
        let groups = json_body(&groups);
        let nord = &groups["groups"][0];
        assert_eq!(nord["id"], "nord-rg1");
        assert_eq!(
            (nord["fcr_max_mw"].as_f64(), nord["afrr_max_mw"].as_f64()),
            (Some(36.0), Some(45.0))
        );
        // The demo's groups are prequalified for FCR (no `products`: both), so 36 MW applies.
        let k = &groups["kritis"];
        assert_eq!(
            (k["threshold_mw"].as_f64(), k["threshold_fcr_mw"].as_f64()),
            (Some(104.0), Some(36.0))
        );
        assert_eq!(k["fcr_prequalified"], true);
        assert_eq!(k["in_scope"], true, "{k}");
        assert!(
            k["clause"]
                .as_str()
                .unwrap()
                .contains("Primärregelleistung")
        );
        let (_, before) = send(d.addr, "GET", "/api/v1/telemetry", None, &[]).await;
        for (product, mw) in [("fcr", 36), ("afrr", 45)] {
            // SC-004: the rehearsal answers within two seconds.
            let asked = std::time::Instant::now();
            let (s, text) = rehearse(
                d.addr,
                &format!(r#"{{"group":"nord-rg1","product":"{product}","mw":{mw}}}"#),
            )
            .await;
            assert_eq!(s, 201, "{text}");
            assert!(
                asked.elapsed() < std::time::Duration::from_secs(2),
                "{:?}",
                asked.elapsed()
            );
            let v = json_body(&text);
            assert_eq!(v["passed"], true, "{product}: {}", v["failure"]);
            assert_eq!(v["by"], "alice");
            for dir in v["directions"].as_array().unwrap() {
                let proved = dir["mw"].as_f64().unwrap();
                assert!(
                    proved >= f64::from(mw) * 0.99 && proved <= f64::from(mw) * 1.01,
                    "{proved}"
                );
                assert_eq!(dir["phases"].as_array().unwrap().len(), 5);
            }
            assert_eq!(v["series"]["actual_mw"].as_array().unwrap().len(), 8_100);
            assert!(
                v["storage"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|c| c["passed"] == true)
            );
            // Per technical unit, never per asset (G7).
            assert_eq!(v["units"], serde_json::json!(["bess-hamburg", "bess-kiel"]));
            for asset in ["bess-hamburg-1", "bess-hamburg-2", "bess-kiel-1"] {
                assert!(!text.contains(asset), "{asset} leaked");
            }
        }
        let (_, after) = send(d.addr, "GET", "/api/v1/telemetry", None, &[]).await;
        assert_eq!(body(&before), body(&after));
    }

    /// 032-pq-evidence/SR-002: without the sandbox a rehearsal is refused, naming it.
    #[tokio::test]
    async fn pq_sr_002_refused_outside_the_sandbox() {
        let d = start(proxied(), None).await;
        let (s, text) = rehearse(d.addr, r#"{"group":"nord-rg1","product":"fcr","mw":10}"#).await;
        assert_eq!(s, 409, "{text}");
        assert!(text.contains("needs the sandbox"), "{text}");
        let (_, list) = send(d.addr, "GET", "/api/v1/pq/rehearsals", None, &[]).await;
        assert_eq!(json_body(&list)["rehearsals"], serde_json::json!([]));
    }

    /// 032-pq-evidence, US1: bad input is refused; the scenario's trip of BESS Kiel makes the
    /// rehearsal fail, saying the positive direction proved less than claimed.
    #[tokio::test]
    async fn pq_us1_bad_input_is_refused_and_a_trip_fails_the_rehearsal() {
        let d = demo().await;
        for (body, status) in [
            (r#"{"group":"nowhere","product":"fcr","mw":10}"#, 404),
            (r#"{"group":"nord-rg1","product":"mfrr","mw":10}"#, 400),
            (r#"{"group":"nord-rg1","product":"fcr","mw":0}"#, 400),
            (r#"{"group":"nord-rg1","product":"fcr","mw":1.0005}"#, 400),
            (r#"{"group":"nord-rg1","product":"afrr","mw":46}"#, 400),
            (
                r#"{"group":"nord-rg1","product":"fcr","mw":10,"start":"tomorrow"}"#,
                400,
            ),
        ] {
            let (s, text) = rehearse(d.addr, body).await;
            assert_eq!(s, status, "{body}: {text}");
        }
        // BESS Kiel trips 18:45–19:30 on 2 October (examples/scenarios/demo.toml).
        let (s, text) = rehearse(
            d.addr,
            r#"{"group":"nord-rg1","product":"afrr","mw":45,"start":"2025-10-02T18:30:00+02:00"}"#,
        )
        .await;
        assert_eq!(s, 201, "{text}");
        let v = json_body(&text);
        assert_eq!(v["passed"], false);
        assert_eq!(v["failure"]["check"], "claimed-power", "{}", v["failure"]);
        assert_eq!(v["failure"]["direction"], "positive");
        assert!(v["pos_mw"].as_f64().unwrap() < 31.0, "{}", v["pos_mw"]);
        // Too much FCR for the rated power fails the storage check (eq. 3.9).
        let (_, text) = rehearse(d.addr, r#"{"group":"nord-rg1","product":"fcr","mw":40}"#).await;
        let v = json_body(&text);
        assert_eq!(v["failure"]["check"], "fcr-power", "{}", v["failure"]);
        assert_eq!(v["failure"]["limit"], 50.0);
    }

    /// 032-pq-evidence/SR-001: starting needs authentication and has no tool; reading is a tool.
    #[tokio::test]
    async fn pq_sr_001_authenticated_with_a_read_tool_only() {
        const TOKEN: &str = "2f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0";
        let d = start(
            AuthConfig {
                token_hashes: parse_hashes(&hash_hex(TOKEN)).unwrap(),
                ..Default::default()
            },
            Some(std::path::Path::new(SCENARIO)),
        )
        .await;
        let body = r#"{"group":"nord-rg1","product":"fcr","mw":10}"#;
        let (s, _) = send(d.addr, "POST", "/api/v1/pq/rehearsals", Some(body), &[]).await;
        assert_eq!(s, 401);
        let bearer = format!("Bearer {TOKEN}");
        let (s, _) = send(
            d.addr,
            "POST",
            "/api/v1/pq/rehearsals",
            Some(body),
            &[("Authorization", &bearer)],
        )
        .await;
        assert_eq!(s, 201);
        let (_, text) = send(
            d.addr,
            "GET",
            "/api/v1/openapi.json",
            None,
            &[("Authorization", &bearer)],
        )
        .await;
        let doc = json_body(&text);
        assert!(
            doc["paths"]["/api/v1/pq/rehearsals"]["post"]
                .get("x-mcp")
                .is_none()
        );
        let tools = flexpoold::mcp::tools(&doc);
        let pq: Vec<_> = tools.iter().filter(|t| t.path.contains("/pq/")).collect();
        assert_eq!(pq.len(), 1, "{pq:?}");
        assert_eq!(
            (pq[0].name.as_str(), pq[0].level.as_str()),
            ("list_pq_rehearsals", "read")
        );
        assert_eq!(pq[0].path, "/api/v1/pq/rehearsals");
    }

    /// 032-pq-evidence/SR-003, US2: the evidence recomputes byte-identically to the recorded
    /// digest, one row per second; the report names the result, the sources and the digest.
    #[tokio::test]
    async fn pq_sr_003_the_evidence_recomputes_to_the_recorded_digest() {
        let d = demo().await;
        let (_, text) = rehearse(d.addr, r#"{"group":"nord-rg1","product":"fcr","mw":36}"#).await;
        let v = json_body(&text);
        let seq = v["seq"].as_u64().unwrap();
        let digest = v["digest"].as_str().unwrap().to_owned();
        let path = format!("/api/v1/pq/rehearsals/{seq}/evidence.csv");
        let (s, a) = send(d.addr, "GET", &path, None, &[]).await;
        assert_eq!(s, 200);
        let (_, b) = send(d.addr, "GET", &path, None, &[]).await;
        let (csv_a, csv_b) = (body(&a), body(&b));
        assert_eq!(csv_a, csv_b);
        let hex: String = Sha256::digest(csv_a.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(format!("sha256:{hex}"), digest);
        assert!(a.contains(&format!("pq-nord-rg1-fcr-{seq}.csv")));
        let lines: Vec<&str> = csv_a.lines().collect();
        assert_eq!(lines.len(), 8_101);
        assert!(lines[0].starts_with("time_utc,phase,period,setpoint_mw,operating_point_mw,actual_mw,reserve_mw,frequency_hz,status"));
        // An FCR activation: −200 mHz, 36 MW.
        let row = lines.iter().find(|l| l.contains(",2,sp,")).unwrap();
        assert!(
            row.contains(",36.000,0.000,") && row.contains(",49.800,ON,"),
            "{row}"
        );
        let (s, report) = send(
            d.addr,
            "GET",
            &format!("/api/v1/pq/rehearsals/{seq}/report.md"),
            None,
            &[],
        )
        .await;
        assert_eq!(s, 200);
        for want in [
            "**Passed**",
            "PQ conditions* v1.05",
            &digest,
            "prequalifiable power",
        ] {
            assert!(report.contains(want), "{want}");
        }
        let (s, _) = send(
            d.addr,
            "GET",
            "/api/v1/pq/rehearsals/999/evidence.csv",
            None,
            &[],
        )
        .await;
        assert_eq!(s, 404);
    }

    /// 032-pq-evidence/SR-003: a record whose scenario, rules or reserve group no longer match is
    /// refused naming what changed; one whose seconds differ is refused too.
    #[tokio::test]
    async fn pq_sr_003_a_changed_input_refuses_the_evidence() {
        let (d, alarms) = start_with_journal(proxied(), Some(std::path::Path::new(SCENARIO))).await;
        let (s, text) = rehearse(d.addr, r#"{"group":"nord-rg1","product":"afrr","mw":20}"#).await;
        assert_eq!(s, 201, "{text}");
        let seq = json_body(&text)["seq"].as_u64().unwrap();
        let record = alarms
            .records_of(flexpool_alarms::Kind::PqRehearsal)
            .into_iter()
            .find(|r| r.seq == seq)
            .unwrap();
        let recorded = record.body.text.unwrap();
        let field = |name: &str| {
            recorded
                .split_whitespace()
                .find_map(|f| f.strip_prefix(&format!("{name}=")))
                .unwrap()
                .to_owned()
        };
        for (name, needle) in [
            ("scenario", "the scenario changed"),
            ("rules", "the rules changed"),
            ("assets", "the assets changed"),
            ("digest", "its seconds differ"),
        ] {
            let was = field(name);
            let forged = recorded.replace(
                &format!("{name}={was}"),
                &format!("{name}=sha256:{}", "0".repeat(64)),
            );
            let r = alarms
                .act("mallory", flexpool_alarms::Action::Rehearsed(forged))
                .unwrap()
                .unwrap();
            for path in ["evidence.csv", "report.md", ""] {
                let p = format!("/api/v1/pq/rehearsals/{}/{path}", r.seq);
                let (s, text) = send(d.addr, "GET", p.trim_end_matches('/'), None, &[]).await;
                assert_eq!(s, 409, "{name} {path}: {text}");
                assert!(text.contains(needle), "{text}");
            }
        }
        // The untouched record still recomputes.
        let (s, _) = send(
            d.addr,
            "GET",
            &format!("/api/v1/pq/rehearsals/{seq}/evidence.csv"),
            None,
            &[],
        )
        .await;
        assert_eq!(s, 200);
    }

    /// 032-pq-evidence, US3: the rehearsals list newest first, with who and the result.
    #[tokio::test]
    async fn pq_us3_listed_newest_first() {
        let d = demo().await;
        rehearse(d.addr, r#"{"group":"nord-rg1","product":"fcr","mw":20}"#).await;
        rehearse(d.addr, r#"{"group":"sued-rg1","product":"fcr","mw":10}"#).await;
        let (_, text) = send(d.addr, "GET", "/api/v1/pq/rehearsals", None, &[]).await;
        let list = json_body(&text)["rehearsals"].as_array().unwrap().clone();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["group"], "sued-rg1");
        assert_eq!(list[0]["group_name"], "RG Süd 1 (FCR)");
        assert_eq!(list[1]["group"], "nord-rg1");
        assert!(
            list.iter()
                .all(|r| r["by"] == "alice" && r["passed"] == true)
        );
        let (_, alarms) = send(d.addr, "GET", "/api/v1/alarms", None, &[]).await;
        let recent = json_body(&alarms)["recent"].as_array().unwrap().clone();
        assert!(
            recent.iter().any(|r| r["kind"] == "pq-rehearsal"),
            "the handover sees it"
        );
    }
}

mod fahrplan;
