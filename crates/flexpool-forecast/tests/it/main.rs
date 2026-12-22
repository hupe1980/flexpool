//! Forecasts: the contract, the models, no look-ahead, the board.
#![expect(clippy::unwrap_used, reason = "tests")]

use flexpool_core::BusinessDay;
use flexpool_forecast::probcast::jiff;
use flexpool_forecast::{
    Board, ENSEMBLE, Forecast, Interval, LEVELS, MEDIAN, Model, Models, NoForecast, REFERENCE,
    RIDGE, error_lag1, submitted,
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
        &flexpool_sim::Files::default(),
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
        &flexpool_sim::Files::default(),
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
    use flexpool_forecast::probcast::{Cutoff, Day, Forecaster, Levels, Series, jiff};
    let day = Day::berlin(jiff::civil::date(2026, 6, 30)).unwrap();
    let mut first = day.clone();
    for _ in 0..28 {
        first = first.previous().unwrap();
    }
    let values = vec![42.0; 28 * 96];
    let levels = Levels::deciles();
    let ridge = |values: &[f64]| {
        let history = Series::new(first.start(), 15, values).unwrap();
        let task = Cutoff::Prices(11, 30).task(history, &day, &levels);
        flexpool_forecast::Ridge.forecast(&task.unwrap())
    };
    let q = ridge(&values).unwrap();
    assert!(q.values().iter().all(|v| (v - 42.0).abs() < 1e-9));
    // One unknown quarter hour yesterday, and there is no forecast rather than a guess.
    let mut gap = values;
    gap[27 * 96 + 40] = f64::NAN;
    assert!(ridge(&gap).is_err());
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
            "{:<11} relMAE {:.3} [{:?}, {:?}] relWIS {:.3} p {:?} mcs {:.2} gap {:.3} mae {:6.2} bias {:+6.2} c80 {:.2} elo {:7.1}",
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
        assert!(rel.low.unwrap() <= rel.value && rel.value <= rel.high.unwrap());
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
    let models = [submitted("on-time", [&early]), submitted("late", [&late])];
    let board = Board::compute(r.series(), &rules, now, 14, &Models::new(&models));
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
        let sent = Forecast {
            issued_at,
            ..high.clone()
        };
        Models::new(&[submitted("high", [&sent])])
            .forecast(ENSEMBLE, &view, &d, 15)
            .unwrap()
    };
    assert_ne!(with(view.instant()).intervals, e.intervals);
    assert_eq!(
        with(view.instant() + time::Duration::seconds(1)).intervals,
        e.intervals
    );
}

/// Of a submitted model's versions the latest issued by the instant counts; of two stamped alike,
/// the one sent last.
#[test]
fn the_latest_version_issued_in_time_counts() {
    let r = replay("2025-10-02");
    let d = BusinessDay::new(date!(2025 - 10 - 02)).unwrap();
    let view = r.series().at(datetime!(2025-10-01 08:00 UTC));
    let sent = |price: f64, minutes: i64| {
        let mut f = one("blend", &view, &d, 15).unwrap();
        f.issued_at = view.instant() + time::Duration::minutes(minutes);
        f.intervals.iter_mut().for_each(|i| i.q = [price; 9]);
        f
    };
    let versions = [sent(1.0, -60), sent(2.0, 0), sent(3.0, 0), sent(4.0, 1)];
    let models = [submitted("v", &versions)];
    let f = Models::new(&models).forecast("v", &view, &d, 15).unwrap();
    assert!(f.intervals.iter().all(|i| i.q == [3.0; 9]));
}

/// Once tomorrow's prices are published, this afternoon's forecast of the day after uses them.
#[test]
fn published_prices_of_tomorrow_are_used_for_the_day_after() {
    let r = replay("2025-10-02");
    let d = BusinessDay::new(date!(2025 - 10 - 02)).unwrap();
    let at = |t| one("naive-day", &r.series().at(t), &d, 15);
    let morning = datetime!(2025-09-30 08:00 UTC);
    let evening = datetime!(2025-09-30 18:00 UTC);
    assert!(at(morning).is_err(), "yesterday's prices are not out yet");
    assert!(at(evening).is_ok());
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

/// 045 US1, 045-intraday-auctions/SR-005: an intraday auction starts from the latest auction with
/// results by the instant asked for: its median is that auction's price plus the usual move.
#[test]
fn an_intraday_forecast_starts_from_the_latest_auction() {
    use flexpool_forecast::auction;
    use flexpool_rules::Ida;
    let r = replay("2025-11-20");
    let rules = RuleBook::bundled().unwrap();
    let d = *r.business_day();
    let make = |auctions: &flexpool_sim::Auctions, a: Ida, at| auction(auctions, &rules, a, &d, at);
    for (a, from, units) in [
        (Ida::First, None, 96),
        (Ida::Second, Some(Ida::First), 96),
        (Ida::Third, Some(Ida::Second), 48),
    ] {
        let at = rules.ida(a, d.date()).unwrap().decided;
        let f = make(r.auctions(), a, at).unwrap();
        assert_eq!((f.from, f.forecast.intervals.len()), (from, units));
        assert!((0.0..1.0).contains(&f.rho));
        let reference = from.map_or(r.series(), |b| r.auctions().ida(b)).at(at);
        let first = f.forecast.intervals[0].start;
        assert_eq!(first, rules.ida(a, d.date()).unwrap().from);
        let start = reference.range(first, d.end());
        let spread = f.forecast.intervals[0].q[8] - f.forecast.intervals[0].q[0];
        assert!(spread > 1.0, "{spread}");
        for (i, o) in f.forecast.intervals.iter().zip(&start) {
            let price: f64 = o.value.value().to_string().parse().unwrap();
            assert!((i.q[MEDIAN] - price).abs() < 30.0);
        }
    }
    // A second before IDA2's results IDA3 starts from IDA1, as it does when IDA2 was cancelled.
    let at = datetime!(2025-11-19 22:20 +01:00);
    let before = make(r.auctions(), Ida::Third, at - time::Duration::SECOND).unwrap();
    assert_eq!(before.from, Some(Ida::First));
    let mut cancelled = r.auctions().clone();
    cancelled.intraday[1] = flexpool_sim::Series::new();
    let f = make(&cancelled, Ida::Third, at).unwrap();
    assert_eq!(f.from, Some(Ida::First));
    // Nothing to start from before the day-ahead results.
    let early = make(r.auctions(), Ida::First, datetime!(2025-11-19 12:00 +01:00)).unwrap_err();
    assert_eq!(early, NoForecast::NotPublished(d.date()));
}

/// 28 hourly days before 2026-06-30 and the day itself: prices that follow the load forecast
/// exactly, and the three drivers on the same grid (`load` scaled by `shock` per day).
fn weather_window(shock: impl Fn(usize) -> f64) -> (Vec<f64>, [Vec<f64>; 3], jiff::Timestamp) {
    use flexpool_forecast::probcast::Day;
    let first = Day::new(
        jiff::civil::date(2026, 6, 2),
        jiff::tz::TimeZone::get("Europe/Berlin").unwrap(),
        60,
    )
    .unwrap();
    let (mut prices, mut load, mut wind, mut solar) = (vec![], vec![], vec![], vec![]);
    for i in 0..29 * 24 {
        let (d, h) = (i / 24, f64::from(u32::try_from(i % 24).unwrap()));
        let l = 30_000.0 + 4_000.0 * (h / 24.0 * std::f64::consts::TAU).sin() + shock(d);
        load.push(l);
        prices.push(60.0 + 0.01 * (l - 30_000.0));
        wind.push(8.0 + f64::from(u32::try_from((i * 37) % 11).unwrap()));
        solar.push((300.0 * (h - 6.0) / 6.0).clamp(0.0, 600.0));
    }
    (prices, [load, wind, solar], first.start())
}

/// Runs `model` on a [`weather_window`], the drivers as covariates published at the cut-off.
fn weather_forecast(
    model: &dyn flexpool_forecast::Forecaster,
    prices: &[f64],
    drivers: &[Vec<f64>; 3],
    start: jiff::Timestamp,
) -> flexpool_forecast::probcast::Result<Vec<f64>> {
    use flexpool_forecast::probcast::{
        Covariates, Cutoff, Day, Levels, Publications, Reading, Series,
    };
    let day = Day::new(
        jiff::civil::date(2026, 6, 30),
        jiff::tz::TimeZone::get("Europe/Berlin").unwrap(),
        60,
    )
    .unwrap();
    let cutoff = Cutoff::Prices(11, 30);
    let published_at = cutoff.issued_at(&day).unwrap();
    let streams = flexpool_forecast::DRIVERS
        .iter()
        .zip(drivers)
        .map(|(name, values)| {
            let readings = values
                .iter()
                .enumerate()
                .map(|(i, &value)| Reading {
                    start: start + jiff::SignedDuration::from_hours(i64::try_from(i).unwrap()),
                    published_at,
                    value,
                })
                .collect();
            (*name, Publications::new(readings).unwrap())
        });
    let covariates = Covariates::new(streams).unwrap();
    let levels = Levels::deciles();
    let history = Series::new(start, 60, &prices[..28 * 24]).unwrap();
    let task = cutoff
        .task(history, &day, &levels)?
        .with_covariates(&covariates);
    Ok(model.forecast(&task)?.rows().map(|r| r[MEDIAN]).collect())
}

/// `ridge-weather`: a price that the load forecast explains is forecast from it, where `ridge`,
/// blind to the day's load, misses; with drivers that never move it is `ridge`; without the day's
/// drivers there is no forecast.
#[test]
fn ridge_weather_reads_the_drivers() {
    use flexpool_forecast::{Ridge, RidgeWeather};
    let mae = |f: &[f64], truth: &[f64]| {
        f.iter().zip(truth).map(|(a, b)| (a - b).abs()).sum::<f64>() / f.len() as f64
    };
    let (prices, drivers, start) = weather_window(|d| f64::from((d as u32 * 7919) % 13) * 400.0);
    let truth = &prices[28 * 24..];
    let ridge = weather_forecast(&Ridge, &prices, &drivers, start).unwrap();
    let weather = weather_forecast(&RidgeWeather, &prices, &drivers, start).unwrap();
    let (r, w) = (mae(&ridge, truth), mae(&weather, truth));
    assert!(w < r / 4.0, "ridge-weather {w:.3} vs ridge {r:.3}");

    let constant = [
        vec![30_000.0; 29 * 24],
        vec![9.0; 29 * 24],
        vec![0.0; 29 * 24],
    ];
    let ridge = weather_forecast(&Ridge, &prices, &constant, start).unwrap();
    let weather = weather_forecast(&RidgeWeather, &prices, &constant, start).unwrap();
    assert!(
        ridge
            .iter()
            .zip(&weather)
            .all(|(a, b)| (a - b).abs() < 1e-9)
    );

    let mut late = drivers.clone();
    late[1][28 * 24 + 5] = f64::NAN;
    let e = weather_forecast(&RidgeWeather, &prices, &late, start).unwrap_err();
    assert!(
        e.to_string().contains("for every interval of the day"),
        "{e}"
    );
    let mut sparse = drivers;
    sparse[0][..20 * 24].fill(f64::NAN);
    let e = weather_forecast(&RidgeWeather, &prices, &sparse, start).unwrap_err();
    assert!(
        e.to_string()
            .contains("at least 14 of the last 28 days, not 8"),
        "{e}"
    );
}
