//! One heat site against day-ahead prices (047): a CHP or a heat pump, a heat storage tank and an
//! optional peak boiler, with the heat demand given.
//!
//! A linear programme per day minimises fuel + boiler + electricity bought − electricity sold.
//! The heat balance of every interval is an equality row, the tank's bounds are hard rows, and the
//! tank ends the day with at least what it started with; nothing a price can buy back. The unit runs
//! continuously between zero and full load (no minimum load: that needs on/off decisions).
//!
//! Every solution is checked outside the solver by re-simulating the tank from the unit's and the
//! boiler's heat; a solution that fails is refused, never shown. The same site is planned again
//! without its tank, so the tank's worth is a difference of two checked plans.

use crate::PlanError;
use crate::linprog::{Lp, Row};

/// The unit that makes heat.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HeatUnit {
    /// Combined heat and power: at full load `electric_mw` sold, `heat_mw` made, `fuel_mw` burnt.
    Chp {
        /// Electric power at full load, MW.
        electric_mw: f64,
        /// Heat at full load, MW.
        heat_mw: f64,
        /// Fuel at full load, MW (lower heating value).
        fuel_mw: f64,
        /// Fuel price per MWh of fuel, CO₂ cost included, €/MWh.
        fuel_eur_per_mwh: f64,
    },
    /// A heat pump: at full load `electric_mw` bought, `electric_mw × COP` heat made.
    HeatPump {
        /// Electric power at full load, MW.
        electric_mw: f64,
        /// Coefficient of performance, unless the day gives one per interval.
        cop: f64,
    },
}

/// The heat storage: an energy store with a standing loss.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tank {
    /// Usable energy, MWh.
    pub energy_mwh: f64,
    /// Share of the content lost per day, percent.
    pub loss_percent_per_day: f64,
    /// Content at the start of the day, MWh; the day ends with at least as much.
    pub start_mwh: f64,
}

/// The peak boiler.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Boiler {
    /// Heat power, MW.
    pub heat_mw: f64,
    /// Cost per MWh of heat, €/MWh.
    pub eur_per_mwh: f64,
}

/// A heat site in numbers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeatSite {
    /// Its unit.
    pub unit: HeatUnit,
    /// Its tank.
    pub tank: Tank,
    /// Its peak boiler, if it has one.
    pub boiler: Option<Boiler>,
}

/// What a day gives the plan, one value per interval.
#[derive(Debug, Clone, Copy)]
pub struct HeatDay<'a> {
    /// Day-ahead price, €/MWh.
    pub prices: &'a [f64],
    /// Heat demand, MW.
    pub demand_mw: &'a [f64],
    /// A heat pump's COP per interval, when the demand file gives one.
    pub cop: Option<&'a [f64]>,
    /// Hours per interval.
    pub hours: f64,
}

/// One plan of the day.
#[derive(Debug, Clone, PartialEq)]
pub struct HeatSchedule {
    /// Load of the unit, 0 to 1.
    pub load: Vec<f64>,
    /// Electric power at the connection: sold positive (CHP), bought negative (heat pump), MW.
    pub electric_mw: Vec<f64>,
    /// Heat from the unit, MW.
    pub unit_heat_mw: Vec<f64>,
    /// Heat from the boiler, MW.
    pub boiler_mw: Vec<f64>,
    /// The tank's content at the end of each interval, MWh.
    pub level_mwh: Vec<f64>,
    /// Electricity bought − sold, €.
    pub electricity_eur: f64,
    /// Fuel burnt by the CHP, €.
    pub fuel_eur: f64,
    /// Boiler heat, €.
    pub boiler_eur: f64,
}

impl HeatSchedule {
    /// The day's cost, €.
    #[must_use]
    pub fn cost_eur(&self) -> f64 {
        self.electricity_eur + self.fuel_eur + self.boiler_eur
    }
}

/// The day planned with the tank and without it.
#[derive(Debug, Clone, PartialEq)]
pub struct HeatPlan {
    /// With the tank.
    pub with_tank: HeatSchedule,
    /// The same site without a tank: the unit and the boiler follow the demand.
    pub without_tank: HeatSchedule,
}

impl HeatPlan {
    /// What the tank saves on the day, €.
    #[must_use]
    pub fn saving_eur(&self) -> f64 {
        self.without_tank.cost_eur() - self.with_tank.cost_eur()
    }
}

/// Heat balance and tank bounds hold within this, MW.
pub const HEAT_TOLERANCE_MW: f64 = 0.001;

impl HeatSite {
    /// Heat at full load in interval `t`, MW.
    fn heat_at(&self, day: &HeatDay<'_>, t: usize) -> f64 {
        match self.unit {
            HeatUnit::Chp { heat_mw, .. } => heat_mw,
            HeatUnit::HeatPump { electric_mw, cop } => {
                electric_mw * day.cop.and_then(|c| c.get(t).copied()).unwrap_or(cop)
            }
        }
    }

    /// Electric power at full load at the connection: + sold, − bought, MW.
    fn electric(&self) -> f64 {
        match self.unit {
            HeatUnit::Chp { electric_mw, .. } => electric_mw,
            HeatUnit::HeatPump { electric_mw, .. } => -electric_mw,
        }
    }

    /// Fuel cost at full load, €/h.
    fn fuel_per_hour(&self) -> f64 {
        match self.unit {
            HeatUnit::Chp {
                fuel_mw,
                fuel_eur_per_mwh,
                ..
            } => fuel_mw * fuel_eur_per_mwh,
            HeatUnit::HeatPump { .. } => 0.0,
        }
    }

    fn boiler_mw(&self) -> f64 {
        self.boiler.map_or(0.0, |b| b.heat_mw)
    }
}

impl From<&flexpool_portfolio::heat::Site> for HeatSite {
    fn from(s: &flexpool_portfolio::heat::Site) -> Self {
        use flexpool_portfolio::heat::Unit;
        Self {
            unit: match s.unit {
                Unit::Chp {
                    electric_mw,
                    heat_mw,
                    fuel_mw,
                    fuel_eur_per_mwh,
                } => HeatUnit::Chp {
                    electric_mw,
                    heat_mw,
                    fuel_mw,
                    fuel_eur_per_mwh,
                },
                Unit::HeatPump { electric_mw, cop } => HeatUnit::HeatPump { electric_mw, cop },
            },
            tank: Tank {
                energy_mwh: s.tank_mwh,
                loss_percent_per_day: s.loss_percent_per_day,
                start_mwh: s.start_mwh,
            },
            boiler: s.boiler.map(|(heat_mw, eur_per_mwh)| Boiler {
                heat_mw,
                eur_per_mwh,
            }),
        }
    }
}

/// The share of the tank's content kept over `hours`.
fn kept(tank: &Tank, hours: f64) -> f64 {
    (1.0 - tank.loss_percent_per_day / 100.0).powf(hours / 24.0)
}

/// Plans `site` on `day`, with its tank and without it.
///
/// # Errors
/// [`PlanError::Demand`] when the unit and the boiler together cannot cover an interval's demand
/// (naming the first and the shortfall) or cannot refill the tank to its start after its losses, [`PlanError::Forecast`] for mismatched or non-finite
/// inputs, [`PlanError::Solver`] or [`PlanError::Limits`] when no checked plan exists.
pub fn plan_heat(site: &HeatSite, day: &HeatDay<'_>) -> Result<HeatPlan, PlanError> {
    let n = day.prices.len();
    if n == 0
        || day.demand_mw.len() != n
        || day.cop.is_some_and(|c| c.len() != n)
        || !day.hours.is_finite()
        || day.hours <= 0.0
    {
        return Err(PlanError::Forecast(
            "prices, demand and COP must cover the same intervals".to_owned(),
        ));
    }
    if day
        .prices
        .iter()
        .chain(day.demand_mw)
        .chain(day.cop.unwrap_or_default())
        .any(|v| !v.is_finite())
    {
        return Err(PlanError::Forecast(
            "a price, demand or COP is not a number".to_owned(),
        ));
    }
    for t in 0..n {
        let most = site.heat_at(day, t) + site.boiler_mw();
        let short = day.demand_mw[t] - most;
        if short > HEAT_TOLERANCE_MW {
            return Err(PlanError::Demand(format!(
                "interval {} needs {:.3} MW of heat, the unit and the boiler give at most {most:.3} \
                 MW: {short:.3} MW short",
                t + 1,
                day.demand_mw[t]
            )));
        }
    }
    // The day must end with what the tank started with. Filling it as far as the spare heat allows
    // in every interval gives the most it can hold at the end (each step is monotone in the last).
    let k = kept(&site.tank, day.hours);
    let fullest = (0..n).fold(site.tank.start_mwh, |s, t| {
        let spare = site.heat_at(day, t) + site.boiler_mw() - day.demand_mw[t];
        (k * s + day.hours * spare).min(site.tank.energy_mwh)
    });
    let short = site.tank.start_mwh - fullest;
    if short > HEAT_TOLERANCE_MW * day.hours {
        return Err(PlanError::Demand(format!(
            "the tank cannot end the day with the {:.3} MWh it started with: the unit and the boiler \
             leave at most {fullest:.3} MWh after its losses, {short:.3} MWh short",
            site.tank.start_mwh
        )));
    }
    let without = HeatSite {
        tank: Tank {
            energy_mwh: 0.0,
            start_mwh: 0.0,
            ..site.tank
        },
        ..*site
    };
    Ok(HeatPlan {
        with_tank: schedule(site, day)?,
        without_tank: schedule(&without, day)?,
    })
}

/// One checked schedule of `site` on `day`.
fn schedule(site: &HeatSite, day: &HeatDay<'_>) -> Result<HeatSchedule, PlanError> {
    let n = day.prices.len();
    let h = day.hours;
    let (cap, start) = (site.tank.energy_mwh, site.tank.start_mwh);
    let k = kept(&site.tank, h);
    let b_max = site.boiler_mw();
    let boiler_price = site.boiler.map_or(0.0, |b| b.eur_per_mwh);
    // Variables: x_t (load), b_t (boiler MW), s_t (tank MWh at the end of t).
    let (x, b, s) = (0, n, 2 * n);
    let mut q = vec![0.0; 3 * n];
    for t in 0..n {
        q[x + t] = h * (site.fuel_per_hour() - site.electric() * day.prices[t]);
        q[b + t] = h * boiler_price;
    }
    let mut lp = Lp::new(q);
    for t in 0..n {
        // s_t − k·s_{t−1} − Δ·Q_t·x_t − Δ·b_t = −Δ·D_t   (s_{−1} = start).
        let mut row = Row::new()
            .with(s + t, 1.0)
            .with(x + t, -h * site.heat_at(day, t))
            .with(b + t, -h);
        let mut rhs = -h * day.demand_mw[t];
        if t == 0 {
            rhs += k * start;
        } else {
            row = row.with(s + t - 1, -k);
        }
        lp.eq(row, rhs);
        lp.bound(x + t, 0.0, 1.0);
        lp.bound(b + t, 0.0, b_max);
        lp.bound(s + t, 0.0, cap);
    }
    // The day ends with at least what it started with.
    lp.le(Row::new().with(s + n - 1, -1.0), -start);
    let sol = lp.solve()?;
    check(
        site,
        day,
        &sol.x[x..x + n],
        &sol.x[b..b + n],
        &sol.x[s..s + n],
    )
}

/// Re-simulates the tank from the solver's load and boiler heat and refuses a schedule outside its
/// bounds (SR-003); within them, values are clamped to their bounds for the record.
fn check(
    site: &HeatSite,
    day: &HeatDay<'_>,
    load: &[f64],
    boiler: &[f64],
    solver_level: &[f64],
) -> Result<HeatSchedule, PlanError> {
    let h = day.hours;
    let (cap, start) = (site.tank.energy_mwh, site.tank.start_mwh);
    let k = kept(&site.tank, h);
    let b_max = site.boiler_mw();
    // The solver's noise in one unit's heat, and in the tank over the day.
    let eps = 1e-6 * (1.0 + cap + site.heat_at(day, 0) + b_max);
    let e_tol = HEAT_TOLERANCE_MW * h;
    let limits = |what: &str, t: usize, v: f64, lo: f64, hi: f64| {
        PlanError::Limits(format!(
            "{what} = {v} outside [{lo}, {hi}] in interval {}",
            t + 1
        ))
    };
    let mut out = HeatSchedule {
        load: Vec::with_capacity(load.len()),
        electric_mw: Vec::with_capacity(load.len()),
        unit_heat_mw: Vec::with_capacity(load.len()),
        boiler_mw: Vec::with_capacity(load.len()),
        level_mwh: Vec::with_capacity(load.len()),
        electricity_eur: 0.0,
        fuel_eur: 0.0,
        boiler_eur: 0.0,
    };
    let mut level = start;
    for (t, (&x, &b)) in load.iter().zip(boiler).enumerate() {
        if !(-eps..=1.0 + eps).contains(&x) {
            return Err(limits("load", t, x, 0.0, 1.0));
        }
        if !(-eps..=b_max + eps).contains(&b) {
            return Err(limits("boiler", t, b, 0.0, b_max));
        }
        let (x, b) = (x.clamp(0.0, 1.0), b.clamp(0.0, b_max));
        let heat = x * site.heat_at(day, t);
        let next = k * level + h * (heat + b - day.demand_mw[t]);
        // The demand is met exactly when the tank's content follows from it: the solver's own
        // level must agree with the re-simulated one within the tolerance (1 kW over the interval).
        if (next - solver_level[t]).abs() > e_tol + eps {
            return Err(PlanError::Limits(format!(
                "the heat balance of interval {} is off by {:.4} MWh",
                t + 1,
                next - solver_level[t]
            )));
        }
        if !(-e_tol..=cap + e_tol).contains(&next) {
            return Err(limits("tank", t, next, 0.0, cap));
        }
        level = next.clamp(0.0, cap);
        let electric = x * site.electric();
        out.electricity_eur -= h * electric * day.prices[t];
        out.fuel_eur += h * x * site.fuel_per_hour();
        out.boiler_eur += h * b * site.boiler.map_or(0.0, |b| b.eur_per_mwh);
        out.load.push(x);
        out.electric_mw.push(electric);
        out.unit_heat_mw.push(heat);
        out.boiler_mw.push(b);
        out.level_mwh.push(level);
    }
    if level < start - e_tol {
        return Err(PlanError::Limits(format!(
            "the tank ends at {level:.3} MWh, below its start of {start:.3} MWh"
        )));
    }
    Ok(out)
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests fail loudly")]
mod tests {
    use super::*;

    /// 047-heat-site/SR-003: a schedule whose re-simulated tank leaves its bounds is refused as a
    /// limits error, even when the solver's own levels agree with it; a balance off by more than
    /// 1 kW is refused too.
    #[test]
    fn sr_003_a_schedule_outside_the_tank_is_refused() {
        let site = HeatSite {
            unit: HeatUnit::Chp {
                electric_mw: 1.0,
                heat_mw: 1.0,
                fuel_mw: 2.5,
                fuel_eur_per_mwh: 40.0,
            },
            tank: Tank {
                energy_mwh: 1.0,
                loss_percent_per_day: 0.0,
                start_mwh: 0.5,
            },
            boiler: None,
        };
        let (prices, demand) = ([50.0; 4], [0.0; 4]);
        let day = HeatDay {
            prices: &prices,
            demand_mw: &demand,
            cop: None,
            hours: 0.25,
        };
        // Full load with no demand fills 0.25 MWh an interval: 0.75, 1.0, 1.25 — out in interval 3.
        let full = [1.0; 4];
        let levels = [0.75, 1.0, 1.25, 1.5];
        let e = check(&site, &day, &full, &[0.0; 4], &levels).unwrap_err();
        assert!(
            matches!(&e, PlanError::Limits(m) if m.starts_with("tank") && m.ends_with("interval 3")),
            "{e}"
        );
        // A solver level 0.01 MWh off the re-simulated one is refused as a balance error.
        let e = check(&site, &day, &[0.0; 4], &[0.0; 4], &[0.5, 0.51, 0.5, 0.5]).unwrap_err();
        assert!(
            matches!(&e, PlanError::Limits(m) if m.contains("heat balance of interval 2")),
            "{e}"
        );
        // Within its bounds the same check passes.
        assert!(check(&site, &day, &[0.0; 4], &[0.0; 4], &[0.5; 4]).is_ok());
    }
}
