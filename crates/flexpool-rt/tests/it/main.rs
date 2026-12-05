//! The real-time plane against a seeded trace (033-afrr-loop): tolerance, backup, setpoint loss,
//! manual setpoint, limits and the plan check.

#![allow(clippy::unwrap_used, reason = "tests fail loudly")]

use std::collections::BTreeMap;

use flexpool_core::AssetId;
use flexpool_rt::{
    Accepted, BatteryDef, BatteryPlan, Controller, Event, GroupDef, GroupPlan, Held, ManualRefusal,
    Measured, Mode, Plan, Plant, Quarter, Refusal, SimBattery, Step, Tolerance, Trace, Verdict,
    check, digest,
};
use flexpool_telemetry::sim::{Fault, FaultKind};
use time::OffsetDateTime;

/// 2025-10-02T00:00:00+02:00, the demo's delivery day.
const DAY: i64 = 1_759_356_000;
/// 18:00 on that day.
const EVENING: i64 = DAY + 18 * 3600;

const TOL: Tolerance = Tolerance {
    allowed: 0.05,
    acceptable: 0.1,
    power_change_s: 300,
    allowed_share: 0.95,
};

fn at(t: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(t).unwrap()
}

/// The demo's RG Nord 1: Hamburg 20 + 10 MW, Kiel 15 MW.
fn group() -> GroupDef {
    GroupDef {
        id: "nord-rg1".into(),
        name: "RG Nord 1".into(),
        batteries: vec![
            BatteryDef {
                id: "bess-hamburg-1".into(),
                unit: "bess-hamburg".into(),
                rated_kw: 20_000,
            },
            BatteryDef {
                id: "bess-hamburg-2".into(),
                unit: "bess-hamburg".into(),
                rated_kw: 10_000,
            },
            BatteryDef {
                id: "bess-kiel-1".into(),
                unit: "bess-kiel".into(),
                rated_kw: 15_000,
            },
        ],
    }
}

/// A plan for the whole day: `award` kW both ways, operating points of `op` kW each.
fn plan(award: i64, op: i64, issued: i64) -> Plan {
    let g = group();
    Plan {
        day: "2025-10-02".into(),
        issued_at: at(issued),
        valid_from: at(DAY),
        valid_until: at(DAY + 86_400),
        journal_head: "sha256:00".into(),
        groups: vec![GroupPlan {
            id: g.id.clone(),
            batteries: g
                .batteries
                .iter()
                .map(|b| BatteryPlan {
                    id: b.id.clone(),
                    rated_kw: b.rated_kw,
                })
                .collect(),
            quarters: (0..96)
                .map(|i| Quarter {
                    start: at(DAY + i * 900),
                    afrr_pos_kw: award,
                    afrr_neg_kw: award,
                    operating_kw: vec![op; 3],
                })
                .collect(),
        }],
    }
}

fn held(p: Plan) -> Held {
    let mut h = Held::new();
    let d = digest(&serde_json::to_vec(&p).unwrap());
    h.hold(Accepted { plan: p, digest: d });
    h
}

fn plant() -> Plant {
    Plant::new(
        group()
            .batteries
            .iter()
            .map(|b| SimBattery {
                id: b.id.clone(),
                rated_kw: b.rated_kw as f64,
                energy_kwh: 2.0 * b.rated_kw as f64,
                soc: 0.5,
            })
            .collect(),
        7,
        0.9,
    )
}

fn kiel_trips(from: i64, to: i64) -> Vec<Fault> {
    vec![Fault {
        asset: AssetId::parse("bess-kiel-1").unwrap(),
        kind: FaultKind::Tripped,
        from,
        to,
    }]
}

/// Runs the loop from `from` for `secs` seconds: measure, decide, command.
fn run(
    c: &mut Controller,
    held: &Held,
    trace: &Trace,
    faults: &[Fault],
    from: i64,
    secs: i64,
) -> Vec<Step> {
    let mut p = plant();
    let mut steps = Vec::new();
    for t in from..from + secs {
        let m = p.step(t, faults);
        let mut targets = BTreeMap::new();
        if let Some((_, q)) = held.quarter("nord-rg1", t)
            && let Some(kw) = trace.kw("nord-rg1", t, q.afrr_pos_kw, q.afrr_neg_kw)
        {
            targets.insert("nord-rg1".to_owned(), kw);
        }
        let s = c.step(t, held, &targets, &m);
        p.command(&s.setpoints);
        steps.push(s);
    }
    steps
}

fn quarters(steps: &[Step]) -> Vec<flexpool_rt::QuarterVerdict> {
    steps
        .iter()
        .flat_map(|s| &s.events)
        .filter_map(|e| match e {
            Event::Quarter(v) => Some(v.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_group_follows_the_trace_within_tolerance() {
    let h = held(plan(20_000, 0, DAY));
    let mut c = Controller::new(vec![group()], 30, TOL);
    let steps = run(&mut c, &h, &Trace::new(7, vec![]), &[], EVENING, 3600 + 1);
    let q = quarters(&steps);
    assert_eq!(q.len(), 4, "{q:?}");
    for v in &q {
        assert!(v.passed, "{v:?}");
        assert_eq!(v.outside, 0, "{v:?}");
    }
}

#[test]
fn the_others_take_a_tripped_batterys_part() {
    let h = held(plan(20_000, 2_000, DAY));
    let mut c = Controller::new(vec![group()], 30, TOL);
    let faults = kiel_trips(EVENING + 600, EVENING + 2_400);
    // Two minutes before the judged hour: the batteries reach their operating points.
    let steps = run(
        &mut c,
        &h,
        &Trace::new(7, vec![]),
        &faults,
        EVENING - 120,
        3720 + 1,
    );
    let q: Vec<_> = quarters(&steps)
        .into_iter()
        .filter(|v| v.seconds == 900)
        .collect();
    assert_eq!(q.len(), 4, "{q:?}");
    // The quarter of the trip loses the seconds until Hamburg has taken over — no more than five;
    // every other quarter passes, the trip still lasting.
    assert!(q[0].outside + q[0].acceptable <= 5, "{:?}", q[0]);
    for v in &q[1..] {
        assert!(v.passed, "{v:?}");
    }
    // While Kiel is down, its setpoint is 0 and Hamburg carries the group.
    let s = &steps[1_320];
    let kiel = s
        .setpoints
        .iter()
        .find(|(id, _)| id == "bess-kiel-1")
        .unwrap()
        .1;
    assert_eq!(kiel, 0);
    let row = &s.rows[0];
    let hamburg: i64 = s
        .setpoints
        .iter()
        .filter(|(id, _)| id.starts_with("bess-hamburg"))
        .map(|(_, kw)| kw)
        .sum();
    assert!(
        (hamburg - (row.operating_kw + row.setpoint_kw)).abs() < 1_500,
        "{hamburg} {row:?}"
    );
}

#[test]
fn a_lost_setpoint_ramps_the_reserve_to_zero() {
    let h = held(plan(20_000, 0, DAY));
    let mut c = Controller::new(vec![group()], 30, TOL);
    let gap = flexpool_rt::Gap {
        group: "nord-rg1".into(),
        from: EVENING + 600,
        to: EVENING + 645,
    };
    let steps = run(&mut c, &h, &Trace::new(7, vec![gap]), &[], EVENING, 1_200);
    let before = steps[599].rows[0].setpoint_kw;
    // Within the timeout the last target holds.
    assert_eq!(steps[629].rows[0].mode, Mode::Following);
    assert_eq!(
        steps[629].rows[0].setpoint_kw,
        steps[599].rows[0].setpoint_kw
    );
    // The 31st second without a setpoint: lost, journaled once.
    let lost = &steps[630];
    assert_eq!(lost.rows[0].mode, Mode::SetpointLost);
    assert!(
        lost.events
            .iter()
            .any(|e| matches!(e, Event::SetpointLost { t, .. } if *t == EVENING + 630))
    );
    assert_eq!(
        steps
            .iter()
            .flat_map(|s| &s.events)
            .filter(|e| matches!(e, Event::SetpointLost { .. }))
            .count(),
        1
    );
    // Falls by the award per 300 s each second.
    let slope = (steps[633].rows[0].setpoint_kw - steps[632].rows[0].setpoint_kw).abs();
    assert!(
        (slope - 67).abs() <= 1 || steps[633].rows[0].setpoint_kw == 0,
        "{slope}"
    );
    assert!(before.abs() > 0);
    // Back at 645: following again.
    assert_eq!(steps[645].rows[0].mode, Mode::Following);
    assert!(
        steps[645]
            .events
            .iter()
            .any(|e| matches!(e, Event::SetpointBack { .. }))
    );
}

#[test]
fn without_a_setpoint_the_reserve_ends_at_zero_and_stays() {
    let h = held(plan(20_000, 0, DAY));
    let mut c = Controller::new(vec![group()], 30, TOL);
    let gap = flexpool_rt::Gap {
        group: "nord-rg1".into(),
        from: EVENING + 120,
        to: EVENING + 1_200,
    };
    let steps = run(&mut c, &h, &Trace::new(7, vec![gap]), &[], EVENING, 1_200);
    let ramp_end = 120 + 30 + 301;
    for s in &steps[ramp_end..] {
        assert_eq!(s.rows[0].setpoint_kw, 0);
        assert_eq!(s.rows[0].mode, Mode::SetpointLost);
    }
}

#[test]
fn a_manual_setpoint_is_bounded_and_ends_with_the_tso() {
    let h = held(plan(20_000, 0, DAY));
    let mut c = Controller::new(vec![group()], 30, TOL);
    let trace = Trace::new(
        7,
        vec![flexpool_rt::Gap {
            group: "nord-rg1".into(),
            from: EVENING + 60,
            to: EVENING + 400,
        }],
    );
    let mut p = plant();
    // While following, a manual setpoint is refused.
    let mut targets = BTreeMap::new();
    targets.insert("nord-rg1".to_owned(), 5_000.0);
    let m = p.step(EVENING, &[]);
    c.step(EVENING, &h, &targets, &m);
    assert_eq!(
        c.set_manual("nord-rg1", 12_000, "op", "TSO by phone", EVENING),
        Err(ManualRefusal::TsoPresent)
    );
    let mut manual_from = None;
    for t in EVENING + 1..EVENING + 600 {
        let m = p.step(t, &[]);
        let mut targets = BTreeMap::new();
        if let Some(kw) = trace.kw("nord-rg1", t, 20_000, 20_000) {
            targets.insert("nord-rg1".to_owned(), kw);
        }
        if t == EVENING + 200 {
            assert_eq!(c.mode("nord-rg1").unwrap().0, Mode::SetpointLost);
            // 30 MW asked on a 20 MW award: refused, with the bound named.
            assert_eq!(
                c.set_manual("nord-rg1", 30_000, "op", "TSO by phone, 19:11", t),
                Err(ManualRefusal::BeyondAward(20_000, 20_000))
            );
            c.set_manual("nord-rg1", 20_000, "op", "TSO by phone, 19:11", t)
                .unwrap();
            manual_from = Some(t);
        }
        let s = c.step(t, &h, &targets, &m);
        p.command(&s.setpoints);
        if t > EVENING + 200 && t < EVENING + 400 {
            assert_eq!(s.rows[0].mode, Mode::Manual);
            assert_eq!(s.rows[0].setpoint_kw, 20_000);
        }
        if t == EVENING + 400 {
            assert_eq!(s.rows[0].mode, Mode::Following);
            assert!(
                s.events
                    .iter()
                    .any(|e| matches!(e, Event::ManualEnded { why, .. } if why == "tso-back"))
            );
        }
    }
    assert!(manual_from.is_some());
    assert!(c.mode("nord-rg1").unwrap().1.is_none());
}

#[test]
fn no_setpoint_beyond_rated_power_or_reserve_beyond_the_award() {
    // Seeded random targets, awards and operating points.
    let mut x: u64 = 0x2545_F491_4F6C_DD1D;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    for round in 0..40 {
        let award = i64::try_from(next() % 45_000).unwrap();
        let op = i64::try_from(next() % 20_000).unwrap() - 10_000;
        let h = held(plan(award, op, DAY));
        let mut c = Controller::new(vec![group()], 30, TOL);
        let mut p = plant();
        for t in EVENING..EVENING + 120 {
            let m = p.step(t, &[]);
            let mut targets = BTreeMap::new();
            let raw = (next() % 200_000) as f64 - 100_000.0;
            if round % 3 != 0 || t % 50 < 10 {
                targets.insert("nord-rg1".to_owned(), raw);
            }
            let s = c.step(t, &h, &targets, &m);
            for (id, kw) in &s.setpoints {
                let rated = group()
                    .batteries
                    .iter()
                    .find(|b| &b.id == id)
                    .unwrap()
                    .rated_kw;
                assert!(kw.abs() <= rated, "{id} {kw} > {rated}");
            }
            let r = &s.rows[0];
            assert!(r.setpoint_kw <= award && r.setpoint_kw >= -award, "{r:?}");
            p.command(&s.setpoints);
        }
    }
}

#[test]
fn without_a_plan_everything_is_zero_and_its_end_is_said() {
    let mut p = plan(20_000, 3_000, DAY);
    p.valid_until = at(EVENING + 120);
    p.groups[0].quarters.retain(|q| q.start < at(EVENING + 120));
    let h = held(p);
    let mut c = Controller::new(vec![group()], 30, TOL);
    let steps = run(&mut c, &h, &Trace::new(7, vec![]), &[], EVENING, 300);
    let end = &steps[120];
    assert_eq!(end.rows[0].mode, Mode::NoPlan);
    assert!(end.setpoints.iter().all(|(_, kw)| *kw == 0));
    assert!(
        end.events
            .iter()
            .any(|e| matches!(e, Event::PlanExpired { .. }))
    );
    assert_eq!(
        steps[200]
            .events
            .iter()
            .filter(|e| matches!(e, Event::PlanExpired { .. }))
            .count(),
        0
    );
}

#[test]
fn rows_name_technical_units_never_batteries() {
    let h = held(plan(20_000, 0, DAY));
    let mut c = Controller::new(vec![group()], 30, TOL);
    let steps = run(&mut c, &h, &Trace::new(7, vec![]), &[], EVENING, 10);
    let json = serde_json::to_string(&steps.last().unwrap().rows).unwrap();
    assert!(
        !json.contains("bess-hamburg-1") && !json.contains("bess-kiel-1"),
        "{json}"
    );
    assert_eq!(steps.last().unwrap().rows[0].units_kw.len(), 2);
}

#[test]
fn the_plan_check_refuses_what_the_core_cannot_trust() {
    let groups = vec![group()];
    let p = plan(20_000, 0, DAY + 10);
    let d = digest(&serde_json::to_vec(&p).unwrap());
    assert_eq!(check(&p, &d, &groups, None), Ok(Verdict::Newer));
    let held = Accepted {
        plan: p.clone(),
        digest: d.clone(),
    };
    assert_eq!(check(&p, &d, &groups, Some(&held)), Ok(Verdict::Same));
    // An older plan correctly signed: rollback.
    let old = plan(20_000, 0, DAY);
    let od = digest(&serde_json::to_vec(&old).unwrap());
    assert_eq!(
        check(&old, &od, &groups, Some(&held)),
        Err(Refusal::Rollback)
    );
    // As old, but different: conflict.
    let other = plan(10_000, 0, DAY + 10);
    let xd = digest(&serde_json::to_vec(&other).unwrap());
    assert_eq!(
        check(&other, &xd, &groups, Some(&held)),
        Err(Refusal::Conflict)
    );
    // A battery beyond its rated power.
    let mut big = plan(20_000, 0, DAY + 20);
    big.groups[0].batteries[0].rated_kw = 50_000;
    assert_eq!(
        check(&big, "x", &groups, None).unwrap_err().code(),
        "beyond-limits"
    );
    // An operating point beyond the battery.
    let mut op = plan(20_000, 0, DAY + 20);
    op.groups[0].quarters[3].operating_kw[2] = 16_000;
    assert_eq!(
        check(&op, "x", &groups, None).unwrap_err().code(),
        "beyond-limits"
    );
    // An award beyond the group's batteries.
    let award = plan(46_000, 0, DAY + 20);
    assert_eq!(
        check(&award, "x", &groups, None).unwrap_err().code(),
        "beyond-limits"
    );
    // A battery the core does not know.
    let mut unknown = plan(20_000, 0, DAY + 20);
    unknown.groups[0].batteries[1].id = "home-nord-00001-bat".into();
    assert_eq!(
        check(&unknown, "x", &groups, None),
        Err(Refusal::UnknownBattery("home-nord-00001-bat".into()))
    );
    // A group the core does not know.
    let mut g = plan(20_000, 0, DAY + 20);
    g.groups[0].id = "sued-rg1".into();
    assert_eq!(
        check(&g, "x", &groups, None),
        Err(Refusal::UnknownGroup("sued-rg1".into()))
    );
}

#[test]
fn the_timeout_is_never_longer_than_thirty_seconds() {
    let c = Controller::new(vec![group()], 600, TOL);
    assert_eq!(c.timeout_s(), 30);
}

#[test]
fn the_loop_is_deterministic() {
    let h = held(plan(20_000, 1_000, DAY));
    let a = run(
        &mut Controller::new(vec![group()], 30, TOL),
        &h,
        &Trace::new(7, vec![]),
        &kiel_trips(EVENING + 60, EVENING + 200),
        EVENING,
        400,
    );
    let b = run(
        &mut Controller::new(vec![group()], 30, TOL),
        &h,
        &Trace::new(7, vec![]),
        &kiel_trips(EVENING + 60, EVENING + 200),
        EVENING,
        400,
    );
    assert_eq!(a, b);
}

#[test]
fn an_hour_of_seconds_is_quick() {
    let h = held(plan(20_000, 0, DAY));
    let mut c = Controller::new(vec![group()], 30, TOL);
    let mut p = plant();
    let trace = Trace::new(7, vec![]);
    let mut m: BTreeMap<String, Measured> = BTreeMap::new();
    for t in EVENING..EVENING + 3_600 {
        m = p.step(t, &[]);
        let mut targets = BTreeMap::new();
        targets.insert(
            "nord-rg1".to_owned(),
            trace.kw("nord-rg1", t, 20_000, 20_000).unwrap(),
        );
        let s = c.step(t, &h, &targets, &m);
        p.command(&s.setpoints);
    }
    assert_eq!(m.len(), 3);
}

fn wh(kws: i64) -> u64 {
    (kws.unsigned_abs() * 1000 + 1800) / 3600
}

#[test]
fn a_quarter_states_its_afrr_energy_to_the_wh() {
    // 035-afrr-energy/FR-001, SC-002: requested and delivered equal the rows summed; accepted
    // never exceeds delivered and lies in the setpoint's direction.
    let h = held(plan(20_000, 0, DAY));
    let mut c = Controller::new(vec![group()], 30, TOL);
    let steps = run(&mut c, &h, &Trace::new(7, vec![]), &[], EVENING, 900 + 1);
    let q = quarters(&steps);
    assert_eq!(q.len(), 1, "{q:?}");
    let v = &q[0];
    let rows: Vec<_> = steps
        .iter()
        .flat_map(|s| &s.rows)
        .filter(|r| r.on && r.t < EVENING + 900)
        .collect();
    let split = |f: &dyn Fn(&&flexpool_rt::Row) -> i64| {
        let pos: i64 = rows.iter().map(f).filter(|k| *k > 0).sum();
        let neg: i64 = rows.iter().map(f).filter(|k| *k < 0).sum();
        (wh(pos), wh(neg))
    };
    assert_eq!(
        (v.requested_pos_wh, v.requested_neg_wh),
        split(&|r| r.setpoint_kw)
    );
    assert_eq!(
        (v.delivered_pos_wh, v.delivered_neg_wh),
        split(&|r| r.reserve_kw.unwrap_or(0))
    );
    assert!(
        v.requested_pos_wh + v.requested_neg_wh > 0,
        "the trace asked for energy: {v:?}"
    );
    assert!(
        v.accepted_pos_wh <= v.delivered_pos_wh && v.accepted_neg_wh <= v.delivered_neg_wh,
        "{v:?}"
    );
    assert!(v.accepted_pos_wh + v.accepted_neg_wh > 0, "{v:?}");
}

#[test]
fn delivery_beyond_the_acceptance_channel_is_not_accepted() {
    // 035-afrr-energy/SR-002: the batteries deliver far more than asked; only the part inside
    // the corridor widened by the acceptable tolerance is accepted.
    let h = held(plan(20_000, 0, DAY));
    let mut c = Controller::new(vec![group()], 30, TOL);
    let mut targets = BTreeMap::new();
    targets.insert("nord-rg1".to_owned(), 10_000.0);
    let mut measured = BTreeMap::new();
    for b in group().batteries {
        measured.insert(
            b.id.clone(),
            Measured {
                kw: Some(b.rated_kw as f64),
                available: true,
                can_discharge: true,
                can_charge: true,
            },
        );
    }
    let mut steps = Vec::new();
    for t in EVENING..=EVENING + 900 {
        steps.push(c.step(t, &h, &targets, &measured));
    }
    let q = quarters(&steps);
    let v = &q[0];
    let b = (TOL.acceptable * 20_000.0) as i64;
    let expected: i64 = steps
        .iter()
        .flat_map(|s| &s.rows)
        .filter(|r| r.on && r.t < EVENING + 900 && r.setpoint_kw > 0)
        .map(|r| r.reserve_kw.unwrap_or(0).clamp(0, r.high_kw + b))
        .sum();
    assert_eq!(v.delivered_pos_wh, wh(45_000 * 900), "{v:?}");
    assert!(v.accepted_pos_wh < v.delivered_pos_wh / 2, "{v:?}");
    assert!(
        v.accepted_pos_wh.abs_diff(wh(expected)) <= 1,
        "{v:?} vs {}",
        wh(expected)
    );
    assert_eq!(v.accepted_neg_wh, 0);
}
