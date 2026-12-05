//! The operating test of the PQ conditions v1.05, rehearsed (032-pq-evidence).

#![allow(clippy::unwrap_used, reason = "tests fail loudly")]

use flexpool_core::AssetId;
use flexpool_pq::{Battery, Params, PhaseKind, Product, Seconds, evaluate, programme, respond};
use flexpool_rules::RuleBook;
use flexpool_telemetry::sim::{Fault, FaultKind};
use time::macros::date;

const START: i64 = 1_759_294_800; // 2025-10-01T07:00:00+02:00

fn params() -> Params {
    Params::from_rules(&RuleBook::bundled().unwrap(), date!(2025 - 10 - 01)).unwrap()
}

/// The demo's RG Nord 1: 45 MW, 90 MWh, half full.
fn group() -> Vec<Battery> {
    [
        ("bess-hamburg-1", "bess-hamburg", 20_000.0),
        ("bess-hamburg-2", "bess-hamburg", 10_000.0),
        ("bess-kiel-1", "bess-kiel", 15_000.0),
    ]
    .into_iter()
    .map(|(id, unit, kw)| Battery {
        id: AssetId::parse(id).unwrap(),
        unit: unit.into(),
        rated_kw: kw,
        energy_kwh: 2.0 * kw,
        soc: 0.5,
    })
    .collect()
}

fn rehearse(
    product: Product,
    kw: f64,
    batteries: &[Battery],
    faults: &[Fault],
) -> (Seconds, flexpool_pq::Evaluation) {
    let p = params();
    let phases = programme(kw, START, p.phase_s);
    let s = respond(&phases, batteries, faults, 7, 0.88);
    let e = evaluate(product, kw, &phases, &s, batteries, &p);
    (s, e)
}

#[test]
fn the_programme_is_nine_phases_positive_then_negative() {
    let phases = programme(25_000.0, START, 900);
    assert_eq!(phases.len(), 9);
    let dirs: Vec<i8> = phases.iter().map(|p| p.direction).collect();
    assert_eq!(dirs, [0, 1, 0, 1, 0, -1, 0, -1, 0]);
    assert_eq!(phases[1].kind, PhaseKind::Activation);
    assert!((phases[5].setpoint_kw + 25_000.0).abs() < 1e-9);
    assert_eq!(phases[8].end - phases[0].start, 8_100);
}

/// SC-002: the conditions' worked example (2.3.3): MIN{38, 39} − MAX{−1, 2, 0} = 36 MW.
#[test]
fn sc_002_the_worked_example_is_36_mw() {
    let p = params();
    let phases = programme(38_000.0, START, p.phase_s);
    let means = [
        -1_000.0, 38_000.0, 2_000.0, 39_000.0, 0.0, -38_000.0, 0.0, -38_000.0, 0.0,
    ];
    let mut s = Seconds {
        start: START,
        ..Seconds::default()
    };
    for (ph, m) in phases.iter().zip(means) {
        for _ in ph.start..ph.end {
            s.setpoint_kw.push(ph.setpoint_kw);
            s.actual_kw.push(m);
            s.storage_limited.push(false);
        }
    }
    let e = evaluate(Product::Afrr, 36_000.0, &phases, &s, &group(), &p);
    assert!(
        (e.directions[0].prequalifiable_kw - 36_000.0).abs() < 1e-6,
        "{:?}",
        e.directions[0].prequalifiable_kw
    );
    assert!((e.directions[1].prequalifiable_kw - 38_000.0).abs() < 1e-6);
}

#[test]
fn a_healthy_group_passes_fcr_at_its_marketable_power() {
    let (s, e) = rehearse(Product::Fcr, 36_000.0, &group(), &[]);
    assert!(e.passed, "{:?}", e.failure);
    for d in &e.directions {
        assert!(
            (d.prequalifiable_kw - 36_000.0).abs() < 360.0,
            "{}",
            d.prequalifiable_kw
        );
        for ph in &d.phases {
            assert_eq!(ph.counts.outside, 0);
            assert!(ph.counts.allowed_share() >= 0.95);
        }
        // FCR reaches the setpoint well inside 30 s.
        let a = &d.phases[1];
        assert!(a.pcp_end - a.start <= 30);
        assert_eq!(a.reached, Some(true));
    }
    assert_eq!(s.actual_kw.len(), 8_100);
    assert_eq!(e.periods.len(), 8_100);
    assert_eq!(s.units, ["bess-hamburg", "bess-kiel"]);
}

#[test]
fn a_healthy_group_passes_afrr_with_a_reaction_within_30_s() {
    let (_, e) = rehearse(Product::Afrr, 45_000.0, &group(), &[]);
    assert!(e.passed, "{:?}", e.failure);
    for d in &e.directions {
        for ph in d.phases.iter().skip(1) {
            assert!(ph.reaction_s.unwrap() <= 30, "{ph:?}");
        }
    }
    assert!(e.storage.iter().all(|s| s.passed));
}

#[test]
fn a_battery_tripped_during_an_activation_fails_that_phase() {
    let faults = [Fault {
        asset: AssetId::parse("bess-kiel-1").unwrap(),
        kind: FaultKind::Tripped,
        from: START + 900 + 400,
        to: START + 900 + 700,
    }];
    let (_, e) = rehearse(Product::Afrr, 45_000.0, &group(), &faults);
    assert!(!e.passed);
    // The phase with the trip falls out of its band.
    let ph = &e.directions[0].phases[1];
    assert!(!ph.passed && ph.counts.outside > 0, "{ph:?}");
    assert_eq!(e.failure.unwrap().direction, Some(1));
}

#[test]
fn a_battery_offline_throughout_proves_less_than_claimed() {
    let faults = [Fault {
        asset: AssetId::parse("bess-kiel-1").unwrap(),
        kind: FaultKind::Offline,
        from: START - 60,
        to: START + 9_000,
    }];
    let (s, e) = rehearse(Product::Afrr, 45_000.0, &group(), &faults);
    assert!(!e.passed);
    assert_eq!(e.failure.unwrap().check, "claimed-power");
    assert!((e.directions[0].prequalifiable_kw - 30_000.0).abs() < 500.0);
    // Kiel's unit reported nothing.
    assert!(s.unit_kw[1].iter().all(Option::is_none));
}

#[test]
fn an_emptying_storage_fails_and_says_so() {
    let mut g = group();
    for b in &mut g {
        b.soc = 0.1;
    }
    let (_, e) = rehearse(Product::Afrr, 45_000.0, &g, &[]);
    assert!(!e.passed);
    assert!(e.directions[0].phases.iter().any(|p| p.storage_limited));
}

#[test]
fn the_storage_checks_hold_at_their_limits() {
    let p = params();
    // FCR: 45 MW rated allows 36 MW (eq. 3.9); 90 MWh allows far more (3.1.5).
    let (_, ok) = rehearse(Product::Fcr, 36_000.0, &group(), &[]);
    assert!(ok.storage.iter().all(|s| s.passed));
    let fcr_power = ok.storage.iter().find(|s| s.id == "fcr-power").unwrap();
    assert!((fcr_power.limit - 45_000.0).abs() < 1e-6);
    let fcr_energy = ok.storage.iter().find(|s| s.id == "fcr-energy").unwrap();
    assert!((fcr_energy.limit - 36_000.0 * 55.0 / 60.0).abs() < 1e-6);
    let (_, over) = rehearse(Product::Fcr, 37_000.0, &group(), &[]);
    assert_eq!(over.failure.unwrap().check, "fcr-power");
    // aFRR: 90 MWh holds 60 minutes of 45 MW in each direction, not of 46.
    let mut g = group();
    g[0].rated_kw = 21_000.0;
    let phases = programme(46_000.0, START, p.phase_s);
    let s = respond(&phases, &g, &[], 7, 0.88);
    let e = evaluate(Product::Afrr, 46_000.0, &phases, &s, &g, &p);
    let a = e.storage.iter().find(|s| s.id == "afrr-energy").unwrap();
    assert!(!a.passed && (a.limit - 92_000.0).abs() < 1e-6);
}

#[test]
fn the_same_inputs_give_the_same_seconds() {
    let (a, _) = rehearse(Product::Fcr, 30_000.0, &group(), &[]);
    let (b, _) = rehearse(Product::Fcr, 30_000.0, &group(), &[]);
    assert_eq!(a, b);
    let p = params();
    let phases = programme(30_000.0, START, p.phase_s);
    let c = respond(&phases, &group(), &[], 8, 0.88);
    assert_ne!(a.actual_kw, c.actual_kw, "another seed, other noise");
}
