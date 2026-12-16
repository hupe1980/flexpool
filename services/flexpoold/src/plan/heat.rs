//! The heat site's day (047): a CHP or a heat pump, its tank and a peak boiler planned against the
//! day's prices — the published ones once they exist, else the forecast's mean — with the tank and
//! without it.
//!
//! The site is read once at start (`heat.site`, 047-heat-site/SR-001, SR-002). A plan is solved under
//! the planner's one permit and cached like the battery plans (047-heat-site/SR-004), and every plan
//! passes an independent re-simulation before it is shown (047-heat-site/SR-003). The tool is read
//! only (047-heat-site/SR-005): the plan is computed, never chosen by an agent.

use std::sync::Arc;

use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use flexpool_core::BusinessDay;
use flexpool_plan::{HeatDay, HeatSchedule, HeatSite, HeatUnit, PlanError, plan_heat};
use flexpool_portfolio::heat::{Demand, Site};
use flexpool_service::problem::{ClientError, ErrorCode};
use serde::{Deserialize, Serialize};
use time::Date;
use utoipa::{IntoParams, ToSchema};

use super::{Key, PlanParams, Plans, Problem, parse, r2, r4, rfc3339, serve};

/// The heat site the daemon plans, read at start: the site file and its demand.
#[derive(Debug)]
pub struct HeatFiles {
    /// The site: unit, tank and boiler.
    pub site: Site,
    /// Its heat demand (and COP) by interval.
    pub demand: Demand,
}

/// The query of the heat plan.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct HeatParams {
    /// Delivery day `YYYY-MM-DD` (default: the replayed day).
    pub day: Option<String>,
    /// Forecast model priced on before the prices are published (default `ensemble`).
    pub model: Option<String>,
}

/// The heat unit.
#[derive(Debug, Serialize, ToSchema)]
pub struct HeatUnitView {
    /// `chp` or `heat-pump`.
    pub kind: String,
    /// Electric power at full load, MW: produced by a CHP, drawn by a heat pump.
    pub electric_mw: f64,
    /// Heat at full load, MW (a heat pump's at its rated COP).
    pub heat_mw: f64,
    /// The heat pump's rated COP.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cop: Option<f64>,
}

/// One plan's cost, €.
#[derive(Debug, Serialize, ToSchema)]
pub struct HeatCostView {
    /// Power: bought (positive) or sold (negative).
    pub electricity_eur: f64,
    /// The CHP's fuel.
    pub fuel_eur: f64,
    /// The peak boiler.
    pub boiler_eur: f64,
    /// All of it.
    pub cost_eur: f64,
}

impl From<&HeatSchedule> for HeatCostView {
    fn from(s: &HeatSchedule) -> Self {
        Self {
            electricity_eur: r2(s.electricity_eur),
            fuel_eur: r2(s.fuel_eur),
            boiler_eur: r2(s.boiler_eur),
            cost_eur: r2(s.cost_eur()),
        }
    }
}

/// One market time unit of the plan with the tank.
#[derive(Debug, Serialize, ToSchema)]
pub struct HeatIntervalView {
    /// Start, RFC 3339 UTC.
    pub start: String,
    /// The price planned on, €/MWh.
    pub price_eur_mwh: f64,
    /// The heat demand, MW.
    pub demand_mw: f64,
    /// The unit's load, 0 to 1.
    pub load: f64,
    /// Electric power, MW, fed in positive: produced by a CHP (≥ 0), drawn by a heat pump (≤ 0).
    pub electric_mw: f64,
    /// Heat from the unit, MW.
    pub unit_heat_mw: f64,
    /// Heat from the boiler, MW.
    pub boiler_mw: f64,
    /// The tank at the end of the interval, MWh.
    pub tank_mwh: f64,
}

/// The heat site's day: with the tank and without it.
#[derive(Debug, Serialize, ToSchema)]
pub struct HeatPlanView {
    pub site: String,
    pub name: String,
    pub day: String,
    /// The forecast model priced on (also named once the prices are published).
    pub model: String,
    /// `published` (the day-ahead auction's prices) or `forecast` (the model's mean, per unit).
    pub prices: String,
    /// When the priced-on forecast was issued; absent on published prices.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issued_at: Option<String>,
    /// The market time unit, minutes.
    pub minutes: u16,
    pub unit: HeatUnitView,
    /// The tank, MWh.
    pub tank_mwh: f64,
    /// The tank at the start of the day, MWh; the plan ends at least as full.
    pub start_mwh: f64,
    /// The peak boiler's heat, MW; absent without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub boiler_mw: Option<f64>,
    pub with_tank: HeatCostView,
    pub without_tank: HeatCostView,
    /// What the tank saves on the day, € (negative: what its standing loss costs).
    pub saving_eur: f64,
    /// The saving as a share of the cost without the tank.
    pub saving_share: f64,
    pub intervals: Vec<HeatIntervalView>,
}

impl Plans {
    fn heat_plan(
        &self,
        files: &HeatFiles,
        day: Date,
        model: &str,
    ) -> Result<HeatPlanView, Problem> {
        let bd = BusinessDay::new(day).map_err(|e| Problem::NotFound(e.to_string()))?;
        let now = self.forecasts.now();
        let (prices, minutes, source, issued_at) = match self.forecasts.published(day, now) {
            Some(p) => {
                let minutes =
                    u16::try_from(usize::from(bd.len()) * 15 / p.len().max(1)).unwrap_or(15);
                (p, minutes, "published", None)
            }
            None => {
                let at = self.forecasts.gate(day).map_or(now, |g| now.min(g));
                let (f, _) = self
                    .forecasts
                    .as_of(day, model, at)
                    .map_err(Problem::NotFound)?;
                #[expect(clippy::cast_precision_loss, reason = "nine deciles")]
                let mean = |q: &[f64; 9]| q.iter().sum::<f64>() / q.len() as f64;
                let p = f.intervals.iter().map(|i| mean(&i.q)).collect();
                (p, f.minutes, "forecast", Some(rfc3339(f.issued_at)))
            }
        };
        let demand = files
            .demand
            .day(&bd, minutes)
            .map_err(|e| Problem::NotFound(e.to_string()))?;
        if demand.heat_mw.len() != prices.len() {
            return Err(Problem::NotFound(format!(
                "{day} has {} prices for {} intervals of {minutes} minutes",
                prices.len(),
                demand.heat_mw.len()
            )));
        }
        let site = HeatSite::from(&files.site);
        let plan = plan_heat(
            &site,
            &HeatDay {
                prices: &prices,
                demand_mw: &demand.heat_mw,
                cop: demand.cop.as_deref(),
                hours: f64::from(minutes) / 60.0,
            },
        )
        .map_err(Problem::Plan)?;
        let w = &plan.with_tank;
        let step = time::Duration::minutes(i64::from(minutes));
        let intervals = (0..prices.len())
            .map(|t| HeatIntervalView {
                start: rfc3339(bd.start() + step * i32::try_from(t).unwrap_or(0)),
                price_eur_mwh: r2(prices[t]),
                demand_mw: r4(demand.heat_mw[t]),
                load: r4(w.load[t]),
                electric_mw: r4(w.electric_mw[t]),
                unit_heat_mw: r4(w.unit_heat_mw[t]),
                boiler_mw: r4(w.boiler_mw[t]),
                tank_mwh: r4(w.level_mwh[t]),
            })
            .collect();
        let saving = plan.saving_eur();
        let unit = match site.unit {
            HeatUnit::Chp {
                electric_mw,
                heat_mw,
                ..
            } => HeatUnitView {
                kind: "chp".into(),
                electric_mw,
                heat_mw,
                cop: None,
            },
            HeatUnit::HeatPump { electric_mw, cop } => HeatUnitView {
                kind: "heat-pump".into(),
                electric_mw,
                heat_mw: electric_mw * cop,
                cop: Some(cop),
            },
        };
        Ok(HeatPlanView {
            site: files.site.id.clone(),
            name: files.site.name.clone(),
            day: day.to_string(),
            model: model.to_owned(),
            prices: source.into(),
            issued_at,
            minutes,
            unit,
            tank_mwh: site.tank.energy_mwh,
            start_mwh: site.tank.start_mwh,
            boiler_mw: site.boiler.map(|b| b.heat_mw),
            with_tank: w.into(),
            without_tank: (&plan.without_tank).into(),
            saving_eur: r2(saving),
            saving_share: r4(saving / plan.without_tank.cost_eur().abs().max(1.0)),
            intervals,
        })
    }
}

/// The heat site's day-ahead plan, with its tank and without it.
#[utoipa::path(get, path = "/api/v1/plan/heat", tag = "plan", params(HeatParams),
    responses((status = 200, description = "The plan with the tank and without it, and what the tank saves", body = HeatPlanView),
              (status = 400, description = "A bad day", body = crate::ProblemSchema),
              (status = 404, description = "No heat site is configured, or no demand, prices or forecast for the day", body = crate::ProblemSchema),
              (status = 409, description = "The site cannot meet the day's demand: the interval and the shortfall are named", body = crate::ProblemSchema),
              (status = 500, description = "The optimiser found no checked solution: no plan is shown", body = crate::ProblemSchema)),
    extensions(("x-mcp" = json!({"tool": "get_heat_plan", "level": "read"}))))]
pub(super) async fn get_heat(State(p): State<Arc<Plans>>, Query(q): Query<HeatParams>) -> Response {
    let Some(files) = p.heat.clone() else {
        return ClientError::new(
            ErrorCode::NotFound,
            "no heat site is configured: set heat.site (see /heat/ in the docs)",
        )
        .into_response();
    };
    let params = PlanParams {
        day: q.day,
        model: q.model,
        risk: None,
    };
    let (day, model, _) = match parse(&p.forecasts, &params) {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    let now = p.forecasts.now();
    let published = p.forecasts.published(day, now).is_some();
    // Published prices do not move with the clock.
    let at = if published {
        0
    } else {
        p.forecasts
            .gate(day)
            .map_or(now, |g| now.min(g))
            .unix_timestamp()
    };
    let key = Key::Heat(day, model.clone(), at);
    serve(p, key, move |p| {
        p.heat_plan(&files, day, &model)
            .map(|v| serde_json::to_value(v).unwrap_or_default())
    })
    .await
}

/// Refused plans: an uncoverable demand is the site's, not the planner's (FR-008).
pub(super) fn code(e: &PlanError) -> ErrorCode {
    match e {
        PlanError::Demand(_) => ErrorCode::Conflict,
        _ => ErrorCode::Internal,
    }
}
