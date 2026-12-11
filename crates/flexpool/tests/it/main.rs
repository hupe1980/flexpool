//! CLI contract tests (001 US-4, 002 US-2). `check-config` is the daemon's: see flexpoold's tests.

#![allow(clippy::unwrap_used, reason = "tests fail loudly")]

use std::process::Command;

fn flexpool() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_flexpool"));
    c.env_remove("FLEXPOOL_CONFIG");
    c
}

#[test]
fn version_prints_the_crate_version() {
    let out = flexpool().arg("version").output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains(env!("CARGO_PKG_VERSION")));
}

#[test]
fn health_of_nothing_is_unhealthy() {
    let out = flexpool()
        .args(["health", "--url", "http://127.0.0.1:9/healthz"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
}

#[test]
fn scenario_run_is_deterministic_and_check_lists_problems() {
    let demo = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/scenarios/demo.toml"
    );
    let a = flexpool().args(["scenario", "run", demo]).output().unwrap();
    let b = flexpool().args(["scenario", "run", demo]).output().unwrap();
    assert!(a.status.success());
    assert_eq!(a.stdout, b.stdout);
    assert!(
        String::from_utf8_lossy(&a.stdout)
            .contains("2025-10-01 12:00 +02:00  gate closed  da.gate")
    );
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("bad.toml");
    std::fs::write(
        &bad,
        "name = \"x\"\nday = \"2025-02-30\"\n[market]\nsource = \"file\"\n",
    )
    .unwrap();
    let out = flexpool()
        .args(["scenario", "check"])
        .arg(&bad)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("2 problem(s)") && err.contains("day") && err.contains("market.file"),
        "{err}"
    );
}

/// A synthetic A44 document (not platform data): the SDAC series of 2025-10-02, quarter-hourly.
fn a44_document() -> String {
    let points: String = (1..=96)
        .map(|pos| {
            format!(
                "<Point><position>{pos}</position><price.amount>{}.10</price.amount></Point>",
                60 + pos
            )
        })
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
         <Publication_MarketDocument xmlns=\"urn:iec62325.351:tc57wg16:451-3:publicationdocument:7:3\">\
         <mRID>t</mRID><revisionNumber>1</revisionNumber><type>A44</type>\
         <createdDateTime>2025-10-01T11:00:00Z</createdDateTime>\
         <period.timeInterval><start>2025-10-01T22:00Z</start><end>2025-10-02T22:00Z</end></period.timeInterval>\
         <TimeSeries><mRID>1</mRID><businessType>A62</businessType>\
         <in_Domain.mRID codingScheme=\"A01\">10Y1001A1001A82H</in_Domain.mRID>\
         <out_Domain.mRID codingScheme=\"A01\">10Y1001A1001A82H</out_Domain.mRID>\
         <contract_MarketAgreement.type>A01</contract_MarketAgreement.type>\
         <curveType>A01</curveType>\
         <Period><timeInterval><start>2025-10-01T22:00Z</start><end>2025-10-02T22:00Z</end></timeInterval>\
         <resolution>PT15M</resolution>{points}</Period></TimeSeries></Publication_MarketDocument>"
    )
}

/// 041-entsoe-prices/SR-004: the token stays in the shell.
#[test]
fn prices_url_prints_the_request_and_never_a_token() {
    let out = flexpool()
        .args(["prices", "url", "2025-10-02", "--sequence", "2"])
        .env("ENTSOE_TOKEN", "secret-token-value")
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("documentType=A44"), "{text}");
    assert!(
        text.contains("classificationSequence_AttributeInstanceComponent.position=2"),
        "{text}"
    );
    assert!(
        text.contains("periodStart=202510012200&periodEnd=202510022200"),
        "{text}"
    );
    assert!(
        text.contains("$ENTSOE_TOKEN"),
        "the shell expands it, not flexpool: {text}"
    );
    assert!(!text.contains("secret-token-value"), "{text}");
    // 044 US2: one request covers the history too.
    let out = flexpool()
        .args(["prices", "url", "2025-10-30", "--days", "61"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("periodStart=202508302200&periodEnd=202510302300")
            && text.contains("--day 2025-10-30 --days 61"),
        "{text}"
    );
    let bad = flexpool()
        .args(["prices", "url", "2025-13-02"])
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(2));
}

#[test]
fn prices_import_writes_the_strict_csv_a_scenario_replays() {
    let dir = tempfile::tempdir().unwrap();
    let xml = dir.path().join("2025-10-02.xml");
    std::fs::write(&xml, a44_document()).unwrap();
    let csv = dir.path().join("2025-10-02.csv");
    let out = flexpool()
        .args(["prices", "import"])
        .arg(&xml)
        .args(["--day", "2025-10-02", "--out"])
        .arg(&csv)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("✓ 96 prices of 2025-10-02 (SDAC, 15 minutes), 61.1 EUR/MWh … 156.1 EUR/MWh"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = std::fs::read_to_string(&csv).unwrap();
    assert_eq!(text.lines().count(), 97);
    assert!(
        text.starts_with("start_utc,price_eur_mwh\n2025-10-01T22:00:00Z,61.10\n"),
        "{text}"
    );
    // Both the CSV and the document itself replay.
    for file in ["2025-10-02.csv", "2025-10-02.xml"] {
        let scenario = dir.path().join(format!("{file}.toml"));
        std::fs::write(
            &scenario,
            format!("name = \"real\"\nday = \"2025-10-02\"\n[market]\nsource = \"file\"\nfile = \"{file}\"\n"),
        )
        .unwrap();
        let out = flexpool()
            .args(["scenario", "check"])
            .arg(&scenario)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{file}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    // The second auction is not in this document: refused, naming what it holds.
    let out = flexpool()
        .args(["prices", "import"])
        .arg(&xml)
        .args(["--day", "2025-10-02", "--sequence", "2"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("the document holds sequence 1 at PT15M"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // The wrong day, or more days than it holds: refused, naming the day it has.
    let out = flexpool()
        .args(["prices", "import"])
        .arg(&xml)
        .args(["--day", "2025-10-03"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let out = flexpool()
        .args(["prices", "import"])
        .arg(&xml)
        .args(["--day", "2025-10-02", "--days", "2"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("for 2025-10-01; the document holds sequence 1 at PT15M; its prices of sequence 1 are for 2025-10-02"),
        "{err}"
    );
}

// ── 044: forecast ──────────────────────────────────────────────────────────────────────────

/// `days` days of synthetic prices from 2025-11-01 00:00 Berlin (all in winter time), one row per
/// `step` minutes: a daily wave that drifts from day to day.
fn price_csv(days: u32, step: u32) -> String {
    let start = time::macros::datetime!(2025-10-31 23:00 UTC);
    let per_day = 24 * 60 / step;
    let mut csv = String::from("start_utc,price_eur_mwh\n");
    for i in 0..days * per_day {
        let (day, unit) = (i / per_day, i % per_day);
        let hour = f64::from(unit * step) / 60.0;
        let price = 80.0
            + 30.0 * (hour / 24.0 * std::f64::consts::TAU).sin()
            + f64::from((day * day * 7) % 11)
            + f64::from(day % 7) * 2.0;
        let t = start + time::Duration::minutes(i64::from(i * step));
        csv.push_str(&format!(
            "{},{price:.2}\n",
            t.format(&time::format_description::well_known::Rfc3339)
                .unwrap()
        ));
    }
    csv
}

/// Runs `flexpool forecast …` with `input` on standard input.
fn forecast(args: &[&str], input: &str) -> (Option<i32>, String, String) {
    use std::io::Write as _;
    let mut child = flexpool()
        .arg("forecast")
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // A refusal may come before everything is read.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    let out = child.wait_with_output().unwrap();
    (
        out.status.code(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

/// 044 US4: the day after the last one, nine deciles per market time unit of the file, the same
/// from a file and from standard input.
#[test]
fn forecast_day_answers_the_next_day() {
    for (step, rows) in [(15, 96), (60, 24)] {
        let csv = price_csv(28, step);
        let (code, out, err) = forecast(&["day"], &csv);
        assert_eq!(code, Some(0), "{err}");
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], "start_utc,q10,q20,q30,q40,q50,q60,q70,q80,q90");
        assert_eq!(lines.len(), rows + 1);
        assert!(
            lines[1].starts_with("2025-11-28T23:00:00Z,"),
            "{}",
            lines[1]
        );
        for l in &lines[1..] {
            let q: Vec<f64> = l.split(',').skip(1).map(|v| v.parse().unwrap()).collect();
            assert!(q.len() == 9 && q.windows(2).all(|w| w[0] <= w[1]), "{l}");
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("p.csv");
        std::fs::write(&file, &csv).unwrap();
        assert_eq!(forecast(&["day", file.to_str().unwrap()], "").1, out);
        assert_ne!(forecast(&["day", "--model", "ensemble"], &csv).1, out);
    }
}

/// 044 US4: every built-in model on the last days, with what the days can tell apart.
#[test]
fn forecast_board_ranks_the_models() {
    let (code, out, err) = forecast(&["board", "--days", "10"], &price_csv(60, 60));
    assert_eq!(code, Some(0), "{err}");
    assert!(
        out.contains("against naive-week · 1 series · 10 days"),
        "{out}"
    );
    for m in ["ridge", "ensemble", "blend", "climatology", "naive-day"] {
        assert!(out.contains(m), "{m}: {out}");
    }
    assert!(out.contains("90 % model confidence set"), "{out}");
    let (code, _, err) = forecast(&["board"], &price_csv(1, 60));
    assert_eq!(code, Some(2));
    assert!(err.contains("no day could be scored"), "{err}");
}

/// 044-real-price-forecasts/SR-002, 044-real-price-forecasts/SR-003: bad rows are refused with
/// their line, and two far instants before anything is allocated for what lies between.
#[test]
fn sr_002_sr_003_forecast_refuses_bad_and_unbounded_input() {
    let good = price_csv(28, 60);
    let with = |row: &str| format!("{good}{row}\n");
    for (input, want) in [
        (String::new(), "header must be"),
        ("start_utc,price_eur_mwh\n".to_owned(), "no prices"),
        (
            with("2025-11-28T22:00:00Z,1"),
            "line 674: duplicate interval",
        ),
        (with("2025-11-28T22:07:00Z,1"), "line 674: 2025-11-28 22:07"),
        (
            with("2025-11-28T22:15:00Z,x"),
            "line 674: \"x\" is not a decimal price",
        ),
        (
            with("2025-11-28T23:00:00Z,1"),
            "the prices end within 2025-11-29",
        ),
        (with("9999-01-01T00:00:00Z,1"), "at most 1500 days"),
    ] {
        let (code, out, err) = forecast(&["day"], &input);
        assert_eq!((code, out.as_str()), (Some(2), ""), "{want}: {err}");
        assert!(err.contains(want), "{want}: {err}");
    }
    let mut huge = good.clone();
    huge.extend(std::iter::repeat_n('\n', 16 * 1024 * 1024));
    let (code, _, err) = forecast(&["board"], &huge);
    assert_eq!(code, Some(2));
    assert!(err.contains("more than 16777216 bytes"), "{err}");
    let (code, _, err) = forecast(&["day", "--model", "oracle"], &good);
    assert_eq!(code, Some(2));
    assert!(err.contains("built in are blend, climatology"), "{err}");
}

/// 044-real-price-forecasts/SR-007: the EnergyBench entry installs the pinned binary and no other.
#[cfg(unix)]
#[test]
fn sr_007_the_energybench_entry_refuses_another_binary() {
    use std::os::unix::fs::PermissionsExt as _;
    let entry = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/energybench/flexpool_ridge/install.sh"
    );
    let script = std::fs::read_to_string(entry).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let at = |p: &str| dir.path().join(p);
    let sh = |command: &str| {
        let out = Command::new("sh")
            .args(["-c", command])
            .current_dir(dir.path())
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned()
                + &String::from_utf8_lossy(&out.stderr),
        )
    };
    if !sh("command -v bash && command -v sha256sum").0 {
        eprintln!("skipped: no bash or sha256sum");
        return;
    }
    // A release archive whose `flexpool` only says so, on a pretended x86-64 Linux.
    let version = script
        .lines()
        .find_map(|l| l.strip_prefix("VERSION="))
        .unwrap();
    let name = format!("flexpool-{version}-x86_64-unknown-linux-gnu");
    std::fs::create_dir_all(at(&name)).unwrap();
    std::fs::create_dir_all(at("shim")).unwrap();
    for (file, body) in [
        (format!("{name}/flexpool"), "#!/bin/sh\necho installed\n"),
        ("shim/uname".to_owned(), "#!/bin/sh\necho x86_64\n"),
    ] {
        std::fs::write(at(&file), body).unwrap();
        std::fs::set_permissions(at(&file), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let (ok, sum) = sh(&format!("tar -czf a.tar.gz {name} && sha256sum a.tar.gz"));
    assert!(ok, "{sum}");
    let sum = sum.split_whitespace().next().unwrap();
    let pinned = |sum: &str| {
        let lines: Vec<String> = script
            .lines()
            .map(|l| {
                if l.starts_with("SHA256_x86_64=") {
                    format!("SHA256_x86_64={sum}")
                } else {
                    l.to_owned()
                }
            })
            .collect();
        std::fs::write(at("install.sh"), lines.join("\n")).unwrap();
    };
    let install = |archive: &str| {
        sh(&format!(
            "PATH=\"$PWD/shim:$PATH\" bash install.sh {archive}"
        ))
    };

    pinned("");
    let (ok, text) = install("a.tar.gz");
    assert!(!ok && text.contains("no SHA-256 is pinned"), "{text}");

    pinned(sum);
    let mut bytes = std::fs::read(at("a.tar.gz")).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    std::fs::write(at("b.tar.gz"), bytes).unwrap();
    let (ok, text) = install("b.tar.gz");
    assert!(!ok && text.contains("not the pinned one"), "{text}");
    assert!(!at("bin").exists(), "nothing installed");

    let (ok, text) = install("a.tar.gz");
    assert!(ok && text.contains("installed"), "{text}");
    assert!(at("bin/flexpool").exists());
}
