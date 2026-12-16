//! A heat site (047): one CHP or heat pump, a heat storage tank, an optional peak boiler, and the
//! file its heat demand comes from.
//!
//! ```toml
//! id     = "nahwaerme-nord"
//! name   = "Nahwärme Nord"
//! demand = "nahwaerme-nord.csv"      # start_utc,heat_mw[,cop], beside this file
//!
//! [chp]                              # or [heat_pump]: electric_mw, cop
//! electric_mw      = 2.0             # at full load
//! heat_mw          = 2.2
//! fuel_mw          = 4.8             # lower heating value
//! fuel_eur_per_mwh = 45.0            # per MWh of fuel, CO₂ cost included
//!
//! [tank]
//! energy_mwh           = 12.0
//! loss_percent_per_day = 2.0
//! start_mwh            = 6.0         # the day ends with at least as much
//!
//! [boiler]                           # optional
//! heat_mw     = 4.0
//! eur_per_mwh = 60.0
//! ```
//!
//! Every problem is named with its line and field (047-heat-site/SR-002). No I/O.

use std::fmt;

use flexpool_core::BusinessDay;
use serde::Deserialize;
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};
use toml::Spanned;

use crate::parse::Lines;

/// The most rows a demand file may hold: four years of quarter-hours.
pub const MAX_DEMAND_ROWS: usize = 4 * 366 * 96;

/// One problem in a site or demand file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeatProblem {
    /// 1-based line, 0 for the whole file.
    pub line: usize,
    /// The field, if one.
    pub field: Option<String>,
    /// What is wrong.
    pub message: String,
}

impl fmt::Display for HeatProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.line, &self.field) {
            (0, _) => write!(f, "{}", self.message),
            (l, Some(c)) => write!(f, "line {l} [{c}]: {}", self.message),
            (l, None) => write!(f, "line {l}: {}", self.message),
        }
    }
}

/// The unit of a site.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Unit {
    /// Combined heat and power, at full load.
    Chp {
        /// Electric power, MW.
        electric_mw: f64,
        /// Heat, MW.
        heat_mw: f64,
        /// Fuel, MW.
        fuel_mw: f64,
        /// Fuel price, €/MWh of fuel, CO₂ included.
        fuel_eur_per_mwh: f64,
    },
    /// A heat pump.
    HeatPump {
        /// Electric power at full load, MW.
        electric_mw: f64,
        /// Coefficient of performance.
        cop: f64,
    },
}

/// A validated heat site.
#[derive(Debug, Clone, PartialEq)]
pub struct Site {
    /// Id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// The demand file, relative to the site file.
    pub demand: String,
    /// The unit.
    pub unit: Unit,
    /// Usable tank energy, MWh.
    pub tank_mwh: f64,
    /// Standing loss, percent per day.
    pub loss_percent_per_day: f64,
    /// Tank content at the start of the day, MWh.
    pub start_mwh: f64,
    /// Peak boiler: heat MW and €/MWh heat.
    pub boiler: Option<(f64, f64)>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSite {
    id: Spanned<String>,
    #[serde(default)]
    name: String,
    demand: Spanned<String>,
    chp: Option<Spanned<RawChp>>,
    heat_pump: Option<Spanned<RawHeatPump>>,
    tank: Spanned<RawTank>,
    boiler: Option<RawBoiler>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawChp {
    electric_mw: Spanned<f64>,
    heat_mw: Spanned<f64>,
    fuel_mw: Spanned<f64>,
    fuel_eur_per_mwh: Spanned<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawHeatPump {
    electric_mw: Spanned<f64>,
    cop: Spanned<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTank {
    energy_mwh: Spanned<f64>,
    loss_percent_per_day: Spanned<f64>,
    start_mwh: Spanned<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBoiler {
    heat_mw: Spanned<f64>,
    eur_per_mwh: Spanned<f64>,
}

struct Check<'a> {
    lines: Lines<'a>,
    problems: Vec<HeatProblem>,
}

impl Check<'_> {
    fn at(&mut self, offset: usize, field: &str, message: impl Into<String>) {
        self.problems.push(HeatProblem {
            line: self.lines.of(offset),
            field: Some(field.to_owned()),
            message: message.into(),
        });
    }

    /// `v` if finite and within `lo..=hi` (`lo` excluded when `open`), else a problem.
    fn num(&mut self, v: &Spanned<f64>, field: &str, lo: f64, hi: f64, open: bool) -> f64 {
        let x = *v.get_ref();
        let ok = x.is_finite() && x <= hi && if open { x > lo } else { x >= lo };
        if !ok {
            let from = if open { "above" } else { "from" };
            self.at(
                v.span().start,
                field,
                format!("{x} must be {from} {lo} to {hi}"),
            );
        }
        x
    }
}

/// Parses and validates a site file.
///
/// # Errors
/// Every problem, each with its line and field.
pub fn parse_site(text: &str) -> Result<Site, Vec<HeatProblem>> {
    let mut c = Check {
        lines: Lines(text),
        problems: Vec::new(),
    };
    let raw: RawSite = match toml::from_str(text) {
        Ok(r) => r,
        Err(e) => {
            return Err(vec![HeatProblem {
                line: e.span().map_or(0, |s| c.lines.of(s.start)),
                field: None,
                message: e.message().to_owned(),
            }]);
        }
    };
    let id = raw.id.get_ref().trim().to_owned();
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        c.at(
            raw.id.span().start,
            "id",
            "use 1 to 64 lowercase letters, digits and hyphens",
        );
    }
    let demand = raw.demand.get_ref().trim().to_owned();
    if demand.is_empty() || !demand.ends_with(".csv") {
        c.at(
            raw.demand.span().start,
            "demand",
            "name a .csv file beside the site file",
        );
    }
    let unit = match (&raw.chp, &raw.heat_pump) {
        (Some(chp), None) => {
            let r = chp.get_ref();
            let electric_mw = c.num(&r.electric_mw, "chp.electric_mw", 0.0, 1000.0, true);
            let heat_mw = c.num(&r.heat_mw, "chp.heat_mw", 0.0, 1000.0, true);
            let fuel_mw = c.num(&r.fuel_mw, "chp.fuel_mw", 0.0, 3000.0, true);
            let fuel_eur_per_mwh = c.num(
                &r.fuel_eur_per_mwh,
                "chp.fuel_eur_per_mwh",
                0.0,
                1000.0,
                false,
            );
            if fuel_mw < electric_mw + heat_mw {
                c.at(
                    r.fuel_mw.span().start,
                    "chp.fuel_mw",
                    format!(
                        "{fuel_mw} MW of fuel cannot give {electric_mw} MW of power and {heat_mw} MW \
                         of heat"
                    ),
                );
            }
            Some(Unit::Chp {
                electric_mw,
                heat_mw,
                fuel_mw,
                fuel_eur_per_mwh,
            })
        }
        (None, Some(hp)) => {
            let r = hp.get_ref();
            Some(Unit::HeatPump {
                electric_mw: c.num(&r.electric_mw, "heat_pump.electric_mw", 0.0, 1000.0, true),
                cop: c.num(&r.cop, "heat_pump.cop", 1.0, 15.0, false),
            })
        }
        (Some(chp), Some(_)) => {
            c.at(
                chp.span().start,
                "chp",
                "a site has one unit: [chp] or [heat_pump], not both",
            );
            None
        }
        (None, None) => {
            c.problems.push(HeatProblem {
                line: 0,
                field: None,
                message: "a site needs one unit: [chp] or [heat_pump]".to_owned(),
            });
            None
        }
    };
    let t = raw.tank.get_ref();
    let tank_mwh = c.num(&t.energy_mwh, "tank.energy_mwh", 0.0, 100_000.0, false);
    let loss = c.num(
        &t.loss_percent_per_day,
        "tank.loss_percent_per_day",
        0.0,
        50.0,
        false,
    );
    let start = c.num(&t.start_mwh, "tank.start_mwh", 0.0, 100_000.0, false);
    if start > tank_mwh {
        c.at(
            t.start_mwh.span().start,
            "tank.start_mwh",
            format!("{start} MWh does not fit a {tank_mwh} MWh tank"),
        );
    }
    let boiler = raw.boiler.as_ref().map(|b| {
        (
            c.num(&b.heat_mw, "boiler.heat_mw", 0.0, 3000.0, true),
            c.num(&b.eur_per_mwh, "boiler.eur_per_mwh", 0.0, 1000.0, false),
        )
    });
    match unit {
        Some(unit) if c.problems.is_empty() => Ok(Site {
            id,
            name: if raw.name.trim().is_empty() {
                raw.id.into_inner()
            } else {
                raw.name
            },
            demand,
            unit,
            tank_mwh,
            loss_percent_per_day: loss,
            start_mwh: start,
            boiler,
        }),
        _ => Err(c.problems),
    }
}

/// A heat demand series: `start_utc,heat_mw[,cop]`, 15 or 60 minutes apart.
#[derive(Debug, Clone, PartialEq)]
pub struct Demand {
    /// Rows in time order.
    rows: Vec<(OffsetDateTime, f64, Option<f64>)>,
    /// Minutes between rows.
    step: u16,
}

/// One day's demand on the day's grid.
#[derive(Debug, Clone, PartialEq)]
pub struct DayDemand {
    /// Heat, MW per interval.
    pub heat_mw: Vec<f64>,
    /// COP per interval, when the file gives one.
    pub cop: Option<Vec<f64>>,
}

impl Demand {
    /// Parses a demand CSV.
    ///
    /// # Errors
    /// Every line that is not a demand, then a mixed or unsupported step, each with its line.
    pub fn parse(text: &str) -> Result<Self, Vec<HeatProblem>> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut lines = text.lines().enumerate();
        let mut problems = Vec::new();
        let problem = |line: usize, field: Option<&str>, message: String| HeatProblem {
            line,
            field: field.map(str::to_owned),
            message,
        };
        let with_cop = match lines.next().map(|(_, h)| h.trim()) {
            Some("start_utc,heat_mw") => false,
            Some("start_utc,heat_mw,cop") => true,
            _ => {
                return Err(vec![problem(
                    1,
                    None,
                    "header must be `start_utc,heat_mw` or `start_utc,heat_mw,cop`".to_owned(),
                )]);
            }
        };
        let mut rows = Vec::new();
        for (i, raw) in lines {
            let raw = raw.trim();
            if raw.is_empty() {
                continue;
            }
            let line = i + 1;
            if rows.len() == MAX_DEMAND_ROWS {
                return Err(vec![problem(
                    line,
                    None,
                    format!("more than {MAX_DEMAND_ROWS} rows"),
                )]);
            }
            let cells: Vec<&str> = raw.split(',').map(str::trim).collect();
            if cells.len() != if with_cop { 3 } else { 2 } {
                problems.push(problem(line, None, "wrong number of fields".to_owned()));
                continue;
            }
            let start = OffsetDateTime::parse(cells[0], &Rfc3339);
            let heat = cells[1]
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && (0.0..=10_000.0).contains(v));
            let cop = with_cop.then(|| {
                cells[2]
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite() && (1.0..=15.0).contains(v))
            });
            match (start, heat, cop) {
                (Err(_), ..) => problems.push(problem(
                    line,
                    Some("start_utc"),
                    format!("{:?} is not an RFC 3339 instant", cells[0]),
                )),
                (_, None, _) => problems.push(problem(
                    line,
                    Some("heat_mw"),
                    format!("{:?} must be a number from 0 to 10000", cells[1]),
                )),
                (_, _, Some(None)) => problems.push(problem(
                    line,
                    Some("cop"),
                    format!("{:?} must be a number from 1 to 15", cells[2]),
                )),
                (Ok(s), Some(h), c) => rows.push((s, h, c.flatten(), line)),
            }
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        rows.sort_by_key(|r| r.0);
        // The step is the smallest gap; every gap is whole steps (a missing row is the day's
        // problem), and every row starts on the step's grid.
        let step = rows
            .windows(2)
            .map(|w| (w[1].0 - w[0].0).whole_minutes())
            .filter(|g| *g > 0)
            .min()
            .unwrap_or(60);
        if step != 15 && step != 60 {
            return Err(vec![problem(
                0,
                Some("start_utc"),
                format!("rows are {step} minutes apart: use 15 or 60"),
            )]);
        }
        for (i, r) in rows.iter().enumerate() {
            if i > 0 && rows[i - 1].0 == r.0 {
                problems.push(problem(
                    r.3,
                    Some("start_utc"),
                    "duplicate instant".to_owned(),
                ));
            }
            if r.0.second() != 0 || i64::from(r.0.minute()) % step != 0 {
                problems.push(problem(
                    r.3,
                    Some("start_utc"),
                    format!("does not start on a {step}-minute boundary"),
                ));
            }
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        let step = u16::try_from(step).unwrap_or(60);
        Ok(Self {
            rows: rows.into_iter().map(|(s, h, c, _)| (s, h, c)).collect(),
            step,
        })
    }

    /// Minutes between rows.
    #[must_use]
    pub fn step_minutes(&self) -> u16 {
        self.step
    }

    /// The demand of `day` on its grid of `minutes`: an hourly value stands for its quarter-hours,
    /// quarter-hours are averaged to an hour (the same energy).
    ///
    /// # Errors
    /// The first instant of the day the file does not hold.
    pub fn day(&self, day: &BusinessDay, minutes: u16) -> Result<DayDemand, HeatProblem> {
        let missing = |t: OffsetDateTime| HeatProblem {
            line: 0,
            field: None,
            message: format!(
                "no heat demand for {} of {}",
                t.format(&Rfc3339).unwrap_or_default(),
                day.date()
            ),
        };
        let step = Duration::minutes(i64::from(self.step));
        let unit = Duration::minutes(i64::from(minutes));
        let at = |t: OffsetDateTime| -> Option<&(OffsetDateTime, f64, Option<f64>)> {
            self.rows
                .binary_search_by_key(&t, |r| r.0)
                .ok()
                .map(|i| &self.rows[i])
        };
        let (mut heat, mut cop) = (Vec::new(), Vec::new());
        let mut t = day.start();
        while t < day.end() {
            if self.step >= minutes {
                // The row covering t.
                let offset = (t - day.start()).whole_minutes() % i64::from(self.step);
                let row = at(t - Duration::minutes(offset)).ok_or_else(|| missing(t))?;
                heat.push(row.1);
                cop.push(row.2);
            } else {
                let mut parts = Vec::new();
                let mut s = t;
                while s < t + unit {
                    parts.push(at(s).ok_or_else(|| missing(s))?);
                    s += step;
                }
                #[expect(clippy::cast_precision_loss, reason = "four quarter-hours")]
                let n = parts.len() as f64;
                heat.push(parts.iter().map(|r| r.1).sum::<f64>() / n);
                cop.push(
                    parts
                        .iter()
                        .map(|r| r.2)
                        .sum::<Option<f64>>()
                        .map(|c| c / n),
                );
            }
            t += unit;
        }
        let cop = cop.into_iter().collect::<Option<Vec<f64>>>();
        Ok(DayDemand { heat_mw: heat, cop })
    }
}
