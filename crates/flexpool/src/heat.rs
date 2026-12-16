//! `flexpool heat`: one heat site (a CHP or a heat pump, a tank, a peak boiler) planned for a day
//! against day-ahead prices, and what the tank saves (047).

use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Subcommand};
use flexpool_core::BusinessDay;
use flexpool_plan::{HeatDay, HeatPlan, HeatSchedule, HeatSite, HeatUnit, plan_heat};
use flexpool_portfolio::heat::{Demand, Site};
use flexpool_rules::RuleBook;
use flexpool_sim::import::PriceFile;
use rust_decimal::prelude::ToPrimitive;
use serde::Serialize;
use time::Date;

use crate::problems;

#[derive(Debug, Subcommand)]
pub enum HeatAction {
    /// Validate a site file and its demand file, naming every problem with its line and field.
    Check {
        /// The site file (TOML).
        site: PathBuf,
    },
    /// Plan a day against day-ahead prices, with the tank and without it.
    Plan(PlanOptions),
}

#[derive(Debug, Args)]
pub struct PlanOptions {
    /// The site file (TOML).
    site: PathBuf,
    /// Day-ahead prices: a CSV (`start_utc,price_eur_mwh`) or an ENTSO-E A44 document (.xml).
    #[arg(
        long,
        conflicts_with = "scenario",
        required_unless_present = "scenario"
    )]
    prices: Option<PathBuf>,
    /// A scenario: its day and its day-ahead prices (synthetic or from a file).
    #[arg(long)]
    scenario: Option<PathBuf>,
    /// Delivery day `YYYY-MM-DD` (default: the scenario's day, or the last day of the price file).
    #[arg(long, value_parser = day)]
    day: Option<Date>,
    /// Print the plan as JSON.
    #[arg(long)]
    json: bool,
}

fn day(s: &str) -> Result<Date, String> {
    Date::parse(s, time::macros::format_description!("[year]-[month]-[day]"))
        .map_err(|_| format!("{s:?} is not a date YYYY-MM-DD"))
}

pub fn run(action: &HeatAction) -> ExitCode {
    match action {
        HeatAction::Check { site } => match flexpool_files::load_heat_site(site) {
            Ok((s, d)) => {
                println!(
                    "✓ {}: {} ({}), demand every {} minutes",
                    site.display(),
                    s.name,
                    unit_line(&HeatSite::from(&s)),
                    d.step_minutes()
                );
                ExitCode::SUCCESS
            }
            Err(ps) => problems(site, &ps),
        },
        HeatAction::Plan(o) => match plan(o) {
            Ok(text) => {
                print!("{text}");
                ExitCode::SUCCESS
            }
            Err((file, ps)) => problems(&file, &ps),
        },
    }
}

type Failure = (PathBuf, Vec<String>);

/// The day's prices, its grid in minutes and where they came from.
struct Prices {
    day: Date,
    minutes: u16,
    values: Vec<f64>,
    source: String,
}

fn prices(o: &PlanOptions, rules: &RuleBook) -> Result<Prices, Failure> {
    if let Some(path) = &o.scenario {
        let replay = flexpool_files::load_scenario(path).map_err(|ps| (path.clone(), ps))?;
        let date = o.day.unwrap_or(replay.scenario().day);
        let d = BusinessDay::new(date).map_err(|e| (path.clone(), vec![e.to_string()]))?;
        let (minutes, _) = rules
            .da_mtu(date)
            .map_err(|e| (path.clone(), vec![e.to_string()]))?;
        let all = replay.series().at(d.end() + time::Duration::days(1));
        let values: Vec<f64> = all
            .range(d.start(), d.end())
            .iter()
            .filter(|p| p.minutes == minutes)
            .filter_map(|p| p.value.value().to_f64())
            .collect();
        return Ok(Prices {
            day: date,
            minutes,
            values,
            source: format!("scenario {}", replay.scenario().name),
        });
    }
    let path = o.prices.clone().unwrap_or_default();
    let fail = |ps: Vec<String>| (path.clone(), ps);
    let text = flexpool_files::read_capped_utf8(&path, flexpool_files::MAX_SCENARIO_BYTES)
        .map_err(|e| fail(vec![e]))?;
    let shown = |ps: Vec<flexpool_sim::import::ImportProblem>| {
        ps.iter().map(ToString::to_string).collect::<Vec<_>>()
    };
    let file = if path.extension().is_some_and(|e| e == "xml") {
        PriceFile::a44(&text, flexpool_sim::import::Auction::Sdac)
    } else {
        PriceFile::csv(&text)
    }
    .map_err(|ps| fail(shown(ps)))?;
    let last = file
        .rows()
        .last()
        .map(|r| flexpool_core::calendar::to_berlin(r.0).date());
    let Some(date) = o.day.or(last) else {
        return Err(fail(vec!["the file holds no price".to_owned()]));
    };
    let d = BusinessDay::new(date).map_err(|e| fail(vec![e.to_string()]))?;
    let missing = |e: flexpool_rules::Missing| fail(vec![e.to_string()]);
    let (minutes, _) = rules.da_mtu(date).map_err(missing)?;
    let (lo, hi, _) = rules.da_price_limits(date).map_err(missing)?;
    let rows = file
        .day(&d, d.start(), minutes, (lo, hi))
        .map_err(|ps| fail(shown(ps)))?
        .ok_or_else(|| fail(shown(file.without(&d, minutes))))?;
    Ok(Prices {
        day: date,
        minutes,
        values: rows.iter().filter_map(|r| r.1.value().to_f64()).collect(),
        source: path.display().to_string(),
    })
}

fn plan(o: &PlanOptions) -> Result<String, Failure> {
    let (site, demand) =
        flexpool_files::load_heat_site(&o.site).map_err(|ps| (o.site.clone(), ps))?;
    let rules = RuleBook::bundled()
        .map_err(|ps| (o.site.clone(), ps.iter().map(ToString::to_string).collect()))?;
    let p = prices(o, &rules)?;
    let d = BusinessDay::new(p.day).map_err(|e| (o.site.clone(), vec![e.to_string()]))?;
    let day_demand = demand
        .day(&d, p.minutes)
        .map_err(|e| (o.site.clone(), vec![e.to_string()]))?;
    if day_demand.heat_mw.len() != p.values.len() {
        return Err((
            o.site.clone(),
            vec![format!(
                "{} has {} prices for {} intervals of {} minutes",
                p.day,
                p.values.len(),
                day_demand.heat_mw.len(),
                p.minutes
            )],
        ));
    }
    let planned = HeatSite::from(&site);
    let hours = f64::from(p.minutes) / 60.0;
    let heat_day = HeatDay {
        prices: &p.values,
        demand_mw: &day_demand.heat_mw,
        cop: day_demand.cop.as_deref(),
        hours,
    };
    let plan = plan_heat(&planned, &heat_day).map_err(|e| (o.site.clone(), vec![e.to_string()]))?;
    if o.json {
        let view = Json::new(&site, &p, &d, &day_demand.heat_mw, &plan);
        return Ok(serde_json::to_string_pretty(&view).unwrap_or_default() + "\n");
    }
    Ok(report(
        &site,
        &planned,
        &p,
        &demand,
        &day_demand.heat_mw,
        &plan,
    ))
}

fn unit_line(s: &HeatSite) -> String {
    let unit = match s.unit {
        HeatUnit::Chp {
            electric_mw,
            heat_mw,
            ..
        } => format!("CHP {electric_mw} MW power, {heat_mw} MW heat"),
        HeatUnit::HeatPump { electric_mw, cop } => {
            format!("heat pump {electric_mw} MW, COP {cop}")
        }
    };
    let boiler = s
        .boiler
        .map_or_else(String::new, |b| format!(", boiler {} MW", b.heat_mw));
    format!("{unit}, tank {} MWh{boiler}", s.tank.energy_mwh)
}

/// A euro amount with a thin space between thousands: 12 345 €.
fn eur(v: f64) -> String {
    #[expect(clippy::cast_possible_truncation, reason = "a day's cost")]
    let whole = v.round() as i64;
    let digits = whole.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('\u{202f}');
        }
        out.push(c);
    }
    format!("{}{out} €", if whole < 0 { "−" } else { "" })
}

/// A bar of eight steps for a share from 0 to 1.
fn bar(share: f64) -> char {
    const STEPS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "0 to 8"
    )]
    let i = (share.clamp(0.0, 1.0) * 8.0).round() as usize;
    STEPS[i]
}

fn report(
    site: &Site,
    planned: &HeatSite,
    p: &Prices,
    demand: &Demand,
    heat: &[f64],
    plan: &HeatPlan,
) -> String {
    let (w, wo) = (&plan.with_tank, &plan.without_tank);
    let mut out = String::new();
    let _ = writeln!(out, "{} · {} · {}", site.name, p.day, unit_line(planned));
    let _ = writeln!(
        out,
        "prices: {} ({} intervals of {} minutes) · demand: every {} minutes\n",
        p.source,
        p.values.len(),
        p.minutes,
        demand.step_minutes()
    );
    let _ = writeln!(out, "{:<16}{:>14}{:>16}", "", "with tank", "without tank");
    let line = |out: &mut String, what: &str, f: fn(&HeatSchedule) -> f64| {
        let _ = writeln!(out, "{what:<16}{:>14}{:>16}", eur(f(w)), eur(f(wo)));
    };
    let electricity = match planned.unit {
        HeatUnit::Chp { .. } => "power (− sold)",
        HeatUnit::HeatPump { .. } => "power bought",
    };
    line(&mut out, electricity, |s| s.electricity_eur);
    if matches!(planned.unit, HeatUnit::Chp { .. }) {
        line(&mut out, "fuel", |s| s.fuel_eur);
    }
    if planned.boiler.is_some() {
        line(&mut out, "boiler", |s| s.boiler_eur);
    }
    line(&mut out, "cost", HeatSchedule::cost_eur);
    let saving = plan.saving_eur();
    let base = wo.cost_eur().abs().max(1.0);
    let _ = writeln!(
        out,
        "\n{} the tank {} {} on the day ({:.0} % of the cost without it)\n",
        if saving >= 0.0 { "→" } else { "!" },
        if saving >= 0.0 { "saves" } else { "costs" },
        eur(saving.abs()),
        100.0 * saving.abs() / base
    );
    // One row per hour: the mean of its intervals, the tank at the hour's end.
    let per_hour = usize::from(60 / p.minutes.max(1)).max(1);
    let _ = writeln!(
        out,
        "{:<6}{:>9}{:>9}{:>9}{:>9}{:>9}  load",
        "hour", "€/MWh", "demand", "unit", "boiler", "tank"
    );
    let _ = writeln!(
        out,
        "{:<6}{:>9}{:>9}{:>9}{:>9}{:>9}",
        "", "", "MW", "MW", "MW", "MWh"
    );
    let start = BusinessDay::new(p.day).map(|d| d.start()).ok();
    for (h, chunk) in (0..p.values.len())
        .collect::<Vec<_>>()
        .chunks(per_hour)
        .enumerate()
    {
        #[expect(clippy::cast_precision_loss, reason = "four intervals")]
        let n = chunk.len() as f64;
        let mean = |v: &[f64]| chunk.iter().map(|&t| v[t]).sum::<f64>() / n;
        let at = start.map_or_else(
            || format!("{h:02}"),
            |s| {
                flexpool_core::calendar::to_berlin(
                    s + time::Duration::minutes(i64::from(p.minutes) * chunk[0] as i64),
                )
                .time()
                .hour()
                .to_string()
            },
        );
        let last = chunk[chunk.len() - 1];
        let _ = writeln!(
            out,
            "{:<6}{:>9.1}{:>9.2}{:>9.2}{:>9.2}{:>9.1}  {}",
            format!("{at:0>2}"),
            mean(&p.values),
            mean(heat),
            mean(&w.unit_heat_mw),
            mean(&w.boiler_mw),
            w.level_mwh[last],
            bar(mean(&w.load))
        );
    }
    let lo = w.level_mwh.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = w
        .level_mwh
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max);
    let _ = writeln!(
        out,
        "\n✓ demand met in every interval; tank {lo:.1} to {hi:.1} MWh, ends at {:.1} MWh (start {:.1})",
        w.level_mwh.last().copied().unwrap_or_default(),
        planned.tank.start_mwh
    );
    if matches!(planned.unit, HeatUnit::Chp { .. }) {
        let _ = writeln!(
            out,
            "  the CHP is planned between zero and full load: a minimum load is not modelled"
        );
    }
    out
}

/// The plan as JSON: what the CLI shows, unrounded.
#[derive(Serialize)]
struct Json<'a> {
    site: &'a str,
    name: &'a str,
    day: String,
    prices: &'a str,
    minutes: u16,
    with_tank: Costs,
    without_tank: Costs,
    saving_eur: f64,
    intervals: Vec<Interval>,
}

#[derive(Serialize)]
struct Costs {
    electricity_eur: f64,
    fuel_eur: f64,
    boiler_eur: f64,
    cost_eur: f64,
}

impl From<&HeatSchedule> for Costs {
    fn from(s: &HeatSchedule) -> Self {
        Self {
            electricity_eur: s.electricity_eur,
            fuel_eur: s.fuel_eur,
            boiler_eur: s.boiler_eur,
            cost_eur: s.cost_eur(),
        }
    }
}

#[derive(Serialize)]
struct Interval {
    start: String,
    price_eur_mwh: f64,
    demand_mw: f64,
    load: f64,
    electric_mw: f64,
    unit_heat_mw: f64,
    boiler_mw: f64,
    tank_mwh: f64,
}

impl<'a> Json<'a> {
    fn new(site: &'a Site, p: &'a Prices, d: &BusinessDay, heat: &[f64], plan: &HeatPlan) -> Self {
        let w = &plan.with_tank;
        let step = time::Duration::minutes(i64::from(p.minutes));
        Self {
            site: &site.id,
            name: &site.name,
            day: p.day.to_string(),
            prices: &p.source,
            minutes: p.minutes,
            with_tank: Costs::from(w),
            without_tank: Costs::from(&plan.without_tank),
            saving_eur: plan.saving_eur(),
            intervals: (0..p.values.len())
                .map(|t| Interval {
                    start: (d.start() + step * i32::try_from(t).unwrap_or(0))
                        .format(&time::format_description::well_known::Rfc3339)
                        .unwrap_or_default(),
                    price_eur_mwh: p.values[t],
                    demand_mw: heat[t],
                    load: w.load[t],
                    electric_mw: w.electric_mw[t],
                    unit_heat_mw: w.unit_heat_mw[t],
                    boiler_mw: w.boiler_mw[t],
                    tank_mwh: w.level_mwh[t],
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn euros_are_grouped() {
        assert_eq!(eur(1234.4), "1\u{202f}234 €");
        assert_eq!(eur(-56.0), "−56 €");
        assert_eq!(bar(0.0), ' ');
        assert_eq!(bar(1.0), '█');
    }
}
