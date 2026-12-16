//! Portfolio tests (004 US-1, SC-001, SC-003).

#![allow(clippy::unwrap_used, reason = "tests fail loudly")]

mod heat;

use std::time::Instant;

use flexpool_core::AssetId;
use flexpool_portfolio::{Query, QueryError, demo, parse};

const TOML: &str = r#"
[[owner]]
id = "o1"
name = "Owner"

[[pool]]
id = "p1"

[[reserve_group]]
id = "rg1"
pool = "p1"

[[technical_unit]]
id = "tu1"
pool = "p1"
reserve_group = "rg1"
"#;

const HEADER: &str = "id,kind,technical_unit,owner,rated_kw,energy_kwh,malo,sr_id,tr_id\n";

#[test]
fn the_bundled_demo_is_valid_and_summarised() {
    let toml = include_str!("../../../../examples/portfolios/demo/portfolio.toml");
    let csv = include_str!("../../../../examples/portfolios/demo/assets.csv");
    let p = parse(toml, csv).unwrap();
    let s = p.summary();
    assert_eq!(s.pools.len(), 2);
    assert!(s.assets > 100);
    assert_eq!(s.pools.iter().map(|p| p.assets).sum::<usize>(), s.assets);
    let shared = p
        .detail(&AssetId::parse("bess-hamburg-1").unwrap())
        .unwrap();
    assert_eq!(shared.slices.len(), 2);
    assert_eq!(shared.pool.id.as_str(), "nord");
}

/// workspace… portfolio/SR-004: five planted mistakes, five problems, each with its line.
#[test]
fn sr_004_every_planted_mistake_is_reported_with_its_line() {
    let toml = format!(
        "{TOML}\n[[slice]]\nid = \"a2-x\"\nasset = \"a2\"\nowner = \"o1\"\npower_share = \"0.7\"\nenergy_share = \"0.5\"\n\n[[slice]]\nid = \"a2-y\"\nasset = \"a2\"\nowner = \"o1\"\npower_share = \"0.5\"\nenergy_share = \"0.5\"\n"
    );
    let csv = format!(
        "{HEADER}a1,battery,tu-missing,o1,100,200,,,\n\
         a2,pv,tu1,o1,100,,41373559240,,\n\
         a2,pv,tu1,o1,100,,,,\n\
         a3,battery,tu1,o1,100,,,,\n"
    );
    let problems = parse(&toml, &csv).unwrap_err();
    let text: Vec<String> = problems.iter().map(ToString::to_string).collect();
    let expect = [
        "assets.csv:2 [technical_unit]: unknown technical unit \"tu-missing\"",
        "assets.csv:3 [malo]: 41373559240",
        "assets.csv:4 [id]: duplicate asset id a2 (first at line 3)",
        "assets.csv:5 [energy_kwh]: a battery needs its usable energy in kWh",
        "slices of asset a2 exceed 100 %",
    ];
    for e in expect {
        assert!(
            text.iter().any(|t| t.contains(e)),
            "missing {e:?} in {text:#?}"
        );
    }
    assert_eq!(problems.len(), 5, "{text:#?}");
}

#[test]
fn references_identifiers_and_values_are_checked() {
    let toml = r#"
[[owner]]
id = "o1"

[[pool]]
id = "p1"

[[pool]]
id = "p2"

[[reserve_group]]
id = "rg2"
pool = "p2"

[[reserve_group]]
id = "rg2"
pool = "p1"

[[slice]]
id = "s1"
asset = "a1"
owner = "ghost"
power_share = "0.5"
energy_share = "0.5"

[[technical_unit]]
id = "tu1"
pool = "p1"
reserve_group = "rg2"
tr_id = "D000000000"

[[technical_unit]]
id = "tu2"
pool = "nope"
"#;
    let csv = format!("{HEADER}a1,rocket,tu9,o9,-5,,,C123,\n");
    let problems = parse(toml, &csv).unwrap_err();
    let text = problems
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    for e in [
        "is in pool p2, not in pool p1",
        "duplicate reserve group id rg2 (first at line 12)",
        "slice s1 references unknown owner ghost",
        "tr_id \"D000000000\"",
        "unknown pool nope",
        "[kind]",
        "[owner]",
        "[rated_kw]",
        "[sr_id]",
        "[technical_unit]",
    ] {
        assert!(text.contains(e), "missing {e:?} in\n{text}");
    }
}

#[test]
fn spreadsheet_quirks_are_read_correctly() {
    // BOM, CRLF, quoted fields (as spreadsheets write them), padding inside fields.
    let csv = "\u{feff}id,kind,technical_unit,owner,rated_kw,energy_kwh,malo,sr_id,tr_id\r\n\"a1\",battery, tu1 ,o1,\" 4.6 \",7.7,,,\r\n";
    let p = parse(TOML, csv).unwrap();
    assert_eq!(p.summary().assets, 1);
}

#[test]
fn an_empty_asset_file_is_valid() {
    let p = parse(TOML, "").unwrap();
    assert_eq!(p.summary().pools[0].assets, 0);
    let p = parse(TOML, HEADER).unwrap();
    assert_eq!(p.summary().assets, 0);
}

#[test]
fn missing_and_unknown_columns_are_reported() {
    let problems = parse(TOML, "id,kind,colour\na1,pv,red\n").unwrap_err();
    let text = problems
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        text.contains("missing column technical_unit") && text.contains("unknown column colour"),
        "{text}"
    );
}

#[test]
fn queries_filter_search_and_page_to_the_end() {
    let (toml, csv) = demo::generate(300, 1);
    let p = parse(&toml, &csv).unwrap();
    let all: usize = {
        let mut n = 0;
        let mut after = None;
        loop {
            let page = p
                .query(&Query {
                    after: after.clone(),
                    limit: Some(50),
                    ..Query::default()
                })
                .unwrap();
            n += page.items.len();
            match page.next {
                Some(next) => after = Some(next.to_string()),
                None => break n,
            }
        }
    };
    assert_eq!(all, 300);
    let past = p
        .query(&Query {
            after: Some("zzzz".into()),
            ..Query::default()
        })
        .unwrap();
    assert!(past.items.is_empty() && past.next.is_none());
    let bats = p
        .query(&Query {
            kind: Some("battery".into()),
            pool: Some("nord".into()),
            limit: Some(500),
            ..Query::default()
        })
        .unwrap();
    assert!(bats.items.iter().all(|a| a.kind.as_str() == "battery"));
    let malo = p.assets().find_map(|a| a.malo.clone()).unwrap();
    let found = p
        .query(&Query {
            q: Some(malo.clone()),
            ..Query::default()
        })
        .unwrap();
    assert_eq!(found.items[0].malo.as_deref(), Some(malo.as_str()));
    assert_eq!(
        p.query(&Query {
            limit: Some(501),
            ..Query::default()
        })
        .unwrap_err(),
        QueryError::Limit
    );
    assert_eq!(
        p.query(&Query {
            q: Some("x".repeat(65)),
            ..Query::default()
        })
        .unwrap_err(),
        QueryError::Text
    );
}

#[test]
fn sc_001_ten_thousand_assets_parse_in_under_two_seconds_and_deterministically() {
    let (toml, csv) = demo::generate(10_000, 7);
    assert_eq!(demo::generate(10_000, 7), (toml.clone(), csv.clone()));
    let started = Instant::now();
    let p = parse(&toml, &csv).unwrap();
    assert!(
        started.elapsed().as_secs_f64() < 2.0,
        "{:?}",
        started.elapsed()
    );
    assert_eq!(p.summary().assets, 10_000);
}

/// `UPDATE_DEMO=1 cargo test -p flexpool-portfolio --test it write_demo` rewrites examples/portfolios/demo.
#[test]
fn write_demo() {
    if std::env::var_os("UPDATE_DEMO").is_some() {
        let (toml, csv) = demo::generate(400, 2025);
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/portfolios/demo"
        );
        std::fs::write(format!("{dir}/portfolio.toml"), toml).unwrap();
        std::fs::write(format!("{dir}/assets.csv"), csv).unwrap();
    }
}

mod edge {
    use flexpool_portfolio::edge::{Measure, parse_edge};

    fn demo() -> flexpool_portfolio::Portfolio {
        let (toml, csv) = flexpool_portfolio::demo::generate(400, 7);
        flexpool_portfolio::parse(&toml, &csv).unwrap()
    }

    #[test]
    fn a_valid_edge_file_maps_devices_and_points() {
        let p = demo();
        let text = r#"
[[sunspec]]
id = "inv-1"
asset = "bess-hamburg-1"
host = "10.20.0.11"

[[iec104]]
id = "rtu-1"
host = "10.30.0.5"
common_address = 7
points = [
  { ioa = 3001, asset = "pv-sued-1", quantity = "power", scale = 1000.0 },
  { ioa = 3002, asset = "bess-hamburg-2", quantity = "soc" },
]
"#;
        let e = parse_edge(text, &p).unwrap();
        assert_eq!(
            (e.sunspec[0].port, e.sunspec[0].unit, e.sunspec[0].poll_secs),
            (502, 1, 5)
        );
        let s = &e.iec104[0];
        assert_eq!((s.port, s.common_address, s.poll_secs), (2404, 7, 60));
        assert_eq!(s.points[0].measure, Measure::Power);
        assert!(
            (s.points[1].scale - 1.0).abs() < f64::EPSILON,
            "scale defaults to 1"
        );
    }

    /// asset-edge/SR-006: every mistake in an edge file is reported with its line.
    #[test]
    fn sr_006_every_edge_mistake_is_reported_with_its_line() {
        let p = demo();
        let text = r#"[[sunspec]]
id = "a"
asset = "nope"
host = "10.0.0.1"

[[sunspec]]
id = "b"
asset = "bess-hamburg-1"
host = "10.0.0.1"
port = 70000

[[sunspec]]
id = "c"
asset = "bess-hamburg-2"
host = "10.0.0.1"

[[iec104]]
id = "d"
host = "10.0.0.2"
common_address = 1
points = [
  { ioa = 1, quantity = "power" },
]
"#;
        let problems: Vec<String> = parse_edge(text, &p)
            .unwrap_err()
            .iter()
            .map(ToString::to_string)
            .collect();
        for want in [
            "edge.toml:2: unknown asset nope",
            "edge.toml:7: port 70000 must be 1–65535",
            "edge.toml:13: duplicate device address 10.0.0.1:502 unit 1 (first at line 2)",
            "edge.toml:22: asset is required",
        ] {
            assert!(
                problems.iter().any(|p| p == want),
                "missing {want:?} in {problems:#?}"
            );
        }
        assert_eq!(problems.len(), 4, "one problem per mistake: {problems:#?}");
    }

    #[test]
    fn edge_rules_cover_ids_points_quantities_and_double_reading() {
        let p = demo();
        let text = r#"[[sunspec]]
id = "x"
asset = "bess-hamburg-1"
host = "10.0.0.1"
poll_secs = 0

[[iec104]]
id = "x"
host = "10.0.0.2"
common_address = 0
points = [
  { ioa = 1, asset = "bess-hamburg-1", quantity = "power" },
  { ioa = 1, asset = "pv-sued-1", quantity = "soc" },
  { ioa = 16777216, asset = "pv-sued-1", quantity = "watts", scale = 0.0 },
]

[[iec104]]
id = "y"
host = "has space"
common_address = 2
"#;
        let problems: Vec<String> = parse_edge(text, &p)
            .unwrap_err()
            .iter()
            .map(ToString::to_string)
            .collect();
        for want in [
            "poll_secs 0 must be 1–3600",
            "duplicate connection id x",
            "common_address 0 must be 1–65534",
            "the power of bess-hamburg-1 is already read at line 2",
            "duplicate ioa 1 in station x",
            "asset pv-sued-1 is not a battery",
            "ioa 16777216 must be 1–16777215",
            "quantity \"watts\"",
            "scale 0 must be a finite, non-zero number",
            "host \"has space\" is not a host name or address",
            "a station needs at least one point",
        ] {
            assert!(
                problems.iter().any(|p| p.contains(want)),
                "missing {want:?} in {problems:#?}"
            );
        }
    }
}

#[test]
fn households_and_congestion_points_are_read_and_checked() {
    let toml = TOML.replace("name = \"Owner\"", "name = \"Owner\"\nhousehold = true");
    let header =
        "id,kind,technical_unit,owner,rated_kw,energy_kwh,malo,sr_id,tr_id,congestion_point\n";
    let csv = format!(
        "{header}a1,battery,tu1,o1,8,10,,,,ea1.2026-11.dso.example:cp-17\na2,pv,tu1,o1,5,,,,,ean.871685900012636543\na3,pv,tu1,o1,5,,,,,\n"
    );
    let p = parse(&toml, &csv).unwrap();
    let a1 = p.asset(&AssetId::parse("a1").unwrap()).unwrap();
    assert!(p.in_home(a1));
    assert_eq!(
        a1.congestion_point.as_deref(),
        Some("ea1.2026-11.dso.example:cp-17")
    );
    let a3 = p.asset(&AssetId::parse("a3").unwrap()).unwrap();
    assert_eq!(a3.congestion_point, None);

    // The column is optional, and a business owner is not a household.
    let p = parse(TOML, &format!("{HEADER}a1,pv,tu1,o1,5,,,,\n")).unwrap();
    assert!(!p.in_home(p.asset(&AssetId::parse("a1").unwrap()).unwrap()));

    for bad in [
        "cp-17",
        "ean.123",
        "ea1.2026-1.dso.example:cp",
        "ea1.2026-11.DSO.example:cp",
        "ea1.2026-11.dso.example:",
    ] {
        let problems = parse(TOML, &format!("{header}a1,pv,tu1,o1,5,,,,,{bad}\n")).unwrap_err();
        assert!(
            problems
                .iter()
                .any(|p| p.column == Some("congestion_point")),
            "{bad}: {problems:?}"
        );
    }
}

// ── Fahrplan route (014) ─────────────────────────────────────────────────────────────────────

/// mako's example route (`makod/tests/it/ess_fahrplan.rs`) and a fictitious counterparty.
fn with_route(balance_group: &str, counterparty: &str, area: &str, tso: &str, mp: &str) -> String {
    TOML.replace(
        "[[pool]]\nid = \"p1\"\n",
        &format!(
            "[[pool]]\nid = \"p1\"\n\n[pool.fahrplan]\nbalance_group = \"{balance_group}\"\n\
             counterparty = \"{counterparty}\"\ncontrol_area = \"{area}\"\ntso = \"{tso}\"\n\
             tso_mp_id = \"{mp}\"\n"
        ),
    )
}

/// The valid route with `line` added at its end (line 15).
fn route_with(line: &str) -> String {
    with_route(BK, TRADE, AREA, TSO, MP).replace(
        &format!("tso_mp_id = \"{MP}\"\n"),
        &format!("tso_mp_id = \"{MP}\"\n{line}\n"),
    )
}

/// A service provider's market-partner id (BDEW check digit).
const SUBMITTER: &str = "9900000000029";
const BK: &str = "11XSUEDWESTSTRO8";
const TRADE: &str = "11XFLEXPOOL-TRDF";
const AREA: &str = "10YDE-EON------1";
const TSO: &str = "10XDE-EON-NETZ-C";
const MP: &str = "9900000000011";

/// 014-fahrplan/SR-001: mako's example route loads; a pool without one loads too.
#[test]
fn sr_001_a_valid_route_loads_and_is_optional() {
    let p = parse(&with_route(BK, TRADE, AREA, TSO, MP), HEADER).unwrap();
    let route = p.pools().next().unwrap().fahrplan.clone().unwrap();
    assert_eq!(
        (
            route.sender().as_ref(),
            route.balance_group.as_ref(),
            route.tso.as_ref(),
            route.control_area.as_ref(),
            route.submitter.as_ref(),
        ),
        (BK, BK, TSO, AREA, None)
    );
    assert!(
        parse(TOML, HEADER)
            .unwrap()
            .pools()
            .all(|p| p.fahrplan.is_none())
    );
    let demo = parse(
        include_str!("../../../../examples/portfolios/demo/portfolio.toml"),
        include_str!("../../../../examples/portfolios/demo/assets.csv"),
    )
    .unwrap();
    assert!(demo.pools().all(|p| p.fahrplan.is_some()));
    // 049-ess-sender/SR-002: a service provider transmits; the Bilanzkreis still sends.
    let provided = parse(&route_with(&format!("submitter = \"{SUBMITTER}\"")), HEADER).unwrap();
    let route = provided.pools().next().unwrap().fahrplan.clone().unwrap();
    assert_eq!(
        (
            route.submitter.as_ref().map(AsRef::as_ref),
            route.sender().as_ref()
        ),
        (Some(SUBMITTER), BK)
    );
}

/// 046-train-0-12/SR-002: BDEW gives further balance groups a Y code (BDEW-AWH EIC-Vergabe § 3.5.1);
/// one that is not the route's control area is a Bilanzkreis like any other.
#[test]
fn sr_002_a_y_coded_bilanzkreis_is_accepted() {
    const Y_GROUP: &str = "10YDE-RWENET---I";
    let p = parse(&with_route(Y_GROUP, TRADE, AREA, TSO, MP), HEADER).unwrap();
    let route = p.pools().next().unwrap().fahrplan.clone().unwrap();
    assert_eq!(route.balance_group.as_ref(), Y_GROUP);
    let p = parse(&with_route(BK, Y_GROUP, AREA, TSO, MP), HEADER).unwrap();
    assert_eq!(
        p.pools()
            .next()
            .unwrap()
            .fahrplan
            .clone()
            .unwrap()
            .counterparty
            .as_ref(),
        Y_GROUP
    );
}

/// 014-fahrplan/SR-001, 046-train-0-12/SR-002, 049-ess-sender/SR-001, 049-ess-sender/SR-002: a
/// wrong check character, wrong object type, equal Bilanzkreise, a wrong MP-ID check digit, a
/// `sender` (the balance group sends) and a submitter that is malformed or the TSO's are refused,
/// each naming its line and field.
#[test]
fn sr_001_a_wrong_route_is_refused_with_line_and_field() {
    let cases = [
        (
            with_route("11XSUEDWESTSTRO9", TRADE, AREA, TSO, MP),
            10,
            "fahrplan.balance_group",
        ),
        (
            with_route(AREA, TRADE, AREA, TSO, MP),
            10,
            "fahrplan.balance_group 10YDE-EON------1 is the control area",
        ),
        (
            with_route(BK, AREA, AREA, TSO, MP),
            11,
            "fahrplan.counterparty 10YDE-EON------1 is the control area",
        ),
        (
            with_route(BK, TRADE, TSO, TSO, MP),
            12,
            "fahrplan.control_area",
        ),
        (with_route(BK, TRADE, AREA, AREA, MP), 13, "fahrplan.tso"),
        (
            with_route(BK, TRADE, AREA, TSO, "9900000000012"),
            14,
            "fahrplan.tso_mp_id",
        ),
        (
            with_route(BK, BK, AREA, TSO, MP),
            11,
            "is the pool's own Bilanzkreis",
        ),
        (
            route_with("sender = \"11XFLEXPOOL-ESS5\""),
            15,
            "fahrplan.sender is not a field: the balance group sends",
        ),
        (
            route_with("submitter = \"9900000000012\""),
            15,
            "fahrplan.submitter",
        ),
        (
            route_with(&format!("submitter = \"{MP}\"")),
            15,
            "is the TSO's MP-ID, the schedule's recipient",
        ),
    ];
    for (toml, line, needle) in cases {
        let problems = parse(&toml, HEADER).unwrap_err();
        assert_eq!(problems.len(), 1, "{needle}: {problems:?}");
        let text = problems[0].to_string();
        assert!(
            text.starts_with(&format!("portfolio.toml:{line}:")) && text.contains(needle),
            "{needle} at line {line}: {text}"
        );
    }
    let unknown = with_route(BK, TRADE, AREA, TSO, MP).replace("tso_mp_id", "as4");
    assert!(parse(&unknown, HEADER).is_err());
    // One pass names every problem of a route: a leftover `sender` hides no other.
    let both = route_with("sender = \"11XFLEXPOOL-ESS5\"").replace(MP, "9900000000012");
    let problems: Vec<String> = parse(&both, HEADER)
        .unwrap_err()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(
        problems.iter().any(|p| p.contains("fahrplan.sender")),
        "{problems:?}"
    );
    assert!(
        problems.iter().any(|p| p.contains("fahrplan.tso_mp_id")),
        "{problems:?}"
    );
}

/// 031: a reserve group names the products it is prequalified for; both when it names none.
#[test]
fn reserve_groups_name_their_products() {
    use flexpool_portfolio::ReserveProduct;
    let csv = format!("{HEADER}a1,battery,tu1,o1,100,200,,,\n");
    let p = parse(TOML, &csv).unwrap();
    let rg = p.reserve_groups().next().unwrap();
    assert_eq!(rg.products, [ReserveProduct::Fcr, ReserveProduct::Afrr]);
    let a1 = p.asset(&AssetId::parse("a1").unwrap()).unwrap();
    assert_eq!(p.reserve_group_of(a1).unwrap().id.as_str(), "rg1");
    let fcr = TOML.replace(
        "pool = \"p1\"\n\n[[technical_unit]]",
        "pool = \"p1\"\nproducts = [\"fcr\"]\n\n[[technical_unit]]",
    );
    let p = parse(&fcr, &csv).unwrap();
    assert_eq!(
        p.reserve_groups().next().unwrap().products,
        [ReserveProduct::Fcr]
    );
    let bad = TOML.replace(
        "pool = \"p1\"\n\n[[technical_unit]]",
        "pool = \"p1\"\nproducts = [\"mfrr\"]\n\n[[technical_unit]]",
    );
    let text = parse(&bad, &csv).unwrap_err()[0].to_string();
    assert!(text.contains("unknown product mfrr"), "{text}");
}
