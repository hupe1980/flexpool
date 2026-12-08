//! Configuration tests (001 US-4, SC-006).

#![allow(clippy::unwrap_used, reason = "tests fail loudly")]

use std::io::Write as _;

use flexpool_service::config::{
    Kind, REDACTED, SERVICE_SCHEMA, ServiceConfig, Setting, Source, resolve,
};

fn env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

fn file(text: &str) -> tempfile::NamedTempFile {
    let mut f = tempfile::NamedTempFile::new().unwrap();
    f.write_all(text.as_bytes()).unwrap();
    f
}

#[test]
fn defaults_resolve_and_listen_is_loopback() {
    let r = resolve(SERVICE_SCHEMA, None, env(&[])).unwrap();
    let c = ServiceConfig::from_resolved(&r);
    assert!(
        c.listen.ip().is_loopback(),
        "workspace/SR-004: default listen must be loopback"
    );
    assert_eq!(c.limits.body_limit_bytes, 1 << 20);
    assert!(r.entries().all(|e| e.source == Source::Default));
}

#[test]
fn sc_006_every_problem_is_reported_in_one_run() {
    let f = file("http.listen = \"nope\"\nhttp.bogus = 1\n[shutdown]\ngrace_secs = 0\n");
    let problems = resolve(
        SERVICE_SCHEMA,
        Some(f.path()),
        env(&[
            ("FLEXPOOL_LOG_FORMAT", "xml"),
            ("FLEXPOOL_TYPO", "1"),
            ("PATH", "/bin"),
        ]),
    )
    .unwrap_err();
    let keys: Vec<_> = problems.iter().map(|p| p.key.as_str()).collect();
    assert_eq!(problems.len(), 5, "{problems:?}");
    for k in [
        "http.listen",
        "http.bogus",
        "shutdown.grace_secs",
        "log.format",
        "FLEXPOOL_TYPO",
    ] {
        assert!(keys.contains(&k), "{k} missing from {keys:?}");
    }
}

#[test]
fn environment_overrides_the_file_and_records_its_source() {
    let f = file("[log]\nlevel = \"warn\"\n");
    let r = resolve(
        SERVICE_SCHEMA,
        Some(f.path()),
        env(&[("FLEXPOOL_LOG_LEVEL", "debug")]),
    )
    .unwrap();
    let e = r.entries().find(|e| e.key == "log.level").unwrap();
    assert_eq!(e.display_value(), "debug");
    assert_eq!(e.source, Source::Env("FLEXPOOL_LOG_LEVEL".into()));
}

#[test]
fn a_named_file_that_is_missing_is_a_problem() {
    let problems =
        resolve(SERVICE_SCHEMA, Some("/nonexistent.toml".as_ref()), env(&[])).unwrap_err();
    assert!(problems[0].message.contains("cannot read"));
}

/// workspace/SR-001: a secret-marked setting never appears in output, Debug or JSON.
#[test]
fn sr_001_secret_values_are_redacted_everywhere() {
    let mut schema = SERVICE_SCHEMA.to_vec();
    schema.push(Setting {
        key: "venue.api_key",
        help: "test secret",
        default: None,
        secret: true,
        kind: Kind::Text,
    });
    let f = file("[venue]\napi_key = \"s3cr3t-value\"\n");
    let r = resolve(&schema, Some(f.path()), env(&[])).unwrap();
    let entry = r.entries().find(|e| e.key == "venue.api_key").unwrap();
    assert_eq!(entry.display_value(), REDACTED);
    assert!(!format!("{r:?}").contains("s3cr3t-value"));
    assert!(!serde_json::to_string(&r).unwrap().contains("s3cr3t-value"));
    assert!(!format!("{}", r.secret("venue.api_key")).contains("s3cr3t-value"));
    assert_eq!(r.secret("venue.api_key").expose(), "s3cr3t-value");
}

/// all-platforms §6: a secret also comes from `<NAME>_FILE`, never both at once; the file's path
/// may be printed, its content never; a setting that is no secret has no `_FILE` form.
#[test]
fn a_secret_comes_from_a_file_never_from_both() {
    let schema = [Setting {
        key: "venue.api_key",
        help: "",
        default: None,
        secret: true,
        kind: Kind::Text,
    }];
    let secret = file("s3cr3t-value\n");
    let path = secret.path().to_str().unwrap();
    let r = resolve(&schema, None, env(&[("FLEXPOOL_VENUE_API_KEY_FILE", path)])).unwrap();
    assert_eq!(r.secret("venue.api_key").expose(), "s3cr3t-value");
    let e = r.entries().next().unwrap();
    assert_eq!(e.source, Source::Env("FLEXPOOL_VENUE_API_KEY_FILE".into()));
    assert_eq!(e.display_value(), REDACTED);

    let both = resolve(
        &schema,
        None,
        env(&[
            ("FLEXPOOL_VENUE_API_KEY_FILE", path),
            ("FLEXPOOL_VENUE_API_KEY", "other"),
        ]),
    )
    .unwrap_err();
    assert!(both[0].message.contains("not both"), "{both:?}");
    assert!(!format!("{both:?}").contains("s3cr3t-value"));

    let missing = resolve(
        &schema,
        None,
        env(&[("FLEXPOOL_VENUE_API_KEY_FILE", "/nonexistent/secret")]),
    )
    .unwrap_err();
    assert!(
        missing[0]
            .message
            .contains("cannot read /nonexistent/secret"),
        "{missing:?}"
    );

    let plain = resolve(
        SERVICE_SCHEMA,
        None,
        env(&[("FLEXPOOL_LOG_LEVEL_FILE", path)]),
    )
    .unwrap_err();
    assert_eq!(plain[0].message, "unknown setting");
}

#[test]
fn a_required_setting_without_value_names_its_variable() {
    let schema = [Setting {
        key: "venue.api_key",
        help: "",
        default: None,
        secret: true,
        kind: Kind::Text,
    }];
    let problems = resolve(&schema, None, env(&[])).unwrap_err();
    assert!(problems[0].message.contains("FLEXPOOL_VENUE_API_KEY"));
}

/// Every code maps back from its own status, so a layer that only sees the status keeps the code
/// (review: 409 was rendered as `internal`).
#[test]
fn every_code_round_trips_through_its_status() {
    use flexpool_service::problem::ErrorCode;
    for code in ErrorCode::ALL {
        assert_eq!(
            ErrorCode::for_status(code.status()),
            code,
            "{}",
            code.slug()
        );
    }
}

/// portfolio/SR-006, book/SR-001: a cross-site change is refused even without `http.allowed_hosts`
/// (an embedder's default `AuthConfig`); without an allow-list only the request's own host is an
/// allowed origin.
#[test]
fn cross_site_changes_are_refused_without_an_allow_list() {
    use flexpool_service::auth::AuthConfig;
    let auth = AuthConfig::default();
    let req = |method: &str, headers: &[(&str, &str)]| {
        let mut b = http::Request::builder()
            .method(method)
            .uri("/api/v1/book/halt");
        for (k, v) in headers {
            b = b.header(*k, *v);
        }
        b.body(axum::body::Body::empty()).unwrap()
    };
    assert!(
        auth.refuse_origin(&req(
            "POST",
            &[("host", "localhost:8080"), ("sec-fetch-site", "cross-site")]
        ))
        .is_some()
    );
    assert!(
        auth.refuse_origin(&req(
            "POST",
            &[
                ("host", "localhost:8080"),
                ("origin", "https://evil.example")
            ]
        ))
        .is_some()
    );
    assert!(
        auth.refuse_origin(&req(
            "POST",
            &[
                ("host", "localhost:8080"),
                ("origin", "http://localhost:8080")
            ]
        ))
        .is_none()
    );
    assert!(
        auth.refuse_origin(&req("POST", &[("host", "localhost:8080")]))
            .is_none(),
        "curl sends no origin"
    );
    assert!(
        auth.refuse_origin(&req(
            "GET",
            &[
                ("host", "localhost:8080"),
                ("origin", "https://evil.example")
            ]
        ))
        .is_none(),
        "reads change nothing"
    );
}

/// 028-umbrella-train/SR-005: a removed key, in the file or the environment, is refused and never
/// echoes its value.
#[test]
fn sr_005_a_removed_key_is_refused() {
    let f = file("[events]\nwebhooks = \"https://a.example\"\n");
    let problems = resolve(
        SERVICE_SCHEMA,
        Some(f.path()),
        env(&[("FLEXPOOL_EVENTS_WEBHOOK_SECRET", "whsec_x")]),
    )
    .unwrap_err();
    assert_eq!(problems.len(), 2, "{problems:?}");
    for p in &problems {
        assert_eq!(p.message, "unknown setting", "{p:?}");
        assert!(
            !format!("{p:?}").contains("whsec_x"),
            "never echoes a secret"
        );
    }
}

#[test]
fn the_stacks_log_variables_apply_unless_flexpools_own_are_set() {
    let r = resolve(
        SERVICE_SCHEMA,
        None,
        env(&[("LOG_FORMAT", "json"), ("RUST_LOG", "warn")]),
    )
    .unwrap();
    let format = r.entries().find(|e| e.key == "log.format").unwrap();
    assert_eq!(format.display_value(), "json");
    assert_eq!(format.source, Source::Env("LOG_FORMAT".into()));
    assert_eq!(
        r.entries()
            .find(|e| e.key == "log.level")
            .unwrap()
            .display_value(),
        "warn"
    );

    let f = file("[log]\nformat = \"json\"\n");
    let r = resolve(
        SERVICE_SCHEMA,
        Some(f.path()),
        env(&[
            ("LOG_FORMAT", "text"),
            ("FLEXPOOL_LOG_LEVEL", "debug"),
            ("RUST_LOG", "warn"),
        ]),
    )
    .unwrap();
    let format = r.entries().find(|e| e.key == "log.format").unwrap();
    assert_eq!(
        format.display_value(),
        "text",
        "the alias wins over the file"
    );
    let level = r.entries().find(|e| e.key == "log.level").unwrap();
    assert_eq!(
        level.display_value(),
        "debug",
        "FLEXPOOL_* wins over the alias"
    );
    assert_eq!(level.source, Source::Env("FLEXPOOL_LOG_LEVEL".into()));

    let problems = resolve(SERVICE_SCHEMA, None, env(&[("LOG_FORMAT", "pretty")])).unwrap_err();
    assert_eq!(
        problems[0].key, "log.format",
        "pretty is gone: text or json"
    );
}

/// 039 US2: the `heartbeat` example is a service of its own: it starts on flexpool's
/// configuration, answers `/livez`, its own route with the caller, `/metrics`, and a problem
/// document for anything else. `cargo test` builds the example beside this test.
#[test]
fn the_heartbeat_example_is_a_running_service() {
    use std::io::{Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};
    use std::time::{Duration, Instant};

    // The profile directory (target/debug) holds examples/; how deep the test binary sits below
    // it depends on the cargo version.
    let name = format!("heartbeat{}", std::env::consts::EXE_SUFFIX);
    let me = std::env::current_exe().unwrap();
    let exe = me
        .ancestors()
        .map(|d| d.join("examples").join(&name))
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("cargo test builds the example beside {}", me.display()));
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let addr = format!("127.0.0.1:{port}");
    let mut child = std::process::Command::new(&exe)
        .env_clear()
        .env("FLEXPOOL_HTTP_LISTEN", &addr)
        .env("FLEXPOOL_HEARTBEAT_NAME", "depot-1")
        .env("FLEXPOOL_LOG_LEVEL", "error")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let get = |path: &str| -> Option<String> {
        let mut s = TcpStream::connect(&addr).ok()?;
        s.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
        write!(
            s,
            "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
        )
        .ok()?;
        let mut out = String::new();
        s.read_to_string(&mut out).ok()?;
        Some(out)
    };
    let start = Instant::now();
    let live = loop {
        if let Some(r) = get("/livez") {
            break r;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the example did not start"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    let beat = get("/api/v1/heartbeat").unwrap_or_default();
    let metrics = get("/metrics").unwrap_or_default();
    let missing = get("/nope").unwrap_or_default();
    let _ = child.kill();
    let _ = child.wait();
    assert!(live.starts_with("HTTP/1.1 200"), "{live}");
    assert!(
        beat.starts_with("HTTP/1.1 200") && beat.contains("\"name\":\"depot-1\""),
        "{beat}"
    );
    assert!(beat.contains("\"caller\":\"local@127.0.0.1\""), "{beat}");
    assert!(metrics.starts_with("HTTP/1.1 200"), "{metrics}");
    assert!(missing.starts_with("HTTP/1.1 404"), "{missing}");
    assert!(missing.contains("application/problem+json"), "{missing}");
}
