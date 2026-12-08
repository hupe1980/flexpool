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
    // The wrong day: every quarter missing, none taken from the document's day.
    let out = flexpool()
        .args(["prices", "import"])
        .arg(&xml)
        .args(["--day", "2025-10-03"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}
