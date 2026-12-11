//! Replay tests (002 US-1..3, SC-002, SC-003, SC-005).

#![allow(clippy::unwrap_used, reason = "tests fail loudly")]

use std::str::FromStr;
use std::time::Instant;

use flexpool_core::{BusinessDay, EurPerMwh};
use flexpool_rules::{Ida, RuleBook};
use flexpool_sim::import::{Auction, DayPrices, ImportProblem, PriceFile, to_csv};
use flexpool_sim::{EventKind, Files, Replay, Scenario, Series};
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
    let mut r = Replay::new(
        demo("2025-10-02"),
        RuleBook::bundled().unwrap(),
        &Files::default(),
    )
    .unwrap();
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
    let mut r = Replay::new(
        demo("2025-09-30"),
        RuleBook::bundled().unwrap(),
        &Files::default(),
    )
    .unwrap();
    r.clock_mut()
        .advance_to(datetime!(2025-09-29 12:00 UTC))
        .unwrap();
    let da = r.day_ahead().unwrap();
    assert_eq!((da.mtu_minutes, da.prices.len()), (60, 24));
}

#[test]
fn the_clock_refuses_to_go_backwards_and_stops_at_the_end() {
    let mut r = Replay::new(
        demo("2025-10-02"),
        RuleBook::bundled().unwrap(),
        &Files::default(),
    )
    .unwrap();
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
    let a = Replay::new(
        demo("2025-10-02"),
        RuleBook::bundled().unwrap(),
        &Files::default(),
    )
    .unwrap()
    .run_to_end();
    let b = Replay::new(
        demo("2025-10-02"),
        RuleBook::bundled().unwrap(),
        &Files::default(),
    )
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
    let mut r = Replay::new(
        demo("2026-03-29"),
        RuleBook::bundled().unwrap(),
        &Files::default(),
    )
    .unwrap();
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

const LIMITS: (&str, &str) = ("-500", "4000");

/// One day of a file, as the replay takes it.
fn taken(
    file: Result<PriceFile, Vec<ImportProblem>>,
    minutes: u16,
    (lo, hi): (&str, &str),
) -> Result<DayPrices, Vec<ImportProblem>> {
    let day = BusinessDay::new(date!(2025 - 10 - 02)).unwrap();
    let file = file?;
    file.day(&day, day.start(), minutes, (eur(lo), eur(hi)))?
        .ok_or_else(|| file.without(&day, minutes))
}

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
    let problems = taken(PriceFile::csv(&csv_day(Some(40), None)), 15, LIMITS).unwrap_err();
    assert_eq!(problems.len(), 1);
    assert!(
        problems[0]
            .message
            .contains("missing interval 2025-10-02T08:00:00Z of 2025-10-02"),
        "{problems:?}"
    );
}

/// market-replay/SR-002: out-of-limit and unparseable values are refused with lines.
#[test]
fn sr_002_out_of_limit_and_garbage_values_are_refused_with_lines() {
    let refused = |text: &str| taken(PriceFile::csv(text), 15, LIMITS).unwrap_err();
    let problems = refused(&csv_day(None, Some((3, "5000"))));
    assert_eq!(problems[0].line, Some(5));
    assert!(
        problems[0].message.contains("outside the limits"),
        "{problems:?}"
    );
    let problems = refused(&csv_day(None, Some((3, "abc"))));
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(
        problems[0].to_string(),
        "line 5: \"abc\" is not a decimal price"
    );
    let mut dup = csv_day(Some(95), None);
    dup.push_str("2025-10-01T22:00:00Z,1\n2025-10-02T21:50:00Z,1\n");
    let problems: Vec<String> = refused(&dup).iter().map(ToString::to_string).collect();
    assert_eq!(
        problems,
        [
            "line 97: duplicate interval 2025-10-01T22:00:00Z",
            "line 98: 2025-10-02T21:50:00Z is not a 15-minute interval of 2025-10-02",
            "missing interval 2025-10-02T21:45:00Z of 2025-10-02",
        ]
    );
    // A file of other days says which it holds.
    let other = "start_utc,price_eur_mwh\n2025-10-03T22:00:00Z,1\n";
    assert_eq!(
        refused(other)[0].to_string(),
        "no prices for 2025-10-02; the file holds 2025-10-04"
    );
}

/// The strict CSV of `days` consecutive days up to and including `last`, each at its own rules'
/// market time unit: 100 plus the day of the month, plus the hour.
fn many_days(last: time::Date, days: i64) -> String {
    let rules = RuleBook::bundled().unwrap();
    let mut rows = Vec::new();
    for back in (0..days).rev() {
        let date = last - time::Duration::days(back);
        let d = BusinessDay::new(date).unwrap();
        let step = time::Duration::minutes(i64::from(rules.da_mtu(date).unwrap().0));
        let mut t = d.start();
        while t < d.end() {
            rows.push((t, eur(&format!("{}.5", 100 + u32::from(date.day())))));
            t += step;
        }
    }
    to_csv(&rows)
}

fn replay_file(text: &str) -> Result<Replay, flexpool_sim::replay::ReplayError> {
    let scenario =
        "name = \"f\"\nday = \"2025-10-02\"\n[market]\nsource = \"file\"\nfile = \"d.csv\"\n";
    Replay::new(
        Scenario::parse(scenario).unwrap(),
        RuleBook::bundled().unwrap(),
        &Files {
            day_ahead: Some(text),
            ..Files::default()
        },
    )
}

/// 044 US2: the days before the replayed one are its history, each under its own rules (hourly
/// until 2025-09-30) and known from its own publication; at most 60 of them.
#[test]
fn the_days_before_are_the_history() {
    let r = replay_file(&many_days(date!(2025 - 10 - 02), 31)).unwrap();
    assert_eq!(r.history_days(), 30);
    let at = |t| r.series().at(t);
    let d = BusinessDay::new(date!(2025 - 10 - 01)).unwrap();
    let published = datetime!(2025-09-30 12:00 UTC);
    assert_eq!(at(published).range(d.start(), d.end()).len(), 96);
    let before = at(datetime!(2025-09-30 08:00 UTC));
    assert!(
        before.range(d.start(), d.end()).is_empty(),
        "not known before its own publication"
    );
    let hourly = BusinessDay::new(date!(2025 - 09 - 30)).unwrap();
    assert_eq!(before.range(hourly.start(), hourly.end()).len(), 24);
    let long = replay_file(&many_days(date!(2025 - 10 - 02), 70)).unwrap();
    assert_eq!(long.history_days(), 60);
    // An absent day ends the history.
    let text = many_days(date!(2025 - 10 - 02), 31);
    let gone = BusinessDay::new(date!(2025 - 09 - 20)).unwrap();
    let without: String = text
        .lines()
        .filter(|l| {
            let t = time::OffsetDateTime::parse(
                l.split(',').next().unwrap(),
                &time::format_description::well_known::Rfc3339,
            );
            !t.is_ok_and(|t| t >= gone.start() && t < gone.end())
        })
        .map(|l| format!("{l}\n"))
        .collect();
    assert_eq!(replay_file(&without).unwrap().history_days(), 11);
}

/// 044-real-price-forecasts/SR-002: an earlier day that is there in part is refused, naming the
/// interval: no history with a hole in it.
#[test]
fn sr_002_a_partial_earlier_day_is_refused() {
    let text = many_days(date!(2025 - 10 - 02), 10);
    let holed = text.replace("2025-09-25T10:00:00Z,125.5\n", "");
    assert_ne!(text, holed);
    let e = replay_file(&holed).unwrap_err().to_string();
    assert_eq!(
        e,
        "data file: missing interval 2025-09-25T10:00:00Z of 2025-09-25"
    );
}

/// 044-real-price-forecasts/SR-001: a file's days after the replayed one are never in any view.
#[test]
fn sr_001_later_days_of_a_file_are_never_read() {
    let r = replay_file(&many_days(date!(2025 - 10 - 05), 13)).unwrap();
    assert_eq!(r.history_days(), 9);
    let end = r.business_day().end();
    let ever = r.series().at(datetime!(2030-01-01 00:00 UTC));
    assert!(
        ever.range(end, end + time::Duration::days(30)).is_empty(),
        "no price after the replayed day"
    );
    assert_eq!(
        r.run_to_end(),
        replay_file(&many_days(date!(2025 - 10 - 02), 10))
            .unwrap()
            .run_to_end()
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
        &Files {
            day_ahead: Some(&csv_day(None, None)),
            ..Files::default()
        },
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

/// 045-intraday-auctions/SR-005: a synthetic day has every intraday auction on the day-ahead grid,
/// each unknown before its results, history included; IDA3 trades from noon.
#[test]
fn intraday_results_are_known_only_from_their_publication() {
    let r = Replay::new(
        demo("2025-10-02"),
        RuleBook::bundled().unwrap(),
        &Files::default(),
    )
    .unwrap();
    let day = *r.business_day();
    let yesterday = BusinessDay::new(date!(2025 - 10 - 01)).unwrap();
    for (auction, results, units) in [
        (Ida::First, datetime!(2025-10-01 15:20 +02:00), 96),
        (Ida::Second, datetime!(2025-10-01 22:20 +02:00), 96),
        (Ida::Third, datetime!(2025-10-02 10:20 +02:00), 48),
    ] {
        assert!(r.offers(auction));
        let series = r.auctions().ida(auction);
        let before = series.at(results - time::Duration::seconds(1));
        assert!(before.range(day.start(), day.end()).is_empty());
        let view = series.at(results);
        let ida = view.range(day.start(), day.end());
        assert_eq!(ida.len(), units);
        assert_eq!(view.range(yesterday.start(), yesterday.end()).len(), units);
        let da = r.series().at(results).range(ida[0].start, day.end());
        assert_eq!(da.len(), units);
        assert!(ida.iter().zip(&da).any(|(i, d)| i.value != d.value));
        assert!(
            r.clock()
                .events()
                .iter()
                .any(|e| format!("{:?}", e.kind).contains(&format!("{}.prices", auction.name())))
        );
    }
}

/// A scenario over files: `da.csv`, and IDA1 and IDA3 where given.
fn replay_ida(ida1: &str, ida3: &str) -> Result<Replay, flexpool_sim::replay::ReplayError> {
    let scenario = "name = \"f\"\nday = \"2025-10-02\"\n[market]\nsource = \"file\"\nfile = \"d.csv\"\nida1 = \"i1.csv\"\nida3 = \"i3.csv\"\n";
    Replay::new(
        Scenario::parse(scenario).unwrap(),
        RuleBook::bundled().unwrap(),
        &Files {
            day_ahead: Some(&many_days(date!(2025 - 10 - 02), 3)),
            intraday: [Some(ida1), None, Some(ida3)],
        },
    )
}

/// 045: a day a file does not hold is a cancelled auction, also in the history; an auction without
/// a file is not offered; a whole-day IDA3 file counts from noon.
#[test]
fn a_day_missing_from_an_intraday_file_is_a_cancelled_auction() {
    let yesterday = many_days(date!(2025 - 10 - 01), 1);
    let r = replay_ida(&yesterday, &many_days(date!(2025 - 10 - 02), 1)).unwrap();
    assert!(r.offers(Ida::First) && !r.offers(Ida::Second) && r.offers(Ida::Third));
    let ever = datetime!(2030-01-01 00:00 UTC);
    let day = *r.business_day();
    let held = |a: Ida, from, to| r.auctions().ida(a).at(ever).range(from, to).len();
    assert_eq!(held(Ida::First, day.start(), day.end()), 0, "cancelled");
    let before = BusinessDay::new(date!(2025 - 10 - 01)).unwrap();
    assert_eq!(held(Ida::First, before.start(), before.end()), 96);
    assert_eq!(held(Ida::Third, day.start(), day.end()), 48);
    assert_eq!(
        held(Ida::Third, before.start(), before.end()),
        0,
        "cancelled"
    );
    let kinds: Vec<String> = r
        .clock()
        .events()
        .iter()
        .map(|e| format!("{:?}", e.kind))
        .collect();
    assert!(!kinds.iter().any(|k| k.contains("ida1.prices")));
    assert!(kinds.iter().any(|k| k.contains("ida3.prices")));
}

/// 045-intraday-auctions/SR-006: an auction held in part is refused, naming it and the interval.
#[test]
fn sr_006_an_auction_held_in_part_is_refused() {
    let whole = many_days(date!(2025 - 10 - 02), 1);
    let holed = whole.replace("2025-10-02T10:15:00Z,102.5\n", "");
    assert_ne!(whole, holed);
    let e = replay_ida(&whole, &holed).unwrap_err().to_string();
    assert_eq!(
        e,
        "data file: ida3: missing interval 2025-10-02T10:15:00Z of 2025-10-02"
    );
    // Before noon IDA3 trades nothing, so nothing is missed there.
    assert!(replay_ida(&whole, &whole.replace("2025-10-02T06:15:00Z,102.5\n", "")).is_ok());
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
    let r = Replay::new(
        demo("2025-10-02"),
        RuleBook::bundled().unwrap(),
        &Files::default(),
    )
    .unwrap();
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
    let again = Replay::new(
        demo("2025-10-02"),
        RuleBook::bundled().unwrap(),
        &Files::default(),
    )
    .unwrap();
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

// ── 041: ENTSO-E A44 documents ─────────────────────────────────────────────

/// An A44 document for delivery day 2025-10-02 (Berlin), as the platform writes it: the SDAC
/// series (sequence 1), the second auction (sequence 2) and IDA1 (sequence 1 again, of an intraday
/// contract), all quarter-hourly, curve A03 (a repeated price is omitted and carried). `gap` leaves out a position of the SDAC series and
/// ends its Period early, so the last quarter has no price.
fn a44(gap: bool) -> String {
    let series = |contract: &str, seq: u32, base: i32| {
        let mut points = String::new();
        for pos in 1..=96u32 {
            // Positions 11 and 12 repeat position 10's price: A03 omits them.
            if pos == 11 || pos == 12 || (gap && pos == 96) {
                continue;
            }
            let p = i64::from(base) + i64::from(pos.min(10)) + i64::from(pos / 13);
            points.push_str(&format!(
                "<Point><position>{pos}</position><price.amount>{p}.25</price.amount></Point>"
            ));
        }
        let end = if gap {
            "2025-10-02T21:45Z"
        } else {
            "2025-10-02T22:00Z"
        };
        format!(
            "<TimeSeries><mRID>{seq}</mRID><auction.type>A01</auction.type>\
             <businessType>A62</businessType>\
             <in_Domain.mRID codingScheme=\"A01\">10Y1001A1001A82H</in_Domain.mRID>\
             <out_Domain.mRID codingScheme=\"A01\">10Y1001A1001A82H</out_Domain.mRID>\
             <contract_MarketAgreement.type>{contract}</contract_MarketAgreement.type>\
             <classificationSequence_AttributeInstanceComponent.position>{seq}</classificationSequence_AttributeInstanceComponent.position>\
             <currency_Unit.name>EUR</currency_Unit.name><price_Measure_Unit.name>MWH</price_Measure_Unit.name>\
             <curveType>A03</curveType>\
             <Period><timeInterval><start>2025-10-01T22:00Z</start><end>{end}</end></timeInterval>\
             <resolution>PT15M</resolution>{points}</Period></TimeSeries>"
        )
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
         <Publication_MarketDocument xmlns=\"urn:iec62325.351:tc57wg16:451-3:publicationdocument:7:3\">\
         <mRID>a44-test</mRID><revisionNumber>1</revisionNumber><type>A44</type>\
         <sender_MarketParticipant.mRID codingScheme=\"A01\">10X1001A1001A450</sender_MarketParticipant.mRID>\
         <sender_MarketParticipant.marketRole.type>A32</sender_MarketParticipant.marketRole.type>\
         <receiver_MarketParticipant.mRID codingScheme=\"A01\">10X1001A1001A450</receiver_MarketParticipant.mRID>\
         <receiver_MarketParticipant.marketRole.type>A33</receiver_MarketParticipant.marketRole.type>\
         <createdDateTime>2025-10-01T11:00:00Z</createdDateTime>\
         <period.timeInterval><start>2025-10-01T22:00Z</start><end>2025-10-02T22:00Z</end></period.timeInterval>\
         {}{}{}</Publication_MarketDocument>",
        series("A01", 1, 80),
        series("A01", 2, 90),
        series("A07", 1, 200)
    )
}

/// 041-entsoe-prices/SR-003: the day-ahead coupling is taken alone.
#[test]
fn a44_sdac_is_taken_alone_and_carries_a03_repeats() {
    let rows = taken(PriceFile::a44(&a44(false), Auction::Sdac), 15, LIMITS).unwrap();
    assert_eq!(rows.len(), 96);
    assert_eq!(rows[0], (datetime!(2025-10-01 22:00 UTC), eur("81.25")));
    // Positions 11 and 12 were omitted: A03 carries position 10's price, exactly.
    assert_eq!(rows[10].1, eur("90.25"));
    assert_eq!(rows[11].1, eur("90.25"));
}

/// 041-entsoe-prices/SR-003, 045-intraday-auctions/SR-006: one auction alone, by contract type and
/// sequence: IDA1 has the day-ahead's sequence number; a missing auction names what the document holds.
#[test]
fn a44_auctions_are_never_merged() {
    let rows = taken(PriceFile::a44(&a44(false), Auction::Exaa), 15, LIMITS).unwrap();
    assert_eq!(rows.len(), 96);
    assert_eq!(rows[0].1, eur("91.25"));
    let rows = taken(
        PriceFile::a44(&a44(false), Auction::Ida(Ida::First)),
        15,
        LIMITS,
    )
    .unwrap();
    assert_eq!(rows[0].1, eur("201.25"));
    // An auction the document does not hold names what it does hold.
    let problems = taken(
        PriceFile::a44(&a44(false), Auction::Ida(Ida::Third)),
        15,
        LIMITS,
    )
    .unwrap_err();
    assert!(
        problems[0]
            .message
            .contains("no ida3 series at 15 minutes for 2025-10-02; the document holds exaa at PT15M, ida1 at PT15M, sdac at PT15M"),
        "{problems:?}"
    );
    // At the wrong market time unit (an hourly day) nothing is taken either.
    let problems = taken(PriceFile::a44(&a44(false), Auction::Sdac), 60, LIMITS).unwrap_err();
    assert!(
        problems[0].message.contains("at 60 minutes"),
        "{problems:?}"
    );
}

/// 041-entsoe-prices/SR-002: every check of the strict CSV, problems named by interval.
#[test]
fn a44_a_missing_quarter_and_a_price_over_the_limit_are_refused() {
    let problems = taken(
        PriceFile::a44(&a44(true), Auction::Sdac),
        15,
        ("-500", "95"),
    )
    .unwrap_err();
    assert!(
        problems
            .iter()
            .any(|p| p.message.contains("missing interval 2025-10-02T21:45:00Z")),
        "{problems:?}"
    );
    assert!(
        problems
            .iter()
            .any(|p| p.message.contains("outside the limits")),
        "{problems:?}"
    );
    assert!(
        problems.iter().all(|p| p.line.is_none()),
        "no line of an intermediate CSV: {problems:?}"
    );
}

/// 041-entsoe-prices/SR-001, 041-entsoe-prices/SR-002: a DOCTYPE, a CSV and an acknowledgement are refused with the reason.
#[test]
fn a44_acknowledgements_and_garbage_are_refused_with_the_reason() {
    let ack = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
        <Acknowledgement_MarketDocument xmlns=\"urn:iec62325.351:tc57wg16:451-1:acknowledgementdocument:7:0\">\
        <mRID>x</mRID><createdDateTime>2025-10-01T11:00:00Z</createdDateTime>\
        <sender_MarketParticipant.mRID codingScheme=\"A01\">10X1001A1001A450</sender_MarketParticipant.mRID>\
        <sender_MarketParticipant.marketRole.type>A32</sender_MarketParticipant.marketRole.type>\
        <receiver_MarketParticipant.mRID codingScheme=\"A01\">10X1001A1001A450</receiver_MarketParticipant.mRID>\
        <receiver_MarketParticipant.marketRole.type>A39</receiver_MarketParticipant.marketRole.type>\
        <received_MarketDocument.createdDateTime>2025-10-01T11:00:00Z</received_MarketDocument.createdDateTime>\
        <Reason><code>999</code><text>No matching data found for Data item Day-ahead Prices [12.1.D]</text></Reason>\
        </Acknowledgement_MarketDocument>";
    let problems = taken(PriceFile::a44(ack, Auction::Sdac), 15, LIMITS).unwrap_err();
    assert!(
        problems[0].message.contains("No matching data"),
        "{problems:?}"
    );
    let problems = taken(
        PriceFile::a44("start_utc,price_eur_mwh\n", Auction::Sdac),
        15,
        LIMITS,
    )
    .unwrap_err();
    assert!(
        problems[0].message.starts_with("not an A44 price document"),
        "{problems:?}"
    );
    // A DOCTYPE (and with it any entity expansion) is refused by the reader.
    let bomb = "<?xml version=\"1.0\"?><!DOCTYPE x [<!ENTITY a \"aaaa\">]><x>&a;</x>";
    let problems = taken(PriceFile::a44(bomb, Auction::Sdac), 15, LIMITS).unwrap_err();
    assert!(
        problems[0].message.starts_with("not an A44 price document"),
        "{problems:?}"
    );
}

/// 041-entsoe-prices/SR-003: `auction` only on an A44 file, and only a day-ahead one.
#[test]
fn a_scenario_takes_an_a44_file_and_its_auction() {
    let parse = |market: &str| {
        Scenario::parse(&format!(
            "name = \"t\"\nday = \"2025-10-02\"\n[market]\n{market}\n"
        ))
    };
    let s = parse("source = \"file\"\nfile = \"da.xml\"\nauction = \"exaa\"").unwrap();
    assert_eq!(
        s.market,
        flexpool_sim::MarketSource::File {
            path: "da.xml".into(),
            auction: Auction::Exaa,
            ida: [None, None, None],
        }
    );
    let s = parse("source = \"file\"\nfile = \"da.XML\"").unwrap();
    assert!(matches!(
        s.market,
        flexpool_sim::MarketSource::File {
            auction: Auction::Sdac,
            ..
        }
    ));
    for (market, key) in [
        (
            "source = \"file\"\nfile = \"da.csv\"\nauction = \"exaa\"",
            "market.auction",
        ),
        (
            "source = \"file\"\nfile = \"da.xml\"\nauction = \"ida1\"",
            "market.auction",
        ),
        (
            "source = \"synthetic\"\nseed = 7\nauction = \"exaa\"",
            "market.auction",
        ),
    ] {
        let problems = parse(market).unwrap_err();
        assert!(
            problems.iter().any(|p| p.location == key),
            "{market}: {problems:?}"
        );
    }
    // The replay reads the document for the day.
    let s = parse("source = \"file\"\nfile = \"da.xml\"\nauction = \"exaa\"").unwrap();
    let mut r = Replay::new(
        s,
        RuleBook::bundled().unwrap(),
        &Files {
            day_ahead: Some(&a44(false)),
            ..Files::default()
        },
    )
    .unwrap();
    // Real prices are bitemporal like synthetic ones: unknown until da.publication.
    assert!(r.day_ahead().is_none());
    r.clock_mut().advance_next(); // the day-ahead gate
    assert!(r.day_ahead().is_none());
    r.clock_mut().advance_next(); // the publication
    let da = r.day_ahead().unwrap();
    assert_eq!(da.prices.len(), 96);
    assert_eq!(da.prices[0].value, eur("91.25"), "the second auction's");
}
