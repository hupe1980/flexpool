//! What a pool's batteries can deliver together: the summed battery, the members, the inner hull
//! (048).

use flexpool_plan::{Member, Members, members_of, shares};

const RT: f64 = 0.88;

fn mixed() -> Members {
    Members::new(
        &[
            Member {
                power_mw: 1.0,
                energy_mwh: 4.0,
            },
            Member {
                power_mw: 1.0,
                energy_mwh: 0.5,
            },
        ],
        RT,
    )
    .unwrap()
}

/// 048-pool-envelope/SR-001: the summed battery promises a block its members cannot deliver; the
/// members' own answer is what one split delivers, and the summed block leaves a named shortfall.
#[test]
fn sr_001_the_summed_battery_overstates_a_mixed_pool() {
    let m = mixed();
    let (exact, summed) = (
        m.sustained(0, 8, 96, 0.25, true).unwrap(),
        m.summed().sustained(0, 8, 96, 0.25, true).unwrap(),
    );
    // Two hours from half full: the small battery holds 0.2 MWh above its floor, the large 1.6.
    let eta = RT.sqrt();
    assert!((exact - (1.6 + 0.2) * eta / 2.0).abs() < 1e-4, "{exact}");
    assert!((summed - 1.8 * eta / 2.0).abs() < 1e-4, "{summed}");
    // Over one hour the summed battery runs at 2 MW; the small battery cannot hold 1 MW that long.
    let block = m.summed().sustained(0, 4, 96, 0.25, true).unwrap();
    let alone = m.sustained(0, 4, 96, 0.25, true).unwrap();
    assert!(block > alone + 0.1, "{block} against {alone}");
    let mut net = vec![0.0; 96];
    net[..4].fill(block);
    let f = m.follow(&net, 0.25).unwrap();
    assert!(!f.follows());
    assert!(f.first_short().is_some() && f.worst_mw() > 0.1, "{f:?}");
    assert!(
        (f.short_mw.iter().sum::<f64>() * 0.25 - (block - alone) * 1.0).abs() < 0.05,
        "{f:?}"
    );
    // What the members can deliver, they follow.
    net[..4].fill(alone);
    assert!(m.follow(&net, 0.25).unwrap().follows());
}

/// Random schedules the shared battery can run, clipped to its power and its energy window.
fn schedules(b: Member, count: usize, seed: u64) -> Vec<Vec<f64>> {
    let mut x = seed;
    let mut next = move || {
        x = x
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (x >> 11) as f64 / (1u64 << 53) as f64
    };
    let eta = RT.sqrt();
    (0..count)
        .map(|_| {
            let mut soc = 0.5 * b.energy_mwh;
            (0..96)
                .map(|_| {
                    // Full power more often than not: the edges are where a split fails.
                    let u = next() * 2.0 - 1.0;
                    let mut net = (u * 1.6).clamp(-1.0, 1.0) * b.power_mw;
                    if net > 0.0 {
                        net = net.min((soc - 0.1 * b.energy_mwh) * eta / 0.25);
                        soc -= net * 0.25 / eta;
                    } else {
                        net = net.max(-(0.9 * b.energy_mwh - soc) / (eta * 0.25));
                        soc -= net * 0.25 * eta;
                    }
                    net
                })
                .collect()
        })
        .collect()
}

/// 048-pool-envelope/SR-001: the plan plans on the shared battery, and every schedule of it has a
/// split; the summed battery's schedules do not.
#[test]
fn sr_001_every_schedule_of_the_shared_battery_has_a_split() {
    let m = mixed();
    let shared = m.shared().unwrap();
    let total = m.total();
    assert!(shared.power_mw < total.power_mw && shared.energy_mwh < total.energy_mwh);
    assert!(
        (shared.energy_mwh / shared.power_mw - total.energy_mwh / total.power_mw).abs() < 1e-12,
        "the pool's own hours"
    );
    for net in schedules(shared, 20, 7) {
        let f = m.follow(&net, 0.25).unwrap();
        assert!(f.follows(), "{:?}", f.first_short());
    }
    let summed = schedules(total, 20, 7)
        .iter()
        .filter(|net| !m.follow(net, 0.25).unwrap().follows())
        .count();
    assert!(summed > 0, "the summed battery overstates at least one");
    // Equal batteries share without loss.
    let one = Member {
        power_mw: 0.005,
        energy_mwh: 0.0102,
    };
    let equal = Members::new(&[one; 40], RT).unwrap();
    let s = equal.shared().unwrap();
    assert!((s.power_mw - 0.2).abs() < 1e-12 && (s.energy_mwh - 0.408).abs() < 1e-12);
}

/// Whether `member`, carrying `share` of every interval of `net` (MW, quarter hours), stays within
/// its power and its 10–90 % state of charge from half full.
fn carries(member: Member, share: f64, net: &[f64]) -> bool {
    let eta = RT.sqrt();
    let mut soc = 0.5 * member.energy_mwh;
    net.iter().all(|n| {
        let p = n * share;
        soc -= if p > 0.0 {
            p * 0.25 / eta
        } else {
            p * 0.25 * eta
        };
        p.abs() <= member.power_mw + 1e-9
            && soc >= 0.1 * member.energy_mwh - 1e-9
            && soc <= 0.9 * member.energy_mwh + 1e-9
    })
}

/// 048-pool-envelope/SR-001: the shares the schedule is split by (dispatch, delivery, setpoints)
/// are a split of every schedule of the shared battery; shares by rated power are not.
#[test]
fn sr_001_split_by_shares_every_battery_carries_its_part() {
    let list = [
        Member {
            power_mw: 1.0,
            energy_mwh: 4.0,
        },
        Member {
            power_mw: 1.0,
            energy_mwh: 0.5,
        },
    ];
    let s = shares(&list);
    assert!((s.iter().sum::<f64>() - 1.0).abs() < 1e-12);
    // r = 4.5 / 2 = 2.25 h: the large battery counts 1 MW, the small one 0.5 / 2.25 MW.
    assert!(
        (s[1] - (0.5 / 2.25) / (1.0 + 0.5 / 2.25)).abs() < 1e-12,
        "{s:?}"
    );
    let shared = mixed().shared().unwrap();
    let all = schedules(shared, 40, 11);
    for net in &all {
        for (m, share) in list.iter().zip(&s) {
            assert!(carries(*m, *share, net), "{m:?} at {share}");
        }
    }
    let by_rated = all.iter().filter(|net| !carries(list[1], 0.5, net)).count();
    assert!(
        by_rated > 0,
        "half the schedule each asks too much of the small battery"
    );
    assert_eq!(shares(&[]), Vec::<f64>::new());
}

/// Equal batteries group into one kind, and then the sum is exact.
#[test]
fn equal_batteries_are_one_kind_and_sum_exactly() {
    let one = Member {
        power_mw: 0.005,
        energy_mwh: 0.0102,
    };
    let m = Members::new(&[one; 40], RT).unwrap();
    assert_eq!(m.kinds(), 1);
    for len in [2, 4, 8, 16] {
        let (a, b) = (
            m.sustained(10, len, 96, 0.25, false).unwrap(),
            m.summed().sustained(10, len, 96, 0.25, false).unwrap(),
        );
        assert!((a - b).abs() < 1e-6, "{len}: {a} {b}");
    }
    assert!(
        Members::new(
            &[Member {
                power_mw: 0.0,
                energy_mwh: 1.0
            }],
            RT
        )
        .is_err()
    );
    assert!(Members::new(&[one], 1.2).is_err());
}

/// 048-pool-envelope/SR-001, Lemma 1 of arXiv 2610.30428: every point of the inner hull has a
/// split, and the hull never promises more than the members can deliver.
#[test]
fn sr_001_the_inner_hull_never_promises_more_than_the_members() {
    let m = mixed();
    let hull = m.inner(32, 24, 1.0, 7).unwrap();
    for p in &hull.points {
        assert!(m.follow(p, 1.0).unwrap().follows(), "{p:?}");
    }
    for (from, len) in [(0, 1), (6, 2), (17, 3)] {
        for discharge in [true, false] {
            let inner = hull.sustained(from, len, discharge).unwrap();
            let exact = m.sustained(from, len, 24, 1.0, discharge).unwrap();
            assert!(inner <= exact + 1e-4, "{from}+{len}: {inner} > {exact}");
        }
    }
}

/// SC-002: a demo pool's day is checked in well under a second.
#[test]
fn a_demo_pool_is_checked_quickly() {
    let dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/portfolios/demo"
    );
    let p = flexpool_portfolio::parse(
        &std::fs::read_to_string(format!("{dir}/portfolio.toml")).unwrap(),
        &std::fs::read_to_string(format!("{dir}/assets.csv")).unwrap(),
    )
    .unwrap();
    let m = Members::new(&members_of(&p, "nord"), RT).unwrap();
    assert!(m.kinds() < 40, "{}", m.kinds());
    // Charge 15 MW from 07:00 to 09:00, discharge it from 13:00 to 15:00.
    let net: Vec<f64> = (0..96)
        .map(|t| match t {
            28..36 => -15.0,
            52..60 => 15.0,
            _ => 0.0,
        })
        .collect();
    let started = std::time::Instant::now();
    assert!(m.follow(&net, 0.25).unwrap().follows());
    let took = started.elapsed();
    assert!(
        took.as_secs_f64() < if cfg!(debug_assertions) { 5.0 } else { 1.0 },
        "{took:?}"
    );
}

/// The comparison of the summed battery, the members and the inner hull, printed: run with
/// `cargo test --release -p flexpool-plan --test it envelope::comparison -- --ignored --nocapture`.
#[test]
#[ignore = "prints the comparison for research.md"]
fn comparison() {
    let dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/portfolios/demo"
    );
    let p = flexpool_portfolio::parse(
        &std::fs::read_to_string(format!("{dir}/portfolio.toml")).unwrap(),
        &std::fs::read_to_string(format!("{dir}/assets.csv")).unwrap(),
    )
    .unwrap();
    for pool in ["nord", "sued"] {
        let members = members_of(&p, pool);
        let homes: Vec<Member> = members
            .iter()
            .copied()
            .filter(|m| m.power_mw < 0.1)
            .collect();
        for (name, list) in [(pool.to_owned(), members), (format!("{pool} homes"), homes)] {
            let m = Members::new(&list, RT).unwrap();
            println!("{name}: {} batteries, {} kinds", list.len(), m.kinds());
            for hours in [1, 2, 3, 4] {
                let len = 4 * hours;
                let exact = m.sustained(32, len, 96, 0.25, true).unwrap();
                let summed = m.summed().sustained(32, len, 96, 0.25, true).unwrap();
                println!(
                    "  {hours} h from 08:00: summed {summed:.3} MW, members {exact:.3} MW, over {:.1} %",
                    100.0 * (summed / exact - 1.0)
                );
            }
            for k in [16, 64, 180] {
                let started = std::time::Instant::now();
                let hull = m.inner(k, 24, 1.0, 11).unwrap();
                let built = started.elapsed();
                let exact = m.sustained(8, 2, 24, 1.0, true).unwrap();
                let inner = hull.sustained(8, 2, true).unwrap();
                println!(
                    "  hull of {k} directions (24 h): 2 h from 08:00 {inner:.3} of {exact:.3} MW ({:.0} %), built in {built:?}",
                    100.0 * inner / exact
                );
            }
        }
    }
}
