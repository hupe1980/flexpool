//! Telemetry: quality, the bounded store, aggregation, pool totals and the simulator.
#![expect(clippy::unwrap_used, reason = "tests")]

use flexpool_core::AssetId;
use flexpool_portfolio::{AssetKind, Portfolio};
use flexpool_telemetry::sim::{Fault, FaultKind, Simulator};
use flexpool_telemetry::{
    AssetNow, Flags, Pushed, QUARTERS_MAX, Quality, Quantity, RECENT_MAX, Store, classify,
    quarter_start, stale_limit, summarise,
};

/// 2025-10-02 00:00 Europe/Berlin (22:00 UTC the day before).
const DAY: i64 = 1_759_356_000;
const HOUR: i64 = 3600;

fn id(s: &str) -> AssetId {
    AssetId::parse(s.to_owned()).unwrap()
}

fn demo() -> Portfolio {
    let (toml, csv) = flexpool_portfolio::demo::generate(400, 7);
    flexpool_portfolio::parse(&toml, &csv).unwrap()
}

#[test]
fn quality_follows_age_plausibility_and_source_flags() {
    let ok = Flags::default();
    let cases = [
        (Quantity::Power, 5.0, 0, 10, ok, Quality::Good),
        (Quantity::Power, 5.0, 0, 31, ok, Quality::Stale),
        (Quantity::Power, -10.9, 0, 0, ok, Quality::Good),
        (Quantity::Power, 11.1, 0, 0, ok, Quality::Invalid),
        (Quantity::Soc, 100.0, 0, 0, ok, Quality::Good),
        (Quantity::Soc, -0.1, 0, 0, ok, Quality::Invalid),
        (Quantity::Power, f64::NAN, 0, 0, ok, Quality::Invalid),
        (
            Quantity::Power,
            5.0,
            0,
            0,
            Flags {
                invalid: true,
                questionable: false,
            },
            Quality::Invalid,
        ),
        (
            Quantity::Power,
            5.0,
            0,
            0,
            Flags {
                invalid: false,
                questionable: true,
            },
            Quality::Stale,
        ),
    ];
    for (q, v, at, now, flags, want) in cases {
        assert_eq!(
            classify(q, v, at, now, 30, flags, 10.0),
            want,
            "{q:?} {v} at {at} now {now} {flags:?}"
        );
    }
    assert_eq!(stale_limit(1), 10, "never below 10 s");
    assert_eq!(stale_limit(60), 180);
}

/// asset-edge/SR-002: an implausible or source-invalid value is invalid and never in a total.
#[test]
fn sr_002_invalid_values_never_count_in_totals() {
    let (a, b) = (id("a"), id("b"));
    let mut store = Store::new([(a.clone(), 10.0, 30), (b.clone(), 10.0, 30)]);
    store.push(&a, Quantity::Power, 20.0, 100, Flags::default()); // twice the rated power
    store.push(
        &b,
        Quantity::Power,
        4.0,
        100,
        Flags {
            invalid: true,
            questionable: false,
        },
    );
    let (na, nb) = (store.now(&a, 101).unwrap(), store.now(&b, 101).unwrap());
    assert_eq!(
        (na.quality, nb.quality),
        (Quality::Invalid, Quality::Invalid)
    );
    let total = summarise([(&na, None), (&nb, None)]);
    assert_eq!(total.by_quality.invalid, 2);
    assert_eq!(total.included, 0);
    assert!(total.feed_in_kw.abs() < f64::EPSILON && total.net_kw.abs() < f64::EPSILON);
}

/// asset-edge/SR-003: no input rate makes a series grow past its caps; undeclared assets are refused.
#[test]
fn sr_003_the_store_stays_bounded_under_a_burst() {
    let a = id("a");
    let mut store = Store::new([(a.clone(), 1_000.0, 30)]);
    let ghost = id("ghost");
    for i in 0..100_000_i64 {
        let at = 1_000 + i / 100; // 100 values per second for 1,000 s
        assert_ne!(
            store.push(&a, Quantity::Power, 1.0, at, Flags::default()),
            Pushed::Undeclared
        );
        assert_eq!(
            store.push(&ghost, Quantity::Power, 1.0, at, Flags::default()),
            Pushed::Undeclared
        );
    }
    let (power, soc, quarters) = store.held(&a).unwrap();
    assert!(power <= RECENT_MAX, "{power} recent values");
    assert_eq!(soc, 0);
    assert!(quarters <= QUARTERS_MAX);
    assert!(store.held(&ghost).is_none());
    // Three days of minute values keep at most two days of quarters.
    for m in 0..(3 * 24 * 60) {
        store.push(&a, Quantity::Power, 1.0, 2_000 + m * 60, Flags::default());
    }
    assert!(store.held(&a).unwrap().2 <= QUARTERS_MAX);
}

/// SC-003: the caps bound live memory for 10,000 minute assets and 50 second assets below 64 MiB.
#[test]
fn sc_003_the_caps_fit_the_memory_budget() {
    let entry = 16; // (i64, f32) padded
    let quarter = flexpool_telemetry::QUARTER_BYTES;
    let fixed = 512; // latest values, accumulators, map entry, id
    let minute_assets = 10_000 * (2 * 15 * entry + QUARTERS_MAX * quarter + fixed);
    let second_assets = 50 * (2 * RECENT_MAX * entry + QUARTERS_MAX * quarter + fixed);
    let total = minute_assets + second_assets;
    assert!(total < 64 << 20, "{} MiB", total >> 20);
}

#[test]
fn quarters_are_time_weighted_and_partial_quarters_say_how_much_they_cover() {
    let a = id("a");
    let q = quarter_start(DAY + 10 * HOUR);
    let mut store = Store::new([(a.clone(), 100.0, 600)]);
    store.push(&a, Quantity::Power, 10.0, q, Flags::default());
    store.push(&a, Quantity::Power, 20.0, q + 300, Flags::default());
    store.push(&a, Quantity::Soc, 55.0, q + 300, Flags::default());
    store.push(&a, Quantity::Power, 20.0, q + 900, Flags::default());
    let done = store.quarters(&a, q, q + 900, q + 900);
    assert_eq!(done.len(), 1);
    let mean = done[0].mean_power_kw.unwrap();
    assert!(
        (mean - (10.0 * 300.0 + 20.0 * 600.0) / 900.0).abs() < 1e-4,
        "{mean} (stored as f32)"
    );
    assert!((done[0].good_share - 1.0).abs() < 1e-3);
    assert_eq!(done[0].last_soc, Some(55.0));
    // The open quarter, 5 minutes in, covers a third of its length.
    let open = store.quarters(&a, q + 900, q + 1800, q + 1200);
    assert!((open[0].good_share - 1.0 / 3.0).abs() < 1e-9, "{open:?}");
    // A value is held only until its stale limit: a gap is not good time.
    let b = id("b");
    let mut gap = Store::new([(b.clone(), 100.0, 60)]);
    gap.push(&b, Quantity::Power, 10.0, q, Flags::default());
    let quarter = gap.quarters(&b, q, q + 900, q + 900)[0];
    assert!(
        (quarter.good_share - 60.0 / 900.0).abs() < 1e-9,
        "{quarter:?}"
    );
}

#[test]
fn values_age_into_stale_and_the_past_is_never_rewritten() {
    let a = id("a");
    let mut store = Store::new([(a.clone(), 10.0, 30)]);
    assert_eq!(
        store.now(&a, 0).unwrap().quality,
        Quality::Offline,
        "no value yet"
    );
    store.push(&a, Quantity::Power, 5.0, 100, Flags::default());
    assert_eq!(store.now(&a, 130).unwrap().quality, Quality::Good);
    assert_eq!(store.now(&a, 131).unwrap().quality, Quality::Stale);
    store.push(&a, Quantity::Power, 7.0, 50, Flags::default()); // older: ignored
    assert_eq!(store.now(&a, 131).unwrap().power.unwrap().value, 5.0);
    store.set_offline(&a, Some(140));
    let now = store.now(&a, 141).unwrap();
    assert_eq!(
        (now.quality, now.offline_since, now.power),
        (Quality::Offline, Some(140), None)
    );
}

/// SC-005: the same scenario yields the same telemetry; another seed does not.
#[test]
fn sc_005_the_simulator_is_deterministic() {
    let p = demo();
    let (s1, s2, s3) = (
        Simulator::new(42, vec![]),
        Simulator::new(42, vec![]),
        Simulator::new(43, vec![]),
    );
    let mut differs = false;
    for asset in p.assets().take(60) {
        for t in [DAY + 3 * HOUR + 17, DAY + 12 * HOUR, DAY + 19 * HOUR + 59] {
            assert_eq!(s1.now(asset, t), s2.now(asset, t), "{} at {t}", asset.id);
            assert_eq!(
                s1.quarters(asset, DAY, DAY + 24 * HOUR, t),
                s2.quarters(asset, DAY, DAY + 24 * HOUR, t)
            );
            differs |= s1.now(asset, t) != s3.now(asset, t);
        }
    }
    assert!(differs, "the seed changes the weather");
}

#[test]
fn the_simulator_never_answers_with_the_future() {
    let p = demo();
    let sim = Simulator::new(1, vec![]);
    let now = DAY + 12 * HOUR + 7 * 60 + 30;
    for asset in p.assets().take(20) {
        let quarters = sim.quarters(asset, DAY, DAY + 24 * HOUR, now);
        assert!(quarters.iter().all(|q| q.start <= now));
        assert_eq!(quarters.last().unwrap().start, quarter_start(now));
        assert!(sim.recent(asset, now).iter().all(|r| r.at <= now));
        let reading = sim.now(asset, now).power.unwrap();
        assert!(reading.at <= now && now - reading.at < 60);
    }
}

#[test]
fn simulated_assets_behave_plausibly() {
    let p = demo();
    let sim = Simulator::new(3, vec![]);
    let of = |kind| p.assets().find(|a| a.kind == kind).unwrap();
    let pv = of(AssetKind::Pv);
    let power = |a, t| sim.now(a, t).power.unwrap().value;
    assert!(
        power(pv, DAY + 2 * HOUR).abs() < f64::EPSILON,
        "no sun at night"
    );
    assert!(power(pv, DAY + 13 * HOUR) > 0.0, "sun at noon");
    let battery = of(AssetKind::Battery);
    for h in 0..24 {
        let n = sim.now(battery, DAY + h * HOUR);
        assert_eq!(n.quality, Quality::Good);
        let soc = n.soc.unwrap().value;
        assert!((0.0..=100.0).contains(&soc), "SoC {soc} at {h}:00");
    }
    let morning = sim.now(battery, DAY + 9 * HOUR).soc.unwrap().value;
    let afternoon = sim.now(battery, DAY + 15 * HOUR).soc.unwrap().value;
    assert!(
        afternoon > morning,
        "charged at midday: {morning} → {afternoon}"
    );
    for asset in p.assets() {
        let n = sim.now(asset, DAY + 18 * HOUR);
        assert_eq!(n.quality, Quality::Good, "{} is plausible", asset.id);
    }
    let heat_pump = of(AssetKind::HeatPump);
    assert!(
        power(heat_pump, DAY + 19 * HOUR) < 0.0,
        "heat pumps consume"
    );
}

#[test]
fn faults_take_assets_offline_or_freeze_them() {
    let p = demo();
    let mut assets = p.assets();
    let (off, stuck) = (assets.next().unwrap(), assets.next().unwrap());
    let sim = Simulator::new(
        9,
        vec![
            Fault {
                asset: off.id.clone(),
                kind: FaultKind::Offline,
                from: DAY + 12 * HOUR,
                to: DAY + 13 * HOUR,
            },
            Fault {
                asset: stuck.id.clone(),
                kind: FaultKind::Stuck,
                from: DAY + 14 * HOUR,
                to: DAY + 15 * HOUR,
            },
        ],
    );
    let n = sim.now(off, DAY + 12 * HOUR + 1800);
    assert_eq!(
        (n.quality, n.offline_since),
        (Quality::Offline, Some(DAY + 12 * HOUR))
    );
    assert_eq!(
        sim.now(off, DAY + 13 * HOUR).quality,
        Quality::Good,
        "back after the window"
    );
    let q = sim.quarters(off, DAY + 12 * HOUR, DAY + 13 * HOUR, DAY + 14 * HOUR);
    assert!(
        q.iter()
            .all(|q| q.mean_power_kw.is_none() && q.good_share == 0.0),
        "{q:?}"
    );

    let early = sim.now(stuck, DAY + 14 * HOUR + 30);
    assert_eq!(early.quality, Quality::Good, "within its first minute");
    let late = sim.now(stuck, DAY + 14 * HOUR + 20 * 60);
    assert_eq!(late.quality, Quality::Stale);
    assert_eq!(
        late.power.unwrap().at,
        DAY + 14 * HOUR,
        "the source time froze"
    );
    assert_eq!(late.power.unwrap().value, early.power.unwrap().value);
}

#[test]
fn pool_totals_split_feed_in_and_consumption_and_count_batteries_energy() {
    let p = demo();
    let sim = Simulator::new(5, vec![]);
    let t = DAY + 12 * HOUR;
    let now: Vec<(AssetNow, Option<f64>)> = p
        .assets()
        .map(|a| (sim.now(a, t), flexpool_telemetry::energy_kwh(a)))
        .collect();
    let total = summarise(now.iter().map(|(n, e)| (n, *e)));
    assert_eq!(total.assets, 400);
    assert_eq!(total.included, total.by_quality.good);
    assert!(total.feed_in_kw > 0.0 && total.consumption_kw > 0.0);
    assert!((total.net_kw - (total.feed_in_kw - total.consumption_kw)).abs() < 1e-6);
    assert!(total.stored_kwh > 0.0);
}

/// Review H2: after the receiving clock steps back, the series restarts instead of freezing, and a
/// value from the future is never current.
#[test]
fn a_clock_step_back_restarts_the_series_and_future_values_are_stale() {
    let a = id("a");
    let mut store = Store::new([(a.clone(), 100.0, 30)]);
    let t = DAY + 12 * HOUR;
    store.push(&a, Quantity::Power, 42.0, t, Flags::default());
    assert_eq!(
        classify(Quantity::Power, 1.0, t + 10, t, 30, Flags::default(), 100.0),
        Quality::Stale
    );
    assert_eq!(
        store.now(&a, t - HOUR).unwrap().quality,
        Quality::Stale,
        "42 kW is dated an hour ahead"
    );
    assert_eq!(
        store.push(&a, Quantity::Power, 1.0, t - HOUR, Flags::default()),
        Pushed::Reset
    );
    let now = store.now(&a, t - HOUR).unwrap();
    assert_eq!(
        (now.power.unwrap().value, now.quality),
        (1.0, Quality::Good)
    );
    assert_eq!(
        store.push(&a, Quantity::Power, 2.0, t - HOUR - 10, Flags::default()),
        Pushed::Dropped
    );
    let q = store.quarters(&a, DAY, DAY + 24 * HOUR, t - HOUR + 60);
    assert!(
        q.iter().all(|q| q.start <= t - HOUR),
        "no quarter from the future survives: {q:?}"
    );
}

/// Review M1: a state-of-charge value opening the next quarter does not cost the held power its time.
#[test]
fn a_soc_value_at_a_quarter_boundary_keeps_the_power_time() {
    let a = id("a");
    let q = quarter_start(DAY + 10 * HOUR);
    let mut store = Store::new([(a.clone(), 100.0, 60)]);
    let mut t = q;
    while t < q + 1800 {
        store.push(&a, Quantity::Soc, 50.0, t, Flags::default()); // SoC first, as IEC 104 may send it
        store.push(&a, Quantity::Power, 10.0, t, Flags::default());
        t += 10;
    }
    let first = store.quarters(&a, q, q + 900, q + 1800)[0];
    assert!((first.good_share - 1.0).abs() < 2e-3, "{first:?}");
}

/// Review M2, L2: the first loss is kept and the outage is not credited as good time.
#[test]
fn going_offline_keeps_the_first_loss_and_stops_crediting_power() {
    let a = id("a");
    let q = quarter_start(DAY + 10 * HOUR);
    let mut store = Store::new([(a.clone(), 100.0, 600)]);
    store.push(&a, Quantity::Power, 10.0, q, Flags::default());
    store.set_offline(&a, Some(q + 60));
    store.set_offline(&a, Some(q + 300)); // a failed reconnect later
    assert_eq!(store.now(&a, q + 400).unwrap().offline_since, Some(q + 60));
    store.push(&a, Quantity::Power, 10.0, q + 600, Flags::default());
    let quarter = store.quarters(&a, q, q + 900, q + 600)[0];
    assert!(
        (quarter.good_share - 60.0 / 900.0).abs() < 2e-3,
        "only the minute before the loss: {quarter:?}"
    );
}

/// Review H1: an asset at any instant costs O(1) — 10,000 assets late in the day stay fast.
#[test]
fn the_simulator_is_fast_at_any_time_of_day() {
    let (toml, csv) = flexpool_portfolio::demo::generate(10_000, 3);
    let p = flexpool_portfolio::parse(&toml, &csv).unwrap();
    let sim = Simulator::new(1, vec![]);
    let started = std::time::Instant::now();
    let mut feed = 0.0;
    for asset in p.assets() {
        feed += sim
            .now(asset, DAY + 23 * HOUR + 50 * 60)
            .power
            .map_or(0.0, |r| r.value);
    }
    assert!(feed.is_finite());
    assert!(
        started.elapsed() < std::time::Duration::from_secs(2),
        "{:?} for 10,000 assets",
        started.elapsed()
    );
}

/// delivery/FR-001: a dispatched battery follows its setpoints, its state of charge moves with the
/// losses in closed form, and a trip reports good values of 0 kW; outside the schedule it keeps its
/// own pattern; the simulator stays a pure function of time.
#[test]
fn a_dispatched_battery_follows_its_schedule_and_a_trip_delivers_nothing() {
    use flexpool_telemetry::sim::Dispatch;
    let p = demo();
    let bess = p.assets().find(|a| a.kind == AssetKind::Battery).unwrap();
    let energy = flexpool_telemetry::energy_kwh(bess).unwrap();
    let rated = flexpool_telemetry::rated_kw(bess);
    // Discharge at half power for an hour from 18:00, then charge at half power for an hour.
    let units: Vec<(i64, f64)> = (0..96)
        .map(|k| {
            let start = DAY + k * 900;
            let kw = match k {
                72..76 => 0.5 * rated,
                76..80 => -0.5 * rated,
                _ => 0.0,
            };
            (start, kw)
        })
        .collect();
    let mut sim = Simulator::new(
        4,
        vec![Fault {
            asset: bess.id.clone(),
            kind: FaultKind::Tripped,
            from: DAY + 19 * HOUR + 1800,
            to: DAY + 20 * HOUR,
        }],
    );
    let before = sim.now(bess, DAY + 18 * HOUR + 600);
    sim.dispatch(
        bess.id.clone(),
        Dispatch::new(units.clone(), 900, 50.0, energy, 0.81),
    );
    sim.dispatch(
        bess.id.clone(),
        Dispatch::new(units, 900, 50.0, energy, 0.81),
    );
    let at = |t: i64| sim.now(bess, t);
    let d = at(DAY + 18 * HOUR + 600);
    assert_eq!(d.quality, Quality::Good);
    assert!(
        (d.power.unwrap().value - 0.5 * rated).abs() < 1e-9,
        "follows the setpoint"
    );
    assert_ne!(
        Some(d.power.unwrap().value),
        before.power.map(|p| p.value),
        "the schedule replaced its own pattern"
    );
    // An hour of discharge at 0.5 C with 90 % one-way efficiency: 0.5 × rated / 0.9 kWh drawn.
    let soc_end = at(DAY + 19 * HOUR).soc.unwrap().value;
    let drawn = 0.5 * rated / 0.9 / energy * 100.0;
    assert!(
        (50.0 - drawn - soc_end).abs() < 0.2,
        "{soc_end} vs {}",
        50.0 - drawn
    );
    let charging = at(DAY + 19 * HOUR + 600);
    assert!((charging.power.unwrap().value + 0.5 * rated).abs() < 1e-9);
    // Tripped: good values, 0 kW, the state of charge held.
    let tripped = at(DAY + 19 * HOUR + 2400);
    assert_eq!(tripped.quality, Quality::Good);
    assert_eq!(tripped.power.unwrap().value, 0.0);
    let held = at(DAY + 19 * HOUR + 1800).soc.unwrap().value;
    assert!((tripped.soc.unwrap().value - held).abs() < 1e-9);
    let q = sim.quarters(
        bess,
        DAY + 19 * HOUR + 1800,
        DAY + 19 * HOUR + 2700,
        DAY + 20 * HOUR,
    );
    assert_eq!(
        q[0].mean_power_kw,
        Some(0.0),
        "a tripped quarter delivers nothing"
    );
    // Pure: the same instant, the same answer.
    assert_eq!(at(DAY + 18 * HOUR + 600), at(DAY + 18 * HOUR + 600));
}
