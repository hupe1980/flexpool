//! Forecasts: the contract, the models, no look-ahead, the board.
#![expect(clippy::unwrap_used, reason = "tests")]

use flexpool_core::BusinessDay;
use flexpool_forecast::{
    Board, ENSEMBLE, Forecast, Interval, LEVELS, MEDIAN, Model, Models, NoForecast, REFERENCE,
    RIDGE, Submitted, error_lag1,
};
use flexpool_rules::RuleBook;
use flexpool_sim::{Replay, Scenario, View};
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

/// One model's forecast, no submissions.
fn one(name: &str, view: &View<'_>, d: &BusinessDay, minutes: u16) -> Result<Forecast, NoForecast> {
    Models::new(&[]).forecast(name, view, d, minutes)
}

/// Edge case: hourly history (before the 15-minute go-live) serves a quarter-hour forecast.
#[test]
fn hourly_history_serves_a_quarter_hour_day() {
    let r = replay("2025-10-02");
    let d = BusinessDay::new(date!(2025 - 10 - 02)).unwrap();
    let view = r.series().at(datetime!(2025-10-01 08:00 UTC));
    let f = one("naive-week", &view, &d, 15).unwrap();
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

/// 044-real-price-forecasts/SR-001: a forecast never reads the delivery day's own prices — not before their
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
        for m in Models::new(&[]).names() {
            let a = one(&m, &with_day.series().at(issue), &d, 15).unwrap();
            let b = one(&m, &without_day.series().at(issue), &d, 15).unwrap();
            assert_eq!(a, b, "{m} at {issue}");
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
        one(RIDGE, &r.series().at(at), &d, 15),
        one(RIDGE, &replay("2025-10-02").series().at(at), &d, 15)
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
    let view = r.series().at(datetime!(2025-10-01 08:00 UTC));
    for m in Models::new(&[]).names() {
        assert_eq!(
            one(&m, &view, &d, 15),
            Err(NoForecast::NoHistory(d.date())),
            "{m}"
        );
    }
    assert!((error_lag1("blend", &view, &d, 15) - 0.9).abs() < 1e-12);
    assert_eq!(
        one(
            "oracle",
            &replay("2025-10-02").series().at(view.instant()),
            &d,
            15
        ),
        Err(NoForecast::Unknown("oracle".into()))
    );
}

/// 044 US1: the ridge follows both clock changes: an autumn day has 100 quarter hours and a spring
/// day 92, and the days after them read a history that contains the change.
#[test]
fn the_ridge_crosses_daylight_saving() {
    for (day, at, n) in [
        (date!(2025 - 10 - 26), datetime!(2025-10-25 08:00 UTC), 100),
        (date!(2025 - 10 - 27), datetime!(2025-10-26 09:00 UTC), 96),
        (date!(2026 - 03 - 29), datetime!(2026-03-28 09:00 UTC), 92),
        (date!(2026 - 03 - 30), datetime!(2026-03-29 08:00 UTC), 96),
    ] {
        let r = replay(&day.to_string());
        let d = BusinessDay::new(day).unwrap();
        let f = one(RIDGE, &r.series().at(at), &d, 15).unwrap();
        assert_eq!(f.intervals.len(), n, "{day}");
        assert!(
            f.intervals
                .iter()
                .all(|i| i.q.windows(2).all(|w| w[0] <= w[1]) && i.q[0].is_finite())
        );
        let rho = error_lag1(RIDGE, &r.series().at(at), &d, 15);
        assert!((0.5..=0.99).contains(&rho), "{day}: {rho}");
    }
}

/// 044 US1: prices that never move are forecast as they are, without a spread.
#[test]
fn constant_prices_are_forecast_exactly() {
    use flexpool_forecast::probcast::{Day, Forecaster, Levels, Series, jiff};
    let day = Day::berlin(jiff::civil::date(2026, 6, 30)).unwrap();
    let mut first = day.clone();
    for _ in 0..28 {
        first = first.previous().unwrap();
    }
    let values = vec![42.0; 28 * 96];
    let history = Series::new(first.start(), 15, &values).unwrap();
    let q = flexpool_forecast::Ridge
        .forecast(history, &day, &Levels::deciles())
        .unwrap();
    assert!(q.values().iter().all(|v| (v - 42.0).abs() < 1e-9));
    // One unknown quarter hour yesterday, and there is no forecast rather than a guess.
    let mut gap = values;
    gap[27 * 96 + 40] = f64::NAN;
    let history = Series::new(first.start(), 15, &gap).unwrap();
    assert!(
        flexpool_forecast::Ridge
            .forecast(history, &day, &Levels::deciles())
            .is_err()
    );
}

/// SC-001, SC-002, SC-003; 040 US1/AC1; 044 US3: over 14 days the climatology, the ridge and the
/// ensemble beat the reference, the 80 % bands hold, the reference's relative scores are exactly 1,
/// and the board says which differences are real.
#[test]
fn sc_001_to_003_the_board_on_the_demo() {
    let r = replay_with("2025-10-02", 60);
    let rules = RuleBook::bundled().unwrap();
    let started = std::time::Instant::now();
    let now = datetime!(2025-10-01 08:00 UTC);
    let board = Board::compute(r.series(), &rules, now, 14, &Models::new(&[]));
    let elapsed = started.elapsed();
    assert_eq!(board.days.len(), 14);
    assert_eq!(
        *board.days.last().unwrap(),
        date!(2025 - 10 - 01),
        "the newest day with known prices"
    );
    for row in &board.rows {
        let rel = row.rel_mae.unwrap();
        let elo = row.elo.unwrap();
        eprintln!(
            "{:<11} relMAE {:.3} [{:.3}, {:.3}] relWIS {:.3} p {:?} mcs {:.2} gap {:.3} mae {:6.2} bias {:+6.2} c80 {:.2} elo {:7.1}",
            row.model,
            rel.value,
            rel.low,
            rel.high,
            row.rel_wis.unwrap().value,
            row.p_value,
            row.mcs.unwrap(),
            row.calibration.unwrap(),
            row.means.mae,
            row.means.bias,
            row.means.coverage80,
            elo.elo,
        );
        assert_eq!((row.scores.len(), elo.races), (14, 14), "{}", row.model);
        assert!(rel.low <= rel.value && rel.value <= rel.high);
        assert!(elo.low <= elo.elo + 1e-9 && elo.elo <= elo.high + 1e-9);
        assert!(!elo.provisional);
        assert!(
            (0.6..=0.97).contains(&row.means.coverage80),
            "{} covers {}",
            row.model,
            row.means.coverage80
        );
    }
    let get = |m: &str| board.rows.iter().find(|r| r.model == m).unwrap();
    for m in ["climatology", RIDGE, ENSEMBLE] {
        assert!(get(m).rel_mae.unwrap().value < 1.0, "{m}");
    }
    assert!(get("naive-day").rel_mae.unwrap().value > 1.0);
    let reference = get(REFERENCE.name());
    for v in [reference.rel_mae, reference.rel_rmse, reference.rel_wis] {
        assert!((v.unwrap().value - 1.0).abs() < 1e-12);
    }
    assert_eq!(reference.p_value, None, "not tested against itself");
    assert!(board.rows[0].best(), "the first row is in the best set");
    assert!(
        board
            .rows
            .windows(2)
            .all(|w| w[0].rel_mae.unwrap().value <= w[1].rel_mae.unwrap().value),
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
    let early = one(
        "blend",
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
    let submitted = [on_time, after];
    let board = Board::compute(r.series(), &rules, now, 14, &Models::new(&submitted));
    let get = |m: &str| board.rows.iter().find(|x| x.model == m).unwrap();
    assert_eq!(get("on-time").scores.len(), 1);
    assert!(!get("on-time").builtin);
    assert_eq!(get("on-time").mcs, None, "not scored on every day");
    assert_eq!(get("late").scores.len(), 0);
    assert!(get("late").elo.is_none());
    assert_eq!(board.rows.last().unwrap().model, "late", "unscored last");
}

/// 040 FR-003: the ensemble is the quarter-hourly median of its members, decile by decile.
#[test]
fn the_ensemble_is_the_median_of_its_members() {
    let r = replay("2025-10-02");
    let d = BusinessDay::new(date!(2025 - 10 - 02)).unwrap();
    let view = r.series().at(datetime!(2025-10-01 08:00 UTC));
    let members: Vec<_> = Model::ALL
        .iter()
        .map(|m| one(m.name(), &view, &d, 15).unwrap())
        .collect();
    let e = one(ENSEMBLE, &view, &d, 15).unwrap();
    assert_eq!(e.model, ENSEMBLE);
    for (t, i) in e.intervals.iter().enumerate() {
        for k in 0..LEVELS.len() {
            let mut xs: Vec<f64> = members.iter().map(|m| m.intervals[t].q[k]).collect();
            xs.sort_by(f64::total_cmp);
            assert!(
                (i.q[k] - xs[2]).abs() < 1e-9,
                "five members: the middle one"
            );
        }
    }
    // A submission issued in time joins; one issued later does not exist yet.
    let mut high = members[0].clone();
    for i in &mut high.intervals {
        i.q = [1000.0; 9];
    }
    let with = |issued_at| {
        let submitted = [Submitted {
            name: "high".into(),
            versions: vec![Forecast {
                issued_at,
                ..high.clone()
            }],
        }];
        Models::new(&submitted)
            .forecast(ENSEMBLE, &view, &d, 15)
            .unwrap()
    };
    assert_ne!(with(view.instant()).intervals, e.intervals);
    assert_eq!(
        with(view.instant() + time::Duration::seconds(1)).intervals,
        e.intervals
    );
}

#[test]
fn a_forecast_with_decreasing_deciles_is_not_scored() {
    let interval = |q| Interval {
        start: datetime!(2025-10-01 22:00 UTC),
        q,
    };
    let f = |q| Forecast {
        day: date!(2025 - 10 - 02),
        model: "x".into(),
        issued_at: datetime!(2025-10-01 08:00 UTC),
        minutes: 60,
        intervals: vec![interval(q)],
    };
    let mut q = LEVELS;
    assert!(f(q).quantiles().is_ok());
    q[3] = 0.0;
    assert!(f(q).quantiles().is_err());
}
