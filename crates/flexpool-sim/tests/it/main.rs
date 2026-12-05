//! Replay tests (002 US-1..3, SC-002, SC-003, SC-005).

#![allow(clippy::unwrap_used, reason = "tests fail loudly")]

use std::str::FromStr;
use std::time::Instant;

use flexpool_core::{BusinessDay, EurPerMwh};
use flexpool_rules::RuleBook;
use flexpool_sim::import::day_ahead_csv;
use flexpool_sim::{EventKind, Replay, Scenario, Series};
use rust_decimal::Decimal;
use time::macros::{date, datetime};

fn eur(s: &str) -> EurPerMwh {
    EurPerMwh::new(Decimal::from_str(s).unwrap())
}

fn demo(day: &str) -> Scenario {
    Scenario::parse(&format!(
        "name = \"t\"\nday = \"{day}\"\n[market]\nsource = \"synthetic\"\nseed = 7\n"
    ))
    .unwrap()
}

// ── US-3: no look-ahead ───────────────────────────────────────────────────

#[test]
fn a_view_before_knowledge_refuses_with_look_ahead() {
    let mut s = Series::new();
    let q = datetime!(2025-10-01 22:00 UTC);
    s.insert(q, 15, eur("50"), datetime!(2025-10-01 10:57 UTC))
        .unwrap();
    let err = s.at(datetime!(2025-10-01 10:00 UTC)).get(q).unwrap_err();
    assert_eq!(err.known_at, datetime!(2025-10-01 10:57 UTC));
    assert_eq!(
        s.at(datetime!(2025-10-01 11:00 UTC))
            .get(q)
            .unwrap()
            .unwrap()
            .value,
        eur("50")
    );
}

#[test]
fn revisions_switch_at_their_knowledge_instant_and_history_only_grows() {
    let mut s = Series::new();
    let q = datetime!(2025-10-01 22:00 UTC);
    s.insert(q, 15, eur("50"), datetime!(2025-10-01 10:00 UTC))
        .unwrap();
    s.insert(q, 15, eur("55"), datetime!(2025-10-01 12:00 UTC))
        .unwrap();
    assert!(
        s.insert(q, 15, eur("60"), datetime!(2025-10-01 11:00 UTC))
            .is_err()
    );
    assert_eq!(
        s.at(datetime!(2025-10-01 11:00 UTC))
            .get(q)
            .unwrap()
            .unwrap()
            .revision,
        0
    );
    assert_eq!(
        s.at(datetime!(2025-10-01 12:00 UTC))
            .get(q)
            .unwrap()
            .unwrap()
            .value,
        eur("55")
    );
}

#[test]
fn sc_003_range_lists_only_known_versions() {
    let mut s = Series::new();
    s.insert(
        datetime!(2025-10-01 22:00 UTC),
        15,
        eur("1"),
        datetime!(2025-10-01 10:00 UTC),
    )
    .unwrap();
    s.insert(
        datetime!(2025-10-01 22:15 UTC),
        15,
        eur("2"),
        datetime!(2025-10-01 13:00 UTC),
    )
    .unwrap();
    let view = s.at(datetime!(2025-10-01 12:00 UTC));
    let r = view.range(
        datetime!(2025-10-01 22:00 UTC),
        datetime!(2025-10-02 22:00 UTC),
    );
    assert_eq!(r.len(), 1);
    assert!(r.iter().all(|o| o.known_at <= view.instant()));
}

// ── US-1 / US-2: replay ───────────────────────────────────────────────────

#[test]
fn prices_appear_only_after_publication() {
    let mut r = Replay::new(demo("2025-10-02"), RuleBook::bundled().unwrap(), None).unwrap();
    assert!(r.day_ahead().is_none());
    // 10:00 → day-ahead gate (12:00 CEST) → publication (12:57 CEST).
    let first = r.clock_mut().advance_next();
    assert_eq!(first[0].kind, EventKind::GateClosed("da.gate".into()));
    assert_eq!(r.clock().now(), datetime!(2025-10-01 10:00 UTC));
    assert!(r.day_ahead().is_none());
    r.clock_mut().advance_next();
    let da = r.day_ahead().unwrap();
    assert_eq!((da.mtu_minutes, da.prices.len()), (15, 96));
}

#[test]
fn before_the_go_live_the_day_is_hourly() {
    let mut r = Replay::new(demo("2025-09-30"), RuleBook::bundled().unwrap(), None).unwrap();
    r.clock_mut()
        .advance_to(datetime!(2025-09-29 12:00 UTC))
        .unwrap();
    let da = r.day_ahead().unwrap();
    assert_eq!((da.mtu_minutes, da.prices.len()), (60, 24));
}

#[test]
fn the_clock_refuses_to_go_backwards_and_stops_at_the_end() {
    let mut r = Replay::new(demo("2025-10-02"), RuleBook::bundled().unwrap(), None).unwrap();
    assert!(
        r.clock_mut()
            .advance_to(datetime!(2025-01-01 00:00 UTC))
            .is_err()
    );
    r.clock_mut()
        .advance_to(datetime!(2030-01-01 00:00 UTC))
        .unwrap();
    assert!(r.clock().finished());
    assert_eq!(r.clock().now(), datetime!(2025-10-02 22:00 UTC));
}

#[test]
fn sc_005_and_sc_002_runs_are_identical_and_fast() {
    let started = Instant::now();
    let a = Replay::new(demo("2025-10-02"), RuleBook::bundled().unwrap(), None)
        .unwrap()
        .run_to_end();
    let b = Replay::new(demo("2025-10-02"), RuleBook::bundled().unwrap(), None)
        .unwrap()
        .run_to_end();
    assert_eq!(a, b);
    assert!(started.elapsed().as_secs_f64() < 1.0);
    assert!(
        a.contains("96 intervals") && a.contains("gate closed  ida3.gate"),
        "{a}"
    );
}

#[test]
fn synthetic_days_are_plausible_and_some_seeds_go_negative() {
    let rules = RuleBook::bundled().unwrap();
    let (step, _) = rules
        .granularity("da.price-granularity", date!(2026 - 06 - 07))
        .unwrap();
    let day = BusinessDay::new(date!(2026 - 06 - 07)).unwrap();
    let limits = (eur("-500"), eur("4000"));
    let negative_days = (0..50)
        .filter(|seed| {
            flexpool_sim::synthetic::day_ahead(&day, 15, *seed, step, limits)
                .iter()
                .any(|(_, p)| p.value().is_sign_negative())
        })
        .count();
    assert!(
        (3..=30).contains(&negative_days),
        "{negative_days} of 50 seeds negative"
    );
}

#[test]
fn a_dst_day_has_92_intervals() {
    let mut r = Replay::new(demo("2026-03-29"), RuleBook::bundled().unwrap(), None).unwrap();
    r.clock_mut()
        .advance_to(datetime!(2026-03-28 12:00 UTC))
        .unwrap();
    assert_eq!(r.day_ahead().unwrap().prices.len(), 92);
}

// ── US-2: scenario problems ───────────────────────────────────────────────

#[test]
fn scenario_problems_are_all_reported() {
    let problems = Scenario::parse("name = \"x\"\nday = \"2025-13-40\"\n[market]\nsource = \"file\"\n[clock]\nstart = \"tomorrow\"\n").unwrap_err();
    let locations: Vec<_> = problems.iter().map(|p| p.location.as_str()).collect();
    assert!(
        locations.contains(&"day")
            && locations.contains(&"market.file")
            && locations.contains(&"clock.start"),
        "{problems:?}"
    );
    let unknown = Scenario::parse("name = \"x\"\nbogus = 1\n").unwrap_err();
    assert!(
        unknown
            .iter()
            .any(|p| p.location == "bogus" && p.message == "unknown key"),
        "{unknown:?}"
    );
}

// ── market-replay/SR-002: strict import ─────────────────────────────────────────────────

fn csv_day(skip: Option<usize>, override_price: Option<(usize, &str)>) -> String {
    let day = BusinessDay::new(date!(2025 - 10 - 02)).unwrap();
    let mut out = String::from("start_utc,price_eur_mwh\n");
    for (i, q) in day.quarters().enumerate() {
        if Some(i) == skip {
            continue;
        }
        let price = override_price
            .filter(|(j, _)| *j == i)
            .map_or("80.50", |(_, p)| p);
        out.push_str(&format!(
            "{},{price}\n",
            q.start()
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap()
        ));
    }
    out
}

/// market-replay/SR-002: a missing quarter is refused, naming it.
#[test]
fn sr_002_a_missing_quarter_is_refused_naming_it() {
    let day = BusinessDay::new(date!(2025 - 10 - 02)).unwrap();
    let problems = day_ahead_csv(
        &csv_day(Some(40), None),
        &day,
        15,
        (eur("-500"), eur("4000")),
    )
    .unwrap_err();
    assert_eq!(problems.len(), 1);
    assert!(
        problems[0]
            .message
            .contains("missing interval 2025-10-02 8:00:00.0 +00:00:00"),
        "{problems:?}"
    );
}

/// market-replay/SR-002: out-of-limit and unparseable values are refused with lines.
#[test]
fn sr_002_out_of_limit_and_garbage_values_are_refused_with_lines() {
    let day = BusinessDay::new(date!(2025 - 10 - 02)).unwrap();
    let problems = day_ahead_csv(
        &csv_day(None, Some((3, "5000"))),
        &day,
        15,
        (eur("-500"), eur("4000")),
    )
    .unwrap_err();
    assert_eq!(problems[0].line, 5);
    assert!(
        problems[0].message.contains("outside the limits"),
        "{problems:?}"
    );
    let mut dup = csv_day(None, Some((3, "abc")));
    dup.push_str("2025-10-01T22:00:00Z,1\n");
    let problems = day_ahead_csv(&dup, &day, 15, (eur("-500"), eur("4000"))).unwrap_err();
    // The unparseable row also leaves its quarter missing: three problems, each reported.
    assert_eq!(problems.len(), 3, "{problems:?}");
    assert!(
        problems
            .iter()
            .any(|p| p.line == 5 && p.message.contains("not a decimal"))
    );
    assert!(problems.iter().any(|p| p.message.contains("duplicate")));
    assert!(
        problems
            .iter()
            .any(|p| p.message.contains("missing interval"))
    );
}

#[test]
fn a_valid_file_replays() {
    let scenario = Scenario::parse(
        "name = \"f\"\nday = \"2025-10-02\"\n[market]\nsource = \"file\"\nfile = \"d.csv\"\n",
    )
    .unwrap();
    let mut r = Replay::new(
        scenario,
        RuleBook::bundled().unwrap(),
        Some(&csv_day(None, None)),
    )
    .unwrap();
    r.clock_mut()
        .advance_to(datetime!(2025-10-01 11:00 UTC))
        .unwrap();
    assert!(
        r.day_ahead()
            .unwrap()
            .prices
            .iter()
            .all(|o| o.value == eur("80.50"))
    );
}

#[test]
fn faults_are_parsed_and_every_mistake_in_them_is_reported() {
    let head = "name = \"f\"\nday = \"2025-10-02\"\n[market]\nsource = \"synthetic\"\nseed = 1\n";
    let ok = format!(
        "{head}[[fault]]\nasset = \"bess-1\"\nkind = \"offline\"\nfrom = \"2025-10-02T12:00:00+02:00\"\nto = \"2025-10-02T13:00:00+02:00\"\n"
    );
    let s = Scenario::parse(&ok).unwrap();
    assert_eq!(s.faults.len(), 1);
    assert_eq!(
        s.faults[0].kind,
        flexpool_telemetry::sim::FaultKind::Offline
    );
    assert_eq!(s.faults[0].to - s.faults[0].from, 3600);

    let bad = format!(
        "{head}[[fault]]\nasset = \"bess-1\"\nkind = \"melted\"\nfrom = \"2025-10-02T13:00:00+02:00\"\nto = \"2025-10-02T12:00:00+02:00\"\ncolour = 1\n[[fault]]\nkind = \"stuck\"\nfrom = \"noon\"\nto = \"2025-10-02T13:00:00+02:00\"\n"
    );
    let problems: Vec<String> = Scenario::parse(&bad)
        .unwrap_err()
        .iter()
        .map(ToString::to_string)
        .collect();
    for want in [
        "fault[1].colour: unknown key",
        "fault[1].kind: \"melted\"",
        "fault[1].to: must be after from",
        "fault[2].asset: required",
        "fault[2].from: \"noon\"",
    ] {
        assert!(
            problems.iter().any(|p| p.starts_with(want)),
            "missing {want:?} in {problems:#?}"
        );
    }
}

#[test]
fn tso_gaps_are_parsed_and_their_mistakes_reported() {
    let head = "name = \"g\"\nday = \"2025-10-02\"\n[market]\nsource = \"synthetic\"\nseed = 1\n";
    let ok = format!(
        "{head}[[tso_gap]]\ngroup = \"nord-rg1\"\nfrom = \"2025-10-02T19:10:00+02:00\"\nto = \"2025-10-02T19:10:45+02:00\"\n"
    );
    let s = Scenario::parse(&ok).unwrap();
    assert_eq!(s.tso_gaps.len(), 1);
    assert_eq!(s.tso_gaps[0].group, "nord-rg1");
    assert_eq!(s.tso_gaps[0].to - s.tso_gaps[0].from, 45);

    let bad = format!(
        "{head}[[tso_gap]]\nfrom = \"2025-10-02T19:10:00+02:00\"\nto = \"2025-10-02T19:00:00+02:00\"\nwhy = 1\n"
    );
    let problems: Vec<String> = Scenario::parse(&bad)
        .unwrap_err()
        .iter()
        .map(ToString::to_string)
        .collect();
    for want in [
        "tso_gap[1].why: unknown key",
        "tso_gap[1].group: required",
        "tso_gap[1].to: must be after from",
    ] {
        assert!(
            problems.iter().any(|p| p.starts_with(want)),
            "missing {want:?} in {problems:#?}"
        );
    }
}

const DSO_BASE: &str =
    "name = \"x\"\nday = \"2025-10-02\"\n[market]\nsource = \"synthetic\"\nseed = 7\n";

#[test]
fn a_scenario_plays_a_grid_operator() {
    let s = Scenario::parse(&format!(
        "{DSO_BASE}[dso]\ncongestion_point = \"ea1.2026-11.netz-nord.example:cp-hh-nord\"\nrequest_at = \"2025-10-01T16:00:00+02:00\"\nisps = [69, 76]\nmin_kw = -400\nmax_kw = -100\ndispute_isp = 72\n"
    ))
    .unwrap();
    let dso = s.dso.unwrap();
    assert_eq!(
        (dso.isps, dso.min_kw, dso.max_kw, dso.dispute_isp),
        ((69, 76), -400, -100, Some(72))
    );
    assert!(Scenario::parse(DSO_BASE).unwrap().dso.is_none(), "optional");
}

#[test]
fn a_grid_operator_band_has_one_direction_and_fits_the_day() {
    let bad = |table: &str| {
        Scenario::parse(&format!("{DSO_BASE}[dso]\n{table}"))
            .unwrap_err()
            .into_iter()
            .map(|p| p.location)
            .collect::<Vec<_>>()
    };
    let ok = "congestion_point = \"ea1.2026-11.n.example:cp\"\nrequest_at = \"2025-10-01T16:00:00+02:00\"\n";
    assert!(
        bad(&format!(
            "{ok}isps = [69, 76]\nmin_kw = -100\nmax_kw = 100\n"
        ))
        .contains(&"dso.max_kw".to_owned()),
        "across zero"
    );
    assert!(
        bad(&format!("{ok}isps = [69, 97]\nmin_kw = -100\nmax_kw = 0\n"))
            .contains(&"dso.isps".to_owned()),
        "beyond the day"
    );
    assert!(
        bad(&format!(
            "{ok}isps = [69, 76]\nmin_kw = -100\nmax_kw = 0\ndispute_isp = 80\n"
        ))
        .contains(&"dso.dispute_isp".to_owned())
    );
    assert!(bad("congestion_point = \"cp-1\"\nrequest_at = \"2025-10-01T16:00:00+02:00\"\nisps = [1, 2]\nmin_kw = 0\nmax_kw = 10\n").contains(&"dso.congestion_point".to_owned()));
    assert!(bad("congestion_point = \"ea1.2026-11.n.example:cp\"\nrequest_at = \"2025-09-01T16:00:00+02:00\"\nisps = [1, 2]\nmin_kw = 0\nmax_kw = 10\n").contains(&"dso.request_at".to_owned()), "outside the clock");
    assert!(
        bad(&format!(
            "{ok}isps = [1, 2]\nmin_kw = 0\nmax_kw = 10\nwhen = 1\n"
        ))
        .contains(&"dso.when".to_owned()),
        "unknown key"
    );
}

/// 030: IDA1 results exist for a synthetic day, on the day-ahead grid, differ from it, are
/// deterministic for the seed, and are unknown before their publication — history included.
#[test]
fn ida1_results_are_known_only_from_their_publication() {
    let r = Replay::new(demo("2025-10-02"), RuleBook::bundled().unwrap(), None).unwrap();
    let day = *r.business_day();
    let at = r.ida1_publication().unwrap();
    assert_eq!(at, datetime!(2025-10-01 15:20 +02:00));
    let before = r.ida1_series().at(at - time::Duration::seconds(1));
    assert!(before.range(day.start(), day.end()).is_empty());
    let ida = r.ida1_series().at(at).range(day.start(), day.end());
    let da = r.series().at(at).range(day.start(), day.end());
    assert_eq!(ida.len(), 96);
    assert_eq!(da.len(), 96);
    assert!(ida.iter().zip(&da).any(|(i, d)| i.value != d.value));
    // The day before is history, known from its own publication.
    let yesterday = BusinessDay::new(date!(2025 - 10 - 01)).unwrap();
    assert_eq!(
        r.ida1_series()
            .at(at)
            .range(yesterday.start(), yesterday.end())
            .len(),
        96
    );
    let again = Replay::new(demo("2025-10-02"), RuleBook::bundled().unwrap(), None).unwrap();
    let same = again.ida1_series().at(at).range(day.start(), day.end());
    assert!(ida.iter().zip(&same).all(|(a, b)| a.value == b.value));
}

/// 031: six 4-hour blocks from local midnight; the first one lasts 3 or 5 hours on clock-change
/// days.
#[test]
fn balancing_blocks_follow_the_berlin_day() {
    use flexpool_sim::synthetic::blocks;
    let len = |d| {
        let day = BusinessDay::new(d).unwrap();
        let b = blocks(&day);
        assert_eq!(b.len(), 6);
        assert_eq!(b[0], day.start());
        (b[1] - b[0]).whole_hours()
    };
    assert_eq!(len(date!(2025 - 10 - 02)), 4);
    assert_eq!(len(date!(2026 - 03 - 29)), 3);
    assert_eq!(len(date!(2025 - 10 - 26)), 5);
}

/// 031: capacity clearing prices per product and block, FCR known from its results and aFRR from
/// its own, deterministic for the seed, never negative, with history.
#[test]
fn capacity_results_are_known_only_from_their_publication() {
    let r = Replay::new(demo("2025-10-02"), RuleBook::bundled().unwrap(), None).unwrap();
    let day = *r.business_day();
    let [fcr, pos, neg] = r.capacity_series();
    let fcr_at = datetime!(2025-10-01 08:30 +02:00);
    let afrr_at = datetime!(2025-10-01 09:30 +02:00);
    assert!(
        fcr.at(fcr_at - time::Duration::seconds(1))
            .range(day.start(), day.end())
            .is_empty()
    );
    assert_eq!(fcr.at(fcr_at).range(day.start(), day.end()).len(), 6);
    assert!(pos.at(fcr_at).range(day.start(), day.end()).is_empty());
    for s in [fcr, pos, neg] {
        let v = s.at(afrr_at).range(day.start(), day.end());
        assert_eq!(v.len(), 6);
        assert!(v.iter().all(|o| !o.value.value().is_sign_negative()));
        assert_eq!(v[0].minutes, 240);
    }
    let yesterday = BusinessDay::new(date!(2025 - 10 - 01)).unwrap();
    assert_eq!(
        fcr.at(fcr_at)
            .range(yesterday.start(), yesterday.end())
            .len(),
        6
    );
    let again = Replay::new(demo("2025-10-02"), RuleBook::bundled().unwrap(), None).unwrap();
    let same = again.capacity_series()[1]
        .at(afrr_at)
        .range(day.start(), day.end());
    let first = pos.at(afrr_at).range(day.start(), day.end());
    assert!(first.iter().zip(&same).all(|(a, b)| a.value == b.value));
    let events: Vec<String> = r
        .clock()
        .events()
        .iter()
        .map(|e| format!("{:?}", e.kind))
        .collect();
    assert!(events.iter().any(|e| e.contains("fcr.results")));
    assert!(events.iter().any(|e| e.contains("afrr.gate")));
}
