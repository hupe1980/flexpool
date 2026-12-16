//! Planning: scenarios, the LP's limits and duals, risk, orders, paper execution, no look-ahead.
#![expect(clippy::unwrap_used, reason = "tests")]

mod envelope;
mod heat;

use flexpool_core::BusinessDay;
use flexpool_forecast::{Forecast, Interval, Models, error_lag1};
use flexpool_plan::{
    Auction, Market, Risk, SCENARIOS, SOC_MAX, SOC_MIN, Side, Storage, Terms, draw, evaluate, plan,
    solve, track,
};
use flexpool_rules::{Ida, RuleBook};
use flexpool_sim::{Replay, Scenario};
use time::macros::{date, datetime};
use time::{Date, OffsetDateTime};

const POOL: Storage = Storage {
    power_mw: 30.0,
    energy_mwh: 60.0,
    round_trip: 0.88,
    cycle_cost: 0.0,
};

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

/// The blend forecast for `day` as of `at`, its correlation, and the scenarios.
fn inputs(r: &Replay, day: Date, at: OffsetDateTime) -> (Forecast, f64, Vec<Vec<f64>>, Market) {
    let rules = RuleBook::bundled().unwrap();
    let d = BusinessDay::new(day).unwrap();
    let view = r.series().at(at);
    let f = Models::new(&[]).forecast("blend", &view, &d, 15).unwrap();
    let rho = error_lag1("blend", &view, &d, 15);
    let market = Market::from_rules(&rules, day).unwrap();
    let s = draw(&f, rho, 42, market.lo, market.hi).unwrap();
    (f, rho, s, market)
}

fn starts(f: &Forecast) -> Vec<OffsetDateTime> {
    f.intervals.iter().map(|i| i.start).collect()
}

fn check_limits(p: &flexpool_plan::PoolPlan, s: &Storage) {
    for st in &p.steps {
        assert!(st.charge_mw >= 0.0 && st.discharge_mw >= 0.0, "{st:?}");
        assert!(
            st.charge_mw + st.discharge_mw <= s.power_mw + 1e-9,
            "{st:?}"
        );
        assert!(
            st.soc_mwh >= SOC_MIN * s.energy_mwh - 1e-9
                && st.soc_mwh <= SOC_MAX * s.energy_mwh + 1e-9,
            "{st:?}"
        );
    }
}

#[test]
fn scenarios_reproduce_the_forecast_quantiles() {
    // Over all scenarios the share below each quantile is close to its level.
    let r = replay_with("2025-10-02", 28);
    let (f, rho, s, market) = inputs(&r, date!(2025 - 10 - 02), datetime!(2025-10-01 08:00 UTC));
    assert_eq!(s.len(), SCENARIOS);
    let mut below = [0usize; 9];
    for path in &s {
        for (t, p) in path.iter().enumerate() {
            for (k, b) in below.iter_mut().enumerate() {
                *b += usize::from(*p <= f.intervals[t].q[k]);
            }
        }
    }
    #[expect(clippy::cast_precision_loss, reason = "test counts")]
    let n = (s.len() * f.intervals.len()) as f64;
    for (k, level) in flexpool_forecast::LEVELS.iter().enumerate() {
        #[expect(clippy::cast_precision_loss, reason = "test counts")]
        let share = below[k] as f64 / n;
        assert!((share - level).abs() < 0.05, "level {level}: {share}");
    }
    assert_eq!(
        s,
        draw(&f, rho, 42, market.lo, market.hi).unwrap(),
        "deterministic for a seed"
    );
}

/// plan/SR-004: at any price — extreme, negative — the limits hold.
#[test]
fn sr_004_limits_hold_at_any_price() {
    let rules = RuleBook::bundled().unwrap();
    let market = Market::from_rules(&rules, date!(2025 - 10 - 02)).unwrap();
    let day = BusinessDay::new(date!(2025 - 10 - 02)).unwrap();
    let starts: Vec<OffsetDateTime> = (0..96)
        .map(|k| day.start() + time::Duration::minutes(15 * k))
        .collect();
    let wild: Vec<Vec<f64>> = (0..50)
        .map(|s| {
            (0..96)
                .map(|t| match (s + t) % 7 {
                    0 => -500.0,
                    1 => 4000.0,
                    2 => -120.0,
                    3 => 0.0,
                    _ => f64::from(u8::try_from((s * 13 + t * 7) % 200).unwrap()) - 50.0,
                })
                .collect()
        })
        .collect();
    for risk in Risk::ALL {
        for storage in [
            POOL,
            Storage {
                cycle_cost: 25.0,
                round_trip: 0.6,
                ..POOL
            },
        ] {
            let p = plan(&storage, &wild, &starts, 0.25, risk, &market, None).unwrap();
            check_limits(&p, &storage);
            for o in &p.orders {
                let limit: f64 = o.limit.try_into().unwrap();
                assert!((-500.0..=4000.0).contains(&limit), "{o:?}");
                let mw: f64 = o.mw.try_into().unwrap();
                assert!(mw > 0.0 && mw <= storage.power_mw, "{o:?}");
            }
            let end = p.steps.last().unwrap().soc_mwh;
            assert!(
                end >= storage.energy_mwh * 0.5 - 1e-6,
                "ends at least half full: {end}"
            );
        }
    }
}

/// R4: the duals are water values — where a flow is interior, the order limit equals the price.
#[test]
fn water_values_price_the_orders() {
    let storage = Storage {
        power_mw: 10.0,
        energy_mwh: 1.0,
        round_trip: 0.81,
        cycle_cost: 0.0,
    };
    let s = solve(&storage, &[vec![10.0, 100.0]], 0.25, 0.0).unwrap();
    assert!(
        s.charge[0] > 0.1 && s.charge[0] < 9.9,
        "interior charge {s:?}"
    );
    assert!(
        s.discharge[1] > 0.1 && s.discharge[1] < 9.9,
        "interior discharge {s:?}"
    );
    let (ec, ed) = (storage.eta_charge(), storage.eta_discharge());
    assert!(
        (s.water_value[0] * ec - 10.0).abs() < 1e-3,
        "buy limit = price: {s:?}"
    );
    assert!(
        (s.water_value[1] / ed - 100.0).abs() < 1e-3,
        "sell limit = price: {s:?}"
    );
}

/// SC-002: cautious has a CVaR at least as high and an expected revenue at most as high as neutral.
#[test]
fn sc_002_risk_trades_expectation_for_the_tail() {
    let r = replay_with("2025-10-02", 28);
    let (f, _, s, market) = inputs(&r, date!(2025 - 10 - 02), datetime!(2025-10-01 08:00 UTC));
    let st = starts(&f);
    let n = plan(&POOL, &s, &st, 0.25, Risk::Neutral, &market, None).unwrap();
    let b = plan(&POOL, &s, &st, 0.25, Risk::Balanced, &market, None).unwrap();
    let c = plan(&POOL, &s, &st, 0.25, Risk::Cautious, &market, None).unwrap();
    eprintln!(
        "neutral {:?}\nbalanced {:?}\ncautious {:?}",
        n.revenue, b.revenue, c.revenue
    );
    let eps = 1e-3 * n.revenue.expected.abs().max(1.0);
    assert!(c.revenue.cvar10 >= n.revenue.cvar10 - eps);
    assert!(c.revenue.expected <= n.revenue.expected + eps);
    assert!(
        n.revenue.expected > 0.0 && !n.idle,
        "the demo day has a spread to earn"
    );
    for p in [&n, &b, &c] {
        check_limits(p, &POOL);
        // Sells above, buys below the water value; every order at a unit with a flow.
        for o in &p.orders {
            let step = p.steps.iter().find(|x| x.start == o.start).unwrap();
            match o.side {
                Side::Sell => assert!(step.discharge_mw > step.charge_mw),
                Side::Buy => assert!(step.charge_mw > step.discharge_mw),
            }
        }
    }
}

/// SC-003: after publication the committed plan earns, never more than perfect foresight.
#[test]
fn sc_003_paper_result_is_bounded_by_perfect_foresight() {
    let r = replay_with("2025-10-02", 28);
    let day = date!(2025 - 10 - 02);
    let (f, _, s, market) = inputs(&r, day, datetime!(2025-10-01 10:00 UTC));
    let st = starts(&f);
    let p = plan(&POOL, &s, &st, 0.25, Risk::Balanced, &market, None).unwrap();
    let d = BusinessDay::new(day).unwrap();
    let after = r.series().at(datetime!(2025-10-01 11:00 UTC));
    let prices: Vec<f64> = after
        .range(d.start(), d.end())
        .into_iter()
        .map(|o| o.value.value().try_into().unwrap())
        .collect();
    assert_eq!(prices.len(), 96);
    let o = evaluate(&p, &POOL, &st, &prices, 0.25, None).unwrap();
    eprintln!(
        "paper {:.0} perfect {:.0} capture {:?}",
        o.paper, o.perfect, o.capture
    );
    assert!(o.paper > 0.0, "{o:?}");
    assert!(o.paper <= o.perfect + 1e-6);
    assert_eq!(o.fills.len(), p.orders.len());
}

#[test]
fn a_flat_forecast_leaves_the_storage_idle() {
    let day = BusinessDay::new(date!(2025 - 10 - 02)).unwrap();
    let f = Forecast {
        day: day.date(),
        model: "flat".into(),
        issued_at: datetime!(2025-10-01 08:00 UTC),
        minutes: 15,
        intervals: (0..96)
            .map(|k| Interval {
                start: day.start() + time::Duration::minutes(15 * k),
                q: [80.0; 9],
            })
            .collect(),
    };
    let market = Market::from_rules(&RuleBook::bundled().unwrap(), day.date()).unwrap();
    let s = draw(&f, 0.9, 1, market.lo, market.hi).unwrap();
    let p = plan(&POOL, &s, &starts(&f), 0.25, Risk::Neutral, &market, None).unwrap();
    assert!(p.idle && p.orders.is_empty(), "{:?}", p.orders);
}

/// Edge case: the autumn DST day has 100 quarter hours, and the plan has as many steps.
#[test]
fn dst_days_have_their_own_length() {
    let r = replay_with("2025-10-26", 28);
    let (f, _, s, market) = inputs(&r, date!(2025 - 10 - 26), datetime!(2025-10-25 08:00 UTC));
    let p = plan(&POOL, &s, &starts(&f), 0.25, Risk::Balanced, &market, None).unwrap();
    assert_eq!(p.steps.len(), 100);
    check_limits(&p, &POOL);
}

/// plan/SR-003, SC-004: a plan before publication is the same with and without the day's prices.
#[test]
fn sr_003_plans_never_look_ahead() {
    let with_day = replay_with("2025-10-02", 29);
    let without = replay_with("2025-10-01", 28);
    let day = date!(2025 - 10 - 02);
    let at = datetime!(2025-10-01 08:00 UTC);
    let (fa, ra, sa, market) = inputs(&with_day, day, at);
    let (fb, rb, sb, _) = inputs(&without, day, at);
    assert_eq!((fa.clone(), ra), (fb, rb));
    let a = plan(
        &POOL,
        &sa,
        &starts(&fa),
        0.25,
        Risk::Balanced,
        &market,
        None,
    )
    .unwrap();
    let b = plan(
        &POOL,
        &sb,
        &starts(&fa),
        0.25,
        Risk::Balanced,
        &market,
        None,
    )
    .unwrap();
    assert_eq!(a, b);
}

/// SC-001: one pool's plan in under a second (release and debug builds alike in CI).
#[test]
fn sc_001_a_plan_takes_under_a_second() {
    let r = replay_with("2025-10-02", 28);
    let started = std::time::Instant::now();
    let (f, _, s, market) = inputs(&r, date!(2025 - 10 - 02), datetime!(2025-10-01 08:00 UTC));
    let mid = started.elapsed();
    let _ = plan(&POOL, &s, &starts(&f), 0.25, Risk::Cautious, &market, None).unwrap();
    let took = started.elapsed();
    eprintln!("inputs {mid:?}");
    eprintln!("plan took {took:?}");
    assert!(took.as_secs_f64() < 1.0, "{took:?}");
}

/// Backtest: over 14 past days, each planned at its own gate, the orders capture at
/// least 85 % of perfect foresight (the reference day set: seed 7, 2025-09-18 … 2025-10-01).
#[test]
fn backtest_captures_most_of_perfect_foresight() {
    let rules = RuleBook::bundled().unwrap();
    let r = replay_with("2025-10-02", 44);
    let (mut paper, mut perfect) = (0.0, 0.0);
    for back in 1..=14 {
        let day = date!(2025 - 10 - 02) - time::Duration::days(back);
        let d = BusinessDay::new(day).unwrap();
        let gate = rules.gate("da.gate", day).unwrap().0;
        let (minutes, _) = rules.da_mtu(day).unwrap();
        let view = r.series().at(gate);
        let f = Models::new(&[])
            .forecast("blend", &view, &d, minutes)
            .unwrap();
        let rho = error_lag1("blend", &view, &d, minutes);
        let market = Market::from_rules(&rules, day).unwrap();
        let s = draw(&f, rho, u64::try_from(back).unwrap(), market.lo, market.hi).unwrap();
        let hours = f64::from(minutes) / 60.0;
        let p = plan(&POOL, &s, &starts(&f), hours, Risk::Balanced, &market, None).unwrap();
        let prices: Vec<f64> = r
            .series()
            .at(gate + time::Duration::days(2))
            .range(d.start(), d.end())
            .into_iter()
            .map(|o| o.value.value().try_into().unwrap())
            .collect();
        let o = evaluate(&p, &POOL, &starts(&f), &prices, hours, None).unwrap();
        paper += o.paper;
        perfect += o.perfect;
    }
    eprintln!(
        "14 days: paper {paper:.0} perfect {perfect:.0} capture {:.3}",
        paper / perfect
    );
    assert!(paper / perfect >= 0.85, "capture {}", paper / perfect);
}

// ── 031: balancing reserve ────────────────────────────────────────────────

fn blocks_of(f: &Forecast) -> Vec<usize> {
    let day = BusinessDay::new(f.day).unwrap();
    let starts = flexpool_sim::synthetic::blocks(&day);
    f.intervals
        .iter()
        .map(|i| starts.iter().rposition(|s| *s <= i.start).unwrap())
        .collect()
}

fn held(r: [f64; 3], blocks: usize) -> Vec<[f64; 3]> {
    vec![r; blocks]
}

/// 031-balancing-bids/SR-003, SC-002: whatever the prices and the reserve, the schedule keeps
/// the power headroom in both directions and the endurance energy in every unit.
#[test]
fn sr_003_a_held_reserve_is_kept_at_any_prices() {
    use flexpool_plan::{AFRR_NEG, AFRR_POS, FCR, Reserve, ReserveKind, solve_with};
    let day = date!(2025 - 10 - 02);
    let r = replay_with("2025-10-02", 30);
    let (f, _, s, _) = inputs(&r, day, datetime!(2025-10-01 07:00 +02:00));
    let block = blocks_of(&f);
    let mut seed = 7_u64;
    for case in 0..12 {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        #[expect(clippy::cast_precision_loss, reason = "test values")]
        let scale = 1.0 + (seed >> 60) as f64;
        let prices: Vec<Vec<f64>> = s[..20]
            .iter()
            .map(|p| p.iter().map(|v| v * scale - 40.0).collect())
            .collect();
        let mw = [
            (case % 4) as f64 * 3.0,
            (case % 3) as f64 * 4.0,
            (case % 5) as f64 * 2.0,
        ];
        let reserve = Reserve {
            block: block.clone(),
            endurance_h: [0.25, 1.0, 1.0],
            kind: ReserveKind::Hold(held(mw, 6)),
        };
        let out = solve_with(&POOL, &prices, 0.25, 0.5, Some(&reserve)).unwrap();
        let sch = &out.schedule;
        let eta = POOL.round_trip.sqrt();
        for t in 0..sch.charge.len() {
            let net = sch.discharge[t] - sch.charge[t];
            assert!(
                net + mw[FCR] + mw[AFRR_POS] <= POOL.power_mw + 1e-6,
                "case {case} t {t}"
            );
            assert!(
                -net + mw[FCR] + mw[AFRR_NEG] <= POOL.power_mw + 1e-6,
                "case {case} t {t}"
            );
            let up = (0.25 * mw[FCR] + mw[AFRR_POS]) / eta;
            let down = (0.25 * mw[FCR] + mw[AFRR_NEG]) * eta;
            assert!(
                sch.soc[t] >= SOC_MIN * POOL.energy_mwh + up - 0.1,
                "case {case} t {t}"
            );
            assert!(
                sch.soc[t] <= SOC_MAX * POOL.energy_mwh - down + 0.1,
                "case {case} t {t}"
            );
        }
    }
}

/// 031 R1: the dual of a held reserve is what it costs the energy plan — never negative, and more
/// reserve costs at least as much per MW.
#[test]
fn the_opportunity_cost_grows_with_the_reserve() {
    use flexpool_plan::{FCR, Reserve, ReserveKind, solve_with};
    let day = date!(2025 - 10 - 02);
    let r = replay_with("2025-10-02", 30);
    let (f, _, s, _) = inputs(&r, day, datetime!(2025-10-01 07:00 +02:00));
    let cost = |mw: f64| {
        let reserve = Reserve {
            block: blocks_of(&f),
            endurance_h: [0.25, 1.0, 1.0],
            kind: ReserveKind::Hold(held([mw, 0.0, 0.0], 6)),
        };
        solve_with(&POOL, &s, 0.25, 0.0, Some(&reserve))
            .unwrap()
            .cost
    };
    let (small, large) = (cost(2.0), cost(24.0));
    for b in 0..6 {
        assert!(small[b][FCR] >= -1e-6, "{small:?}");
        assert!(large[b][FCR] + 1e-6 >= small[b][FCR], "{small:?} {large:?}");
    }
    assert!(large.iter().any(|c| c[FCR] > 1.0), "{large:?}");
}

/// 031 FR-004/FR-005: whole MW within the caps and N-1, prices never below the cost, aFRR energy
/// prices from the water values, nothing offered when capacity is worth nothing.
#[test]
fn balancing_bids_are_whole_mw_within_the_offer_and_priced_from_their_cost() {
    use flexpool_plan::{AFRR_NEG, AFRR_POS, Capacity, FCR, Offer, Tender, propose};
    use flexpool_rules::Pricing;
    use rust_decimal::prelude::ToPrimitive;
    let day = date!(2025 - 10 - 02);
    let rules = RuleBook::bundled().unwrap();
    let r = replay_with("2025-10-02", 30);
    let (f, _, s, _) = inputs(&r, day, datetime!(2025-10-01 07:00 +02:00));
    let block = blocks_of(&f);
    let tender = Tender {
        volume: rules
            .granularity("balancing.volume-granularity", day)
            .unwrap()
            .0,
        price: rules
            .granularity("balancing.price-granularity", day)
            .unwrap()
            .0,
        pricing: [Pricing::PayAsCleared, Pricing::PayAsBid, Pricing::PayAsBid],
        energy: (-15_000.0, 15_000.0),
    };
    let offer = Offer {
        cap: [8.5, 30.0, 30.0],
        direction: 12.5,
        endurance_h: [0.25, 1.0, 1.0],
    };
    let rich = Capacity {
        history: vec![
            [
                vec![150.0, 200.0, 250.0],
                vec![120.0, 180.0],
                vec![90.0, 140.0]
            ];
            6
        ],
    };
    let p = propose(
        &POOL,
        &s,
        0.25,
        Risk::Balanced,
        &block,
        &offer,
        &rich,
        &tender,
    )
    .unwrap();
    assert!(!p.bids.is_empty());
    for b in &p.bids {
        let mw = b.mw.to_f64().unwrap();
        assert_eq!(mw.fract(), 0.0, "{b:?}");
        assert!(mw >= 1.0 && mw <= offer.cap[b.product], "{b:?}");
        assert!(b.price.to_f64().unwrap() + 1e-9 >= b.cost, "{b:?}");
        assert_eq!(b.energy.is_some(), b.product != FCR, "{b:?}");
    }
    for h in &p.held {
        assert!(h[FCR] + h[AFRR_POS] <= offer.direction + 1e-9, "{h:?}");
        assert!(h[FCR] + h[AFRR_NEG] <= offer.direction + 1e-9, "{h:?}");
    }
    assert!(p.expected() > 0.0);
    let worthless = Capacity {
        history: vec![[vec![0.0], vec![0.0], vec![0.0]]; 6],
    };
    let none = propose(
        &POOL,
        &s,
        0.25,
        Risk::Balanced,
        &block,
        &offer,
        &worthless,
        &tender,
    )
    .unwrap();
    assert!(none.bids.is_empty(), "{:?}", none.bids);
}

/// `auctions` with the prices of `day` moved in every intraday auction from `first` on.
fn moved(
    auctions: &flexpool_sim::Auctions,
    rules: &RuleBook,
    day: Date,
    first: Ida,
) -> flexpool_sim::Auctions {
    let mut out = auctions.clone();
    for a in Ida::ALL.into_iter().filter(|a| *a >= first) {
        out.intraday[a.index()] = flexpool_sim::Series::new();
        let mut d = day;
        for _ in 0..30 {
            let bd = BusinessDay::new(d).unwrap();
            let Ok(times) = rules.ida(a, d) else { break };
            let rows: Vec<_> = auctions
                .ida(a)
                .at(times.results)
                .range(bd.start(), bd.end())
                .into_iter()
                .map(|o| {
                    let by = i64::from(d == day) * 500;
                    (
                        o.start,
                        flexpool_core::EurPerMwh::new(
                            o.value.value() + rust_decimal::Decimal::from(by),
                        ),
                    )
                })
                .collect();
            out.add_intraday(a, &rows, &times);
            d = d.previous_day().unwrap();
        }
    }
    out
}

/// 045-intraday-auctions/SR-005: what an auction clears at changes no decision for it or before it.
#[test]
fn sr_005_no_decision_reads_a_later_price() {
    let r = replay_with("2025-11-20", 40);
    let rules = RuleBook::bundled().unwrap();
    let day = date!(2025 - 11 - 20);
    let terms = Terms {
        models: Models::new(&[]),
        model: "blend",
        risk: Risk::Balanced,
        min_gain: 0.0,
    };
    let run = |a: &flexpool_sim::Auctions| track(a, &rules, day, &[POOL], &terms).unwrap();
    let real = run(r.auctions());
    for first in Ida::ALL {
        let changed = moved(r.auctions(), &rules, day, first);
        let scenarios =
            |a: &flexpool_sim::Auctions| Auction::prepare(a, &rules, first, day).unwrap().scenarios;
        assert_eq!(scenarios(r.auctions()), scenarios(&changed));
        let other = run(&changed);
        assert_eq!(other.day_ahead.to_bits(), real.day_ahead.to_bits());
        let i = first.index();
        assert_eq!(other.intraday[..i], real.intraday[..i]);
        let (a, b) = (other.intraday[i].unwrap(), real.intraday[i].unwrap());
        assert_eq!(
            (a.orders, a.expected.to_bits()),
            (b.orders, b.expected.to_bits())
        );
        assert!((a.earned - b.earned).abs() > 1.0, "the prices did change");
    }
}

/// 045 US3: a cancelled auction is not counted, and the next starts from the one before it.
#[test]
fn a_cancelled_auction_is_left_out() {
    let r = replay_with("2025-11-20", 40);
    let rules = RuleBook::bundled().unwrap();
    let day = date!(2025 - 11 - 20);
    let mut auctions = r.auctions().clone();
    auctions.intraday[1] = flexpool_sim::Series::new();
    let terms = Terms {
        models: Models::new(&[]),
        model: "blend",
        risk: Risk::Balanced,
        min_gain: 0.0,
    };
    let t = track(&auctions, &rules, day, &[POOL, POOL], &terms).unwrap();
    assert!(t.intraday[0].is_some() && t.intraday[1].is_none() && t.intraday[2].is_some());
    let one = track(&auctions, &rules, day, &[POOL], &terms).unwrap();
    assert!(
        (t.day_ahead - 2.0 * one.day_ahead).abs() < 1e-6,
        "per storage"
    );
    // A threshold no gain reaches: the auction took place and nothing was traded.
    let strict = Terms {
        min_gain: 1e9,
        ..terms
    };
    let t = track(&auctions, &rules, day, &[POOL], &strict).unwrap();
    assert_eq!(t.intraday[0], Some(flexpool_plan::Traded::default()));
}

/// 045: the intraday auctions trade quarter hours also after an hourly day-ahead.
#[test]
fn an_hourly_day_ahead_is_replanned_per_quarter_hour() {
    let r = replay_with("2025-09-20", 40);
    let rules = RuleBook::bundled().unwrap();
    let day = date!(2025 - 09 - 20);
    assert_eq!(rules.da_mtu(day).unwrap().0, 60);
    let auction = Auction::prepare(r.auctions(), &rules, Ida::Third, day).unwrap();
    assert_eq!((auction.starts.len(), auction.first), (96, 48));
    let terms = Terms {
        models: Models::new(&[]),
        model: "blend",
        risk: Risk::Balanced,
        min_gain: 0.0,
    };
    let t = track(r.auctions(), &rules, day, &[POOL], &terms).unwrap();
    assert!(t.intraday.iter().all(Option::is_some));
    // Quarter hours within an hour differ in price, so there is something to earn.
    assert!(t.intraday[0].unwrap().earned > 0.0);
}

/// 045: rounded orders leave the level a hair outside what the reserve needs; the rest of the day is
/// planned from the edge, not refused as unsolvable.
#[test]
fn a_level_a_hair_below_the_reserve_still_solves() {
    use flexpool_plan::{Reserve, ReserveKind, solve_from};
    let reserve = Reserve {
        block: vec![0; 4],
        endurance_h: [0.0, 1.0, 1.0],
        kind: ReserveKind::Hold(vec![[0.0, 2.0, 0.0]]),
    };
    let prices = vec![vec![50.0, 60.0, 70.0, 80.0]];
    let solve = |start: f64| solve_from(&POOL, start, &prices, 1.0, 0.0, Some(&reserve));
    // The lowest level that is not refused, to a thousandth of the slack.
    let (mut no, mut yes) = (0.0, POOL.start_mwh());
    for _ in 0..40 {
        let mid = f64::midpoint(no, yes);
        match solve(mid) {
            Err(flexpool_plan::PlanError::Limits(_)) => no = mid,
            Err(e) => panic!("at {mid}: {e}"),
            Ok(_) => yes = mid,
        }
    }
    assert!(no > 0.0 && yes - no < 1e-6, "{no} {yes}");
}
