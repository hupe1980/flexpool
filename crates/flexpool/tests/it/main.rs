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
        .args(["prices", "url", "2025-10-02", "--auction", "exaa"])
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
    // 045: an intraday auction is asked for by its contract type, into its own file.
    let out = flexpool()
        .args(["prices", "url", "2025-10-30", "--auction", "ida3"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("contract_MarketAgreement.type=A07")
            && text.contains("AttributeInstanceComponent.position=3")
            && text.contains("--auction ida3 --out 2025-10-30-ida3.csv"),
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
            .contains("✓ 96 prices of 2025-10-02 (sdac, 15 minutes), 61.1 EUR/MWh … 156.1 EUR/MWh"),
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
        .args(["--day", "2025-10-02", "--auction", "exaa"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("the document holds sdac at PT15M"),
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
        err.contains(
            "for 2025-10-01; the document holds sdac at PT15M; its sdac prices are for 2025-10-02"
        ),
        "{err}"
    );
}

/// 045-intraday-auctions/SR-006: an intraday auction is checked against its own rules: IDA3 from
/// noon on, a day it does not hold is left out, a hole is refused.
#[test]
fn prices_import_reads_an_intraday_auction() {
    let dir = tempfile::tempdir().unwrap();
    let xml = dir.path().join("ida3.xml");
    let document = a44_document()
        .replace(
            "<contract_MarketAgreement.type>A01</contract_MarketAgreement.type>",
            "<contract_MarketAgreement.type>A07</contract_MarketAgreement.type>\
             <classificationSequence_AttributeInstanceComponent.position>3</classificationSequence_AttributeInstanceComponent.position>",
        );
    std::fs::write(&xml, &document).unwrap();
    let import = |auction: &str| {
        flexpool()
            .args(["prices", "import"])
            .arg(&xml)
            .args(["--day", "2025-10-02", "--days", "2", "--auction", auction])
            .output()
            .unwrap()
    };
    let out = import("ida3");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success()
            && err.contains("48 prices")
            && err.contains("1 day(s) without the auction"),
        "{err}"
    );
    let csv = String::from_utf8_lossy(&out.stdout);
    assert!(
        csv.starts_with("start_utc,price_eur_mwh\n2025-10-02T10:00:00Z,109.10\n"),
        "{csv}"
    );
    // Asked for another auction it names the one it holds.
    let out = import("ida1");
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("the document holds ida3 at PT15M"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// 045 US3: the backtest trades the last days of the files, counts a cancelled auction out, and
/// says the same twice.
#[test]
fn backtest_reports_every_auction() {
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, csv: String| {
        let path = dir.path().join(name);
        std::fs::write(&path, csv).unwrap();
        path
    };
    let day_ahead = price_csv(36, 15);
    // IDA1 moves the evening up; it has no prices on the last day. IDA3 is there in part.
    let moved: Vec<String> = day_ahead
        .lines()
        .skip(1)
        .filter(|l| !l.starts_with("2025-12-06") || l.starts_with("2025-12-06T23"))
        .filter(|l| !l.starts_with("2025-12-05T23"))
        .map(|l| {
            let (t, p) = l.split_once(',').unwrap();
            let p: f64 = p.parse().unwrap();
            let up = if t.contains("T18") { 60.0 } else { 0.0 };
            format!("{t},{:.2}", p + up)
        })
        .collect();
    let ida1 = file(
        "ida1.csv",
        format!("start_utc,price_eur_mwh\n{}\n", moved.join("\n")),
    );
    let da = file("da.csv", day_ahead.clone());
    let run = |extra: &[&std::ffi::OsStr]| {
        flexpool()
            .arg("backtest")
            .arg(&da)
            .args(["--days", "8"])
            .args(extra)
            .output()
            .unwrap()
    };
    let out = run(&["--ida1".as_ref(), ida1.as_os_str()]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        text.starts_with("8 days, 2025-11-29 to 2025-12-06: 10 MW, 20 MWh"),
        "{text}"
    );
    let held = |name: &str| {
        text.lines()
            .find(|l| l.starts_with(name))
            .and_then(|l| l.split_whitespace().nth(1))
            .map(str::to_owned)
    };
    assert_eq!(held("day-ahead").as_deref(), Some("8"));
    assert_eq!(held("IDA1").as_deref(), Some("7"), "{text}");
    assert_eq!(held("IDA2"), None, "no file, no row");
    assert_eq!(
        run(&["--ida1".as_ref(), ida1.as_os_str()]).stdout,
        out.stdout
    );
    // A hole in an auction names the auction and the quarter hour.
    let holed = file(
        "ida3.csv",
        day_ahead
            .lines()
            .filter(|l| !l.starts_with("2025-12-01T15:30"))
            .map(|l| format!("{l}\n"))
            .collect(),
    );
    let out = run(&["--ida3".as_ref(), holed.as_os_str()]);
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("ida3: missing interval 2025-12-01T15:30:00Z"),
        "{err}"
    );
    // 045-intraday-auctions/SR-008: a file over the limit is refused unread.
    let huge = dir.path().join("huge.csv");
    std::fs::File::create(&huge)
        .and_then(|f| f.set_len(flexpool_files::MAX_SCENARIO_BYTES + 1))
        .unwrap();
    let out = flexpool().arg("backtest").arg(&huge).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("larger than 16777216 bytes"), "{err}");
    // A gap skips the days a model cannot forecast, and says how many.
    let gap = file(
        "gap.csv",
        day_ahead
            .lines()
            .filter(|l| {
                !("2025-12-01T23:00:00Z".."2025-12-02T23:00:00Z").contains(&&l[..l.len().min(20)])
            })
            .map(|l| format!("{l}\n"))
            .collect(),
    );
    let out = flexpool()
        .arg("backtest")
        .arg(&gap)
        .args(["--days", "6", "--model", "naive-day"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("1 day(s) skipped"), "{text}");
    // An instant no calendar holds is a problem of its line, never a panic.
    let far = file(
        "far.csv",
        "start_utc,price_eur_mwh\n9999-12-31T23:00:00-05:00,1\n".to_owned(),
    );
    let out = flexpool().arg("backtest").arg(&far).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    // Too short a file says what it needs.
    let short = file("short.csv", price_csv(20, 15));
    let out = flexpool().arg("backtest").arg(&short).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("learn from 28"));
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
        out.contains("gate prices@11:30 · reference naive-week (named) · 1 series · 10 days"),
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

/// [`price_csv`] with the three covariate columns, and the day after it with covariates only: the
/// load forecast moves the price, wind and solar follow the hour.
fn weather_csv(days: u32) -> String {
    let prices = price_csv(days, 15);
    let mut csv = String::from("start_utc,price_eur_mwh,load_mw,wind_ms,solar_wm2\n");
    let start = time::macros::datetime!(2025-10-31 23:00 UTC);
    for i in 0..(days + 1) * 96 {
        let load = 40_000.0 + f64::from((i / 96 * 7919) % 13) * 500.0 + f64::from(i % 96) * 10.0;
        let price = prices
            .lines()
            .nth(i as usize + 1)
            .map_or(String::new(), |l| {
                let p: f64 = l.split_once(',').unwrap().1.parse().unwrap();
                format!("{:.2}", p + (load - 40_000.0) / 100.0)
            });
        let t = start + time::Duration::minutes(i64::from(i * 15));
        csv.push_str(&format!(
            "{},{price},{load},{},{}\n",
            t.format(&time::format_description::well_known::Rfc3339)
                .unwrap(),
            5 + i % 7,
            (i % 96).saturating_sub(30).min(40) * 10,
        ));
    }
    csv
}

/// `ridge-weather` reads the covariate columns, the day to forecast from rows without a price;
/// every other model ignores them.
#[test]
fn forecast_day_with_weather_reads_the_covariates() {
    let csv = weather_csv(28);
    let (code, out, err) = forecast(&["day", "--model", "ridge-weather"], &csv);
    assert_eq!(code, Some(0), "{err}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 97);
    assert!(
        lines[1].starts_with("2025-11-28T23:00:00Z,"),
        "{}",
        lines[1]
    );
    let plain: String = csv
        .lines()
        .filter_map(|l| {
            let mut cells = l.splitn(3, ',');
            let (t, p) = (cells.next()?, cells.next()?);
            (!p.is_empty()).then(|| format!("{t},{p}\n"))
        })
        .collect();
    let (code, ridge, err) = forecast(&["day"], &csv);
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(ridge, forecast(&["day"], &plain).1);
    assert_ne!(ridge, out);
}

/// `ridge-weather`'s input is refused with the line that is wrong, and without the day's
/// covariates there is no forecast.
#[test]
fn forecast_day_with_weather_refuses_bad_covariates() {
    let csv = weather_csv(28);
    let header = "start_utc,price_eur_mwh,load_mw,wind_ms,solar_wm2";
    let last = csv.lines().count();
    let set = |line: usize, row: &str| {
        csv.lines()
            .enumerate()
            .map(|(i, l)| if i + 1 == line { row } else { l })
            .collect::<Vec<_>>()
            .join("\n")
    };
    for (input, want) in [
        (
            price_csv(28, 15),
            "ridge-weather needs the columns load_mw,wind_ms,solar_wm2",
        ),
        (
            csv.replacen(header, "start_utc,price_eur_mwh,load_mw,wind,solar_wm2", 1),
            "line 1: \"wind\" is no covariate column",
        ),
        (
            set(last, "2025-11-29T22:45:00Z,,40000,x,0"),
            &format!("line {last}: \"x\" is not a number for wind_ms"),
        ),
        (
            set(last, "2025-11-29T22:45:00Z,,40000,5"),
            &format!("line {last}: 4 fields, not 5"),
        ),
        (
            set(last, "2025-11-29T22:40:00Z,,40000,5,0"),
            &format!("line {last}: \"2025-11-29T22:40:00Z\" does not start a quarter hour"),
        ),
        (
            set(last, "2025-11-29T22:30:00Z,,40000,5,0"),
            &format!("line {last}: duplicate interval"),
        ),
        (
            set(last, "2025-11-29T22:45:00Z,,40000,,0"),
            "it needs load_mw, wind_ms, solar_wm2 for every interval of the day",
        ),
    ] {
        let (code, out, err) = forecast(&["day", "--model", "ridge-weather"], &input);
        assert_eq!((code, out.as_str()), (Some(2), ""), "{want}: {err}");
        assert!(err.contains(want), "{want}: {err}");
    }
}

/// 044-real-price-forecasts/SR-007: the EnergyBench entry builds the pinned commit with its locked
/// dependencies, and nothing when the tag names another commit or cargo is missing.
#[cfg(unix)]
#[test]
fn sr_007_the_energybench_entry_builds_the_pinned_commit_only() {
    use std::os::unix::fs::PermissionsExt as _;
    let entry = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/energybench/flexpool_ridge/install.sh"
    );
    let script = std::fs::read_to_string(entry).unwrap();
    let pin = |key: &str| {
        script
            .lines()
            .find_map(|l| l.strip_prefix(key))
            .unwrap()
            .to_owned()
    };
    let (repo, tag, commit) = (pin("REPO="), pin("TAG="), pin("COMMIT="));
    assert_eq!(commit.len(), 40, "a full commit id");
    let dir = tempfile::tempdir().unwrap();
    let at = |p: &str| dir.path().join(p);
    std::fs::write(at("install.sh"), &script).unwrap();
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
    if !sh("command -v bash").0 {
        eprintln!("skipped: no bash");
        return;
    }
    // `git ls-remote` answers `$TAGGED`; `cargo` records its arguments and builds a `flexpool`
    // that only says so.
    std::fs::create_dir_all(at("shim")).unwrap();
    for (file, body) in [
        (
            "shim/git",
            "#!/bin/sh\nprintf '%s\\trefs/tags/x\\n' \"$TAGGED\"\n",
        ),
        (
            "shim/cargo",
            "#!/bin/sh\necho \"$@\" > \"$PWD/cargo.args\"\n\
             while [ \"$1\" != --root ]; do shift; done\nmkdir -p \"$2/bin\"\n\
             printf '#!/bin/sh\\necho installed\\n' > \"$2/bin/flexpool\"\nchmod +x \"$2/bin/flexpool\"\n",
        ),
    ] {
        std::fs::write(at(file), body).unwrap();
        std::fs::set_permissions(at(file), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let install = |tagged: &str, path: &str| {
        sh(&format!(
            "TAGGED={tagged} PATH=\"{path}\" bash install.sh env/bin"
        ))
    };
    let shimmed = format!("{}:/usr/bin:/bin", at("shim").display());

    let (ok, text) = install("0123456789abcdef0123456789abcdef01234567", &shimmed);
    assert!(!ok && text.contains("refusing to install"), "{text}");
    assert!(
        !at("env").exists() && !at("cargo.args").exists(),
        "nothing built or installed"
    );

    std::fs::rename(at("shim/cargo"), at("cargo")).unwrap();
    let (ok, text) = install(&commit, &shimmed);
    assert!(!ok && text.contains("cargo is needed"), "{text}");
    std::fs::rename(at("cargo"), at("shim/cargo")).unwrap();

    let (ok, text) = install(&commit, &shimmed);
    assert!(ok && text.contains("installed"), "{text}");
    assert!(at("env/bin/flexpool").exists());
    let args = std::fs::read_to_string(at("cargo.args")).unwrap();
    assert!(
        args.starts_with(&format!(
            "install --git {repo} --rev {commit} --locked --root "
        )),
        "{args}"
    );
    assert!(tag.starts_with('v'), "{tag}");
}

const HEAT_SITE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../examples/heat/nahwaerme-nord.toml"
);
const DEMO_SCENARIO: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../examples/scenarios/demo.toml"
);

/// 047 US1, SC-002: the demo site on the demo day: demand met, the tank saves money, every
/// quarter-hour in the JSON.
#[test]
fn heat_plan_shows_what_the_tank_saves() {
    let out = flexpool()
        .args(["heat", "plan", HEAT_SITE, "--scenario", DEMO_SCENARIO])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("Nahwärme Nord · 2025-10-02"), "{text}");
    assert!(text.contains("→ the tank saves"), "{text}");
    assert!(text.contains("✓ demand met in every interval"), "{text}");
    let out = flexpool()
        .args([
            "heat",
            "plan",
            HEAT_SITE,
            "--scenario",
            DEMO_SCENARIO,
            "--json",
        ])
        .output()
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["intervals"].as_array().unwrap().len(), 96);
    assert!(json["saving_eur"].as_f64().unwrap() > 0.0);
    let check = flexpool()
        .args(["heat", "check", HEAT_SITE])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&check.stdout).contains("✓"));
}

/// 047 US3: a broken site exits 2 naming file, line and field; a day without demand is named.
#[test]
fn heat_refuses_a_broken_site_and_a_missing_day() {
    let dir = tempfile::tempdir().unwrap();
    let text = std::fs::read_to_string(HEAT_SITE).unwrap();
    std::fs::copy(
        HEAT_SITE.replace(".toml", ".csv"),
        dir.path().join("nahwaerme-nord.csv"),
    )
    .unwrap();
    let broken = dir.path().join("broken.toml");
    std::fs::write(&broken, text.replace("= 2.2", "= -2")).unwrap();
    let out = flexpool()
        .args(["heat", "check", broken.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("[chp.heat_mw]"), "{err}");
    let out = flexpool()
        .args([
            "heat",
            "plan",
            HEAT_SITE,
            "--scenario",
            DEMO_SCENARIO,
            "--day",
            "2026-01-15",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("no heat demand"));
}
