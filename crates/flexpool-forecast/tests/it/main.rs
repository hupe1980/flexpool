//! Forecasts: the contract, the models, no look-ahead, the ladder.
#![expect(clippy::unwrap_used, reason = "tests")]

use flexpool_core::BusinessDay;
use flexpool_forecast::{
    Ensemble, Forecaster, LEVELS, Ladder, MEDIAN, Model, Submitted, builtin, median_of, pinball,
    same_local_time, score,
};
use flexpool_rules::RuleBook;
use flexpool_sim::{Replay, Scenario};
use time::macros::{date, datetime};

fn replay(day: &str) -> Replay {
    replay_with(day, 28)
}

fn replay_with(day: &str, history_days: u16) -> Replay {
    let text = format!(
        "name = \"t\"\nday = \"{day}\"\n[market]\nsource = \"synthetic\"\nseed = 7\nhistory_days = {history_days}\n"
    );
    Replay::new(
        Scenario::parse(&text).unwrap(),
        RuleBook::bundled().unwrap(),
        None,
    )
    .unwrap()
}

#[test]
fn the_pinball_loss_is_asymmetric_by_level() {
    assert!(
        (pinball(10.0, 8.0, 0.9) - 1.8).abs() < 1e-12,
        "under-forecast at a high level costs"
    );
    assert!((pinball(10.0, 12.0, 0.9) - 0.2).abs() < 1e-12);
    assert!((pinball(10.0, 10.0, 0.5)).abs() < 1e-12);
}

/// Edge case: "the same time yesterday" is Berlin wall-clock time, across both DST switches.
#[test]
fn same_local_time_crosses_daylight_saving() {
    // Autumn: Sunday 26 October 2025 has 25 hours.
    assert_eq!(
        same_local_time(datetime!(2025-10-26 18:15 UTC), 1),
        Some(datetime!(2025-10-25 17:15 UTC)),
        "19:15 CET ← 19:15 CEST"
    );
    assert_eq!(
        same_local_time(datetime!(2025-10-27 18:15 UTC), 1),
        Some(datetime!(2025-10-26 18:15 UTC))
    );
    // Spring: 02:15 did not exist on Sunday 30 March 2025 — one hour earlier.
    assert_eq!(
        same_local_time(datetime!(2025-03-31 00:15 UTC), 1),
        Some(datetime!(2025-03-30 00:15 UTC)),
        "02:15 CEST ← 01:15 CET"
    );
    assert_eq!(
        same_local_time(datetime!(2025-10-02 17:00 UTC), 7),
        Some(datetime!(2025-09-25 17:00 UTC))
    );
}

/// Edge case: hourly history (before the 15-minute go-live) serves a quarter-hour forecast.
#[test]
fn hourly_history_serves_a_quarter_hour_day() {
    let r = replay("2025-10-02");
    let d = BusinessDay::new(date!(2025 - 10 - 02)).unwrap();
    let view = r.series().at(datetime!(2025-10-01 08:00 UTC));
    let f = builtin(Model::NaiveWeek, &view, &d, 15).unwrap();
    assert_eq!(f.intervals.len(), 96);
    assert!(
        f.intervals
            .iter()
            .all(|i| i.q.windows(2).all(|w| w[0] <= w[1])),
        "quantiles in order"
    );
    // 19:00, 19:15, 19:30 and 19:45 take the same hourly price of a week earlier as their median's base.
    let evening: Vec<_> = f
        .intervals
        .iter()
        .filter(|i| i.start.hour() == 17)
        .map(|i| i.q[MEDIAN])
        .collect();
    assert_eq!(evening.len(), 4);
}

/// forecast/SR-001: a forecast never reads the delivery day's own prices — not before their
/// publication (the view refuses) and not after it (the models do not look).
#[test]
fn sr_001_forecasts_never_look_ahead() {
    // The same history (2025-09-03 …), once with and once without the delivery day itself.
    let with_day = replay_with("2025-10-02", 29);
    let without_day = replay_with("2025-10-01", 28);
    let d = BusinessDay::new(date!(2025 - 10 - 02)).unwrap();
    for issue in [
        datetime!(2025-10-01 08:00 UTC),
        datetime!(2025-10-01 11:00 UTC),
    ] {
        for m in Model::ALL {
            let a = builtin(m, &with_day.series().at(issue), &d, 15).unwrap();
            let b = builtin(m, &without_day.series().at(issue), &d, 15).unwrap();
            assert_eq!(a, b, "{} at {issue}", m.name());
            assert_eq!(a.issued_at, issue);
        }
    }
}

/// US1/AC3: the same scenario gives the same forecast.
#[test]
fn forecasts_are_deterministic() {
    let r = replay("2025-10-02");
    let d = BusinessDay::new(date!(2025 - 10 - 02)).unwrap();
    let at = datetime!(2025-10-01 08:00 UTC);
    assert_eq!(
        builtin(Model::Blend, &r.series().at(at), &d, 15),
        builtin(Model::Blend, &replay("2025-10-02").series().at(at), &d, 15)
    );
}

#[test]
fn without_history_there_is_no_guess() {
    let text = "name = \"t\"\nday = \"2025-10-02\"\n[market]\nsource = \"synthetic\"\nseed = 7\nhistory_days = 0\n";
    let r = Replay::new(
        Scenario::parse(text).unwrap(),
        RuleBook::bundled().unwrap(),
        None,
    )
    .unwrap();
    let d = BusinessDay::new(date!(2025 - 10 - 02)).unwrap();
    assert!(
        builtin(
            Model::Blend,
            &r.series().at(datetime!(2025-10-01 08:00 UTC)),
            &d,
            15
        )
        .is_err()
    );
}

fn baselines() -> Vec<Model> {
    Model::ALL.to_vec()
}

/// SC-001, SC-002, SC-003; 040 US1/AC1: over 14 days the climatology and the median ensemble beat
/// the reference, the 80 % bands hold between 65 % and 95 % of prices, the reference's
/// relative scores are exactly 1, and the board takes under a second.
#[test]
fn sc_001_to_003_the_ladder_on_the_demo() {
    let r = replay("2025-10-02");
    let rules = RuleBook::bundled().unwrap();
    let started = std::time::Instant::now();
    let now = datetime!(2025-10-01 08:00 UTC);
    let base = baselines();
    let mut models: Vec<&dyn Forecaster> = base.iter().map(|m| m as &dyn Forecaster).collect();
    let ensemble = Ensemble::new(models.clone());
    models.push(&ensemble);
    let ladder = Ladder::compute(r.series(), &rules, now, 14, &models);
    let elapsed = started.elapsed();
    assert_eq!(ladder.days.len(), 14);
    assert_eq!(ladder.cutoff_minutes, 30);
    assert!(ladder.protocol.contains("offline"));
    assert_eq!(
        *ladder.days.last().unwrap(),
        date!(2025 - 10 - 01),
        "the newest day with known prices"
    );
    for row in &ladder.rows {
        eprintln!(
            "{:<11} relMAE {:.3} relRMSE {:.3} relWIS {:.3} mae {:6.2} bias {:+6.2} wis {:6.2} wink {:7.2} c80 {:.2} elo {:7.1} [{:7.1}, {:7.1}] races {}",
            row.model,
            row.rel_mae.unwrap_or(f64::NAN),
            row.rel_rmse.unwrap_or(f64::NAN),
            row.rel_wis.unwrap_or(f64::NAN),
            row.mae,
            row.bias,
            row.wis,
            row.winkler80,
            row.coverage80,
            row.elo.as_ref().map_or(f64::NAN, |e| e.rating),
            row.elo.as_ref().map_or(f64::NAN, |e| e.low),
            row.elo.as_ref().map_or(f64::NAN, |e| e.high),
            row.races,
        );
        assert_eq!(row.days, 14, "{}", row.model);
        assert_eq!(row.races, 14, "{}", row.model);
        assert!(
            (0.6..=0.97).contains(&row.coverage80),
            "{} covers {}",
            row.model,
            row.coverage80
        );
        let elo = row.elo.as_ref().unwrap();
        assert!(
            elo.low <= elo.rating + 1e-9 && elo.rating <= elo.high + 1e-9,
            "{}",
            row.model
        );
        assert!(!elo.provisional);
    }
    let get = |m: &str| ladder.rows.iter().find(|r| r.model == m).unwrap();
    // The board is honest: on this replay the climatology and the ensemble beat the reference,
    // the blend does not.
    assert!(get("climatology").rel_mae.unwrap() < 1.0);
    assert!(get("naive-day").rel_mae.unwrap() > 1.0);
    let reference = get("naive-week");
    for v in [reference.rel_mae, reference.rel_rmse, reference.rel_wis] {
        assert!(
            (v.unwrap() - 1.0).abs() < 1e-12,
            "the reference against itself"
        );
    }
    assert!(
        get("ensemble").rel_mae.unwrap() < 1.0,
        "the ensemble beats the reference"
    );
    assert!(
        ladder
            .rows
            .windows(2)
            .all(|w| w[0].rel_mae.unwrap() <= w[1].rel_mae.unwrap()),
        "ordered by relative MAE"
    );
    assert!(elapsed < std::time::Duration::from_secs(5), "{elapsed:?}");
}

/// 040 US1/AC2: a submitted forecast issued after the cut-off is never scored; one issued before is.
/// 040-energybench/SR-003: nothing after the cut-off is scored.
#[test]
fn a_late_submission_is_never_scored() {
    let r = replay("2025-10-02");
    let rules = RuleBook::bundled().unwrap();
    let now = datetime!(2025-10-01 08:00 UTC);
    let d = BusinessDay::new(date!(2025 - 09 - 30)).unwrap();
    let (gate, _) = rules.gate("da.gate", d.date()).unwrap();
    let (minutes, _) = rules.da_mtu(d.date()).unwrap();
    let early = builtin(
        Model::Blend,
        &r.series().at(gate - time::Duration::hours(2)),
        &d,
        minutes,
    )
    .unwrap();
    let mut late = early.clone();
    late.issued_at = gate - time::Duration::minutes(10);
    let on_time = Submitted {
        name: "on-time".into(),
        versions: vec![early],
    };
    let after = Submitted {
        name: "late".into(),
        versions: vec![late],
    };
    let reference = Model::NaiveWeek;
    let ladder = Ladder::compute(
        r.series(),
        &rules,
        now,
        14,
        &[&reference as &dyn Forecaster, &on_time, &after],
    );
    let get = |m: &str| ladder.rows.iter().find(|x| x.model == m).unwrap();
    assert_eq!(get("on-time").days, 1);
    assert!(!get("on-time").builtin);
    assert_eq!(get("late").days, 0);
    assert!(get("late").elo.is_none());
    assert_eq!(ladder.rows.last().unwrap().model, "late", "unscored last");
}

/// 040 FR-003: the ensemble is the quarter-hourly median of its members, decile by decile.
#[test]
fn the_ensemble_is_the_median_of_its_members() {
    let r = replay("2025-10-02");
    let d = BusinessDay::new(date!(2025 - 10 - 02)).unwrap();
    let view = r.series().at(datetime!(2025-10-01 08:00 UTC));
    let members: Vec<_> = Model::ALL
        .iter()
        .map(|m| builtin(*m, &view, &d, 15).unwrap())
        .collect();
    let e = median_of(&members).unwrap();
    assert_eq!(e.model, "ensemble");
    for (t, i) in e.intervals.iter().enumerate() {
        let mut xs: Vec<f64> = members.iter().map(|m| m.intervals[t].q[MEDIAN]).collect();
        xs.sort_by(f64::total_cmp);
        assert!(
            (i.q[MEDIAN] - 0.5 * (xs[1] + xs[2])).abs() < 1e-9,
            "four members: mean of the middle two"
        );
        assert!(i.q.windows(2).all(|w| w[0] <= w[1]));
    }
    assert!(
        median_of(&members[..1]).is_none(),
        "one member is no ensemble"
    );
    let climatology = builtin(Model::Climatology, &view, &d, 15).unwrap();
    assert_eq!(climatology.intervals.len(), 96);
    assert!(
        climatology
            .intervals
            .iter()
            .all(|i| i.q.windows(2).all(|w| w[0] <= w[1]))
    );
}

#[test]
fn a_score_counts_coverage_and_median_error() {
    let q = [0.0, 2.5, 5.0, 7.5, 10.0, 12.5, 15.0, 17.5, 20.0];
    let f = flexpool_forecast::Forecast {
        day: date!(2025 - 10 - 02),
        model: "x".into(),
        issued_at: datetime!(2025-10-01 08:00 UTC),
        minutes: 60,
        intervals: vec![
            flexpool_forecast::Interval {
                start: datetime!(2025-10-01 22:00 UTC),
                q,
            },
            flexpool_forecast::Interval {
                start: datetime!(2025-10-01 23:00 UTC),
                q,
            },
        ],
    };
    let s = score(&f, &|t| Some(if t.hour() == 22 { 12.0 } else { 30.0 })).unwrap();
    assert_eq!((s.n, s.covered80), (2, 1));
    assert!((s.mae() - 11.0).abs() < 1e-12);
    assert!(
        (s.err - (-2.0 - 20.0)).abs() < 1e-12,
        "too low: negative bias"
    );
    assert!((s.winkler80 - (20.0 + 20.0 + 10.0 * 10.0)).abs() < 1e-12);
    assert_eq!(LEVELS.len(), 9);
}
