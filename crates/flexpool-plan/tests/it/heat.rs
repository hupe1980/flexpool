//! 047: one heat site against day-ahead prices. Every plan is re-checked here from first principles,
//! independent of the planner's own check.

use flexpool_plan::{
    Boiler, HEAT_TOLERANCE_MW, HeatDay, HeatPlan, HeatSchedule, HeatSite, HeatUnit, PlanError,
    Tank, plan_heat,
};

const CHP: HeatSite = HeatSite {
    unit: HeatUnit::Chp {
        electric_mw: 2.0,
        heat_mw: 2.2,
        fuel_mw: 4.8,
        fuel_eur_per_mwh: 45.0,
    },
    tank: Tank {
        energy_mwh: 12.0,
        loss_percent_per_day: 2.0,
        start_mwh: 6.0,
    },
    boiler: Some(Boiler {
        heat_mw: 4.0,
        eur_per_mwh: 60.0,
    }),
};

const HEAT_PUMP: HeatSite = HeatSite {
    unit: HeatUnit::HeatPump {
        electric_mw: 1.0,
        cop: 3.0,
    },
    tank: Tank {
        energy_mwh: 10.0,
        loss_percent_per_day: 2.0,
        start_mwh: 5.0,
    },
    boiler: Some(Boiler {
        heat_mw: 3.0,
        eur_per_mwh: 60.0,
    }),
};

const QUARTER: f64 = 0.25;

/// Low at night and midday, high in the morning and evening: the shape of a German day.
fn evening_peak() -> Vec<f64> {
    (0..96)
        .map(|t| {
            let h = f64::from(t) / 4.0;
            60.0 + 70.0 * (-(h - 19.0).powi(2) / 6.0).exp()
                + 30.0 * (-(h - 8.0).powi(2) / 4.0).exp()
                - 40.0 * (-(h - 13.0).powi(2) / 5.0).exp()
        })
        .collect()
}

/// Heat demand of a small network in autumn, MW: a morning and an evening peak.
fn demand() -> Vec<f64> {
    (0..96)
        .map(|t| {
            let h = f64::from(t) / 4.0;
            1.4 + 0.8 * (-(h - 7.0).powi(2) / 3.0).exp() + 0.6 * (-(h - 19.0).powi(2) / 4.0).exp()
        })
        .collect()
}

/// The balance and bounds of one schedule, from first principles.
fn holds(site: &HeatSite, day: &HeatDay<'_>, s: &HeatSchedule, tank: bool) {
    let (cap, start) = if tank {
        (site.tank.energy_mwh, site.tank.start_mwh)
    } else {
        (0.0, 0.0)
    };
    let k = (1.0 - site.tank.loss_percent_per_day / 100.0).powf(day.hours / 24.0);
    let mut level = start;
    for t in 0..day.prices.len() {
        let next = k * level + day.hours * (s.unit_heat_mw[t] + s.boiler_mw[t] - day.demand_mw[t]);
        assert!(
            (next - s.level_mwh[t]).abs() <= HEAT_TOLERANCE_MW * day.hours,
            "interval {t}: balance off by {}",
            next - s.level_mwh[t]
        );
        assert!((0.0..=cap).contains(&s.level_mwh[t]), "interval {t}");
        assert!((0.0..=1.0).contains(&s.load[t]), "interval {t}");
        assert!(s.boiler_mw[t] >= 0.0 && s.boiler_mw[t] <= site.boiler.unwrap().heat_mw);
        level = s.level_mwh[t];
    }
    assert!(
        level >= start - HEAT_TOLERANCE_MW * day.hours,
        "ends at {level}"
    );
}

fn planned(site: &HeatSite, prices: &[f64], demand: &[f64]) -> HeatPlan {
    let day = HeatDay {
        prices,
        demand_mw: demand,
        cop: None,
        hours: QUARTER,
    };
    let plan = plan_heat(site, &day).unwrap();
    holds(site, &day, &plan.with_tank, true);
    holds(site, &day, &plan.without_tank, false);
    plan
}

/// 047-heat-site/SR-003: the demand is met and the tank kept in every interval, for both units
/// and every price shape. The tank costs at most its standing loss, made up by the dearest heat:
/// on a flat day there is nothing to shift, and the tank must still end where it started.
#[test]
fn sr_003_every_plan_meets_demand_within_its_limits() {
    let flat = vec![80.0; 96];
    let negative: Vec<f64> = evening_peak()
        .iter()
        .enumerate()
        .map(|(t, p)| if (44..60).contains(&t) { -50.0 } else { *p })
        .collect();
    // A rough day, deterministic: a linear congruential walk around 90 €/MWh.
    let mut x: u64 = 7;
    let rough: Vec<f64> = (0..96)
        .map(|_| {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            #[expect(clippy::cast_precision_loss, reason = "a test's noise")]
            let u = (x >> 33) as f64 / f64::from(1_u32 << 31);
            40.0 + 120.0 * u
        })
        .collect();
    for site in [CHP, HEAT_PUMP] {
        for prices in [&flat, &evening_peak(), &negative, &rough] {
            let plan = planned(&site, prices, &demand());
            let lost = site.tank.start_mwh * site.tank.loss_percent_per_day / 100.0;
            let dearest = site.boiler.unwrap().eur_per_mwh;
            assert!(
                plan.saving_eur() >= -lost * dearest,
                "{site:?}: {}",
                plan.saving_eur()
            );
        }
    }
}

/// US1 scenario 1: the CHP sells in the evening and the tank carries the heat.
#[test]
fn a_chp_runs_when_power_is_dear_and_the_tank_earns() {
    let prices = evening_peak();
    let plan = planned(&CHP, &prices, &demand());
    let evening: f64 = plan.with_tank.load[74..80].iter().sum::<f64>() / 6.0;
    let midday: f64 = plan.with_tank.load[50..56].iter().sum::<f64>() / 6.0;
    assert!(evening > 0.99 && midday < evening, "{evening} {midday}");
    assert!(plan.saving_eur() > 50.0, "{}", plan.saving_eur());
}

/// US1 scenario 2 and 5: the heat pump runs when power is cheap, most when it is negative.
#[test]
fn a_heat_pump_runs_when_power_is_cheap() {
    let mut prices = evening_peak();
    prices[48..56].fill(-50.0);
    let plan = planned(&HEAT_PUMP, &prices, &demand());
    let cheap: f64 = plan.with_tank.load[48..56].iter().sum::<f64>() / 8.0;
    let dear: f64 = plan.with_tank.load[74..80].iter().sum::<f64>() / 6.0;
    assert!(cheap > 0.99 && dear < cheap, "{cheap} {dear}");
    assert!(plan.with_tank.electric_mw[50] < 0.0, "a heat pump buys");
    assert!(plan.saving_eur() > 0.0);
}

/// US1 scenario 4, 047-heat-site/FR-006: a demand the unit and the boiler cannot cover is refused
/// naming the interval and the shortfall, never planned short.
#[test]
fn a_demand_beyond_unit_and_boiler_is_refused_by_interval() {
    let mut d = demand();
    d[40] = 7.0;
    let day = HeatDay {
        prices: &evening_peak(),
        demand_mw: &d,
        cop: None,
        hours: QUARTER,
    };
    match plan_heat(&CHP, &day) {
        Err(PlanError::Demand(m)) => assert!(
            m.contains("interval 41") && m.contains("0.800 MW short"),
            "{m}"
        ),
        other => panic!("{other:?}"),
    }
}

/// A day that needs everything the unit and the boiler give leaves nothing to make up the tank's
/// standing loss: refused as demand, naming the tank, never left to the optimiser to fail on.
#[test]
fn a_day_without_heat_to_refill_the_tank_is_refused() {
    let d = vec![6.2; 96];
    let day = HeatDay {
        prices: &evening_peak(),
        demand_mw: &d,
        cop: None,
        hours: QUARTER,
    };
    match plan_heat(&CHP, &day) {
        Err(PlanError::Demand(m)) => assert!(
            m.contains("6.000 MWh it started with") && m.contains("0.120 MWh short"),
            "{m}"
        ),
        other => panic!("{other:?}"),
    }
}

/// Edge cases: no tank saves nothing; no demand leaves a heat pump off; a COP per interval is used.
#[test]
fn edge_cases_of_the_day() {
    let empty = HeatSite {
        tank: Tank {
            energy_mwh: 0.0,
            start_mwh: 0.0,
            ..CHP.tank
        },
        ..CHP
    };
    assert!(
        planned(&empty, &evening_peak(), &demand())
            .saving_eur()
            .abs()
            < 1e-3
    );
    let none = planned(&HEAT_PUMP, &evening_peak(), &[0.0; 96]);
    assert!(none.without_tank.load.iter().all(|x| *x < 1e-6));
    // Half the COP needs twice the power for the same heat.
    let cop = vec![1.5; 96];
    let day = HeatDay {
        prices: &[80.0; 96],
        demand_mw: &[1.2; 96],
        cop: Some(&cop),
        hours: QUARTER,
    };
    let plan = plan_heat(&HEAT_PUMP, &day).unwrap();
    holds(&HEAT_PUMP, &day, &plan.without_tank, false);
    assert!((plan.without_tank.unit_heat_mw[0] - 1.2).abs() < 1e-4);
    assert!((plan.without_tank.electric_mw[0] + 0.8).abs() < 1e-4);
}

/// Edge cases: a clock-change day of 100 quarter-hours, and an hourly day.
#[test]
fn any_length_of_day() {
    for (n, hours) in [(100, QUARTER), (92, QUARTER), (24, 1.0)] {
        let prices: Vec<f64> = (0..n).map(|t| 60.0 + f64::from(t % 24)).collect();
        let day = HeatDay {
            prices: &prices,
            demand_mw: &vec![1.5; prices.len()],
            cop: None,
            hours,
        };
        let plan = plan_heat(&CHP, &day).unwrap();
        holds(&CHP, &day, &plan.with_tank, true);
    }
}

/// SC-003: a quarter-hour day, with and without the tank, in under a second.
#[test]
fn sc_003_a_day_plans_in_under_a_second() {
    let started = std::time::Instant::now();
    planned(&CHP, &evening_peak(), &demand());
    assert!(
        started.elapsed().as_secs_f64() < 1.0,
        "{:?}",
        started.elapsed()
    );
}
