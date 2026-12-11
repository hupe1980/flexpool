//! Balancing reserve in the plans (031): the reserve group of each pool, the balancing plan decided
//! before the FCR gate, and the reserve every later plan holds.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::OnceLock;

use flexpool_core::BusinessDay;
use flexpool_plan::{Capacity, Offer, Proposal, Reserve, ReserveKind, Risk, Tender, draw};
use flexpool_portfolio::{AssetKind, ReserveProduct};
use rust_decimal::prelude::ToPrimitive;
use serde::Serialize;
use time::{Date, OffsetDateTime};
use utoipa::ToSchema;

use super::{Plans, Problem, Settings, SkippedView, rfc3339};

/// MW held per pool, block and product (FCR, aFRR⁺, aFRR⁻).
pub(crate) type Held = BTreeMap<String, Vec<[f64; 3]>>;

type HoldFn = Box<dyn Fn(Date) -> Held + Send + Sync>;

/// Where the plans learn the reserve of a day: set once by the book.
#[derive(Default)]
pub(crate) struct Holding(OnceLock<HoldFn>);

impl std::fmt::Debug for Holding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Holding")
    }
}

/// `pool=fcr csv|pos csv|neg csv` per pool with any reserve, `;`-separated: the reserve as one line,
/// for cache keys and decision records.
pub(crate) fn held_line(held: &Held) -> String {
    let mut out = String::new();
    for (pool, blocks) in held {
        if blocks.iter().all(|b| b.iter().all(|mw| *mw == 0.0)) {
            continue;
        }
        let csv = |k: usize| {
            blocks
                .iter()
                .map(|b| format!("{}", b[k]))
                .collect::<Vec<_>>()
                .join(",")
        };
        if !out.is_empty() {
            out.push(';');
        }
        let _ = write!(out, "{pool}={}|{}|{}", csv(0), csv(1), csv(2));
    }
    out
}

/// The reserve of one pool from its `fcr csv|pos csv|neg csv` record field.
pub(crate) fn parse_held(text: &str) -> Option<Vec<[f64; 3]>> {
    let parts: Vec<Vec<f64>> = text
        .split('|')
        .map(|p| {
            p.split(',')
                .map(str::parse)
                .collect::<Result<Vec<f64>, _>>()
        })
        .collect::<Result<_, _>>()
        .ok()?;
    let [f, p, n] = parts.as_slice() else {
        return None;
    };
    (f.len() == p.len() && p.len() == n.len())
        .then(|| (0..f.len()).map(|b| [f[b], p[b], n[b]]).collect())
}

/// The block of each unit starting at `starts`: the six 4-hour products of the Berlin day.
pub(crate) fn block_of(day: Date, starts: &[OffsetDateTime]) -> Vec<usize> {
    let blocks = BusinessDay::new(day)
        .map(|d| flexpool_sim::synthetic::blocks(&d))
        .unwrap_or_default();
    starts
        .iter()
        .map(|s| blocks.iter().rposition(|b| b <= s).unwrap_or(0))
        .collect()
}

/// One block with reserve, for the plan view.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ReserveView {
    /// Block start (RFC 3339).
    pub start: String,
    /// Block end.
    pub end: String,
    /// FCR, MW.
    pub fcr_mw: f64,
    /// aFRR⁺, MW.
    pub afrr_pos_mw: f64,
    /// aFRR⁻, MW.
    pub afrr_neg_mw: f64,
}

/// The blocks of `day` with any of `held`.
pub(crate) fn views(day: Date, held: Option<&Vec<[f64; 3]>>) -> Vec<ReserveView> {
    let Ok(d) = BusinessDay::new(day) else {
        return Vec::new();
    };
    let blocks = flexpool_sim::synthetic::blocks(&d);
    held.map(|h| {
        h.iter()
            .enumerate()
            .filter(|(_, r)| r.iter().any(|mw| *mw > 0.0))
            .map(|(b, r)| ReserveView {
                start: blocks.get(b).map(|s| rfc3339(*s)).unwrap_or_default(),
                end: blocks
                    .get(b + 1)
                    .copied()
                    .map_or_else(|| rfc3339(d.end()), rfc3339),
                fcr_mw: r[0],
                afrr_pos_mw: r[1],
                afrr_neg_mw: r[2],
            })
            .collect()
    })
    .unwrap_or_default()
}

/// One pool's balancing proposal, typed.
#[derive(Debug, Clone)]
pub(crate) struct BalancingPool {
    pub id: String,
    pub name: String,
    /// The reserve group's batteries' rated power, MW.
    pub group_mw: f64,
    /// The reserve per direction allowed after N-1, MW.
    pub direction_mw: f64,
    pub offer: Offer,
    pub proposal: Proposal,
}

/// The balancing plan of a day, typed: decided as of the FCR gate (or earlier), the reserve
/// co-optimised with the day-ahead value.
#[derive(Debug, Clone)]
pub(crate) struct BalancingPlanned {
    pub day: Date,
    pub model: String,
    pub risk: Risk,
    pub issued_at: OffsetDateTime,
    /// The decision instant: what the forecast and the capacity history were read at.
    pub decided: OffsetDateTime,
    pub fcr_gate: OffsetDateTime,
    pub afrr_gate: OffsetDateTime,
    pub settings: Settings,
    /// Each block's start and end.
    pub blocks: Vec<(OffsetDateTime, OffsetDateTime)>,
    pub pools: Vec<BalancingPool>,
    /// Pools that offer nothing, and why.
    pub skipped: Vec<SkippedView>,
}

/// A pool's reserve group: rated power, largest battery, products — or why it has none.
struct Group {
    rated_mw: f64,
    largest_mw: f64,
    products: Vec<ReserveProduct>,
}

impl Plans {
    /// Lets the plans ask the book for a day's reserve (031). Only the first call counts.
    pub(crate) fn hold_with(&self, f: impl Fn(Date) -> Held + Send + Sync + 'static) {
        let _ = self.holding.0.set(Box::new(f));
    }

    /// The reserve the plans of `day` hold now.
    pub(crate) fn held(&self, day: Date) -> Held {
        self.holding.0.get().map(|f| f(day)).unwrap_or_default()
    }

    /// Hours of full delivery kept per MW and direction, from the PQ conditions' rules.
    fn endurance(&self, day: Date) -> Result<[f64; 3], Problem> {
        let hours = |id: &str| {
            self.forecasts
                .rules()
                .seconds(id, day)
                .map(|(s, _)| f64::from(s) / 3600.0)
                .map_err(|e| Problem::NotFound(e.to_string()))
        };
        let afrr = hours("afrr.endurance")?;
        Ok([hours("fcr.endurance")?, afrr, afrr])
    }

    /// The held reserve `mw` of a pool as a limit of its plan; `None` when it holds none.
    pub(crate) fn reserve(
        &self,
        day: Date,
        starts: &[OffsetDateTime],
        mw: Option<&Vec<[f64; 3]>>,
    ) -> Result<Option<Reserve>, Problem> {
        let Some(mw) = mw.filter(|m| m.iter().any(|b| b.iter().any(|v| *v > 0.0))) else {
            return Ok(None);
        };
        let block = block_of(day, starts);
        if block.last().map_or(0, |b| b + 1) != mw.len() {
            return Err(Problem::NotFound(format!(
                "the reserve of {day} does not have one value per block"
            )));
        }
        Ok(Some(Reserve {
            block,
            endurance_h: self.endurance(day)?,
            kind: ReserveKind::Hold(mw.clone()),
        }))
    }

    /// The reserve group of `pool`, or why it offers nothing.
    fn group(&self, pool: &str) -> Result<Group, &'static str> {
        let groups: Vec<_> = self
            .portfolio
            .reserve_groups()
            .filter(|g| g.pool.as_str() == pool)
            .collect();
        let group = match groups.as_slice() {
            [] => return Err("no-reserve-group"),
            [g] => *g,
            _ => return Err("several-reserve-groups"),
        };
        let mut powers: Vec<f64> = self
            .portfolio
            .assets()
            .filter(|a| {
                a.kind == AssetKind::Battery
                    && self
                        .portfolio
                        .reserve_group_of(a)
                        .is_some_and(|g| g.id == group.id)
            })
            .map(|a| a.rated_kw.value().to_f64().unwrap_or(0.0) / 1000.0)
            .collect();
        if powers.is_empty() {
            return Err("no-batteries-in-group");
        }
        powers.sort_by(f64::total_cmp);
        Ok(Group {
            rated_mw: powers.iter().sum(),
            largest_mw: powers.last().copied().unwrap_or(0.0),
            products: group.products.clone(),
        })
    }

    /// The balancing plan of `day` as of `at` with `settings` — the replay of a balancing record
    /// (031).
    pub(crate) fn balancing_at(
        &self,
        day: Date,
        model: &str,
        risk: Risk,
        at: OffsetDateTime,
        settings: Settings,
    ) -> Result<BalancingPlanned, Problem> {
        let rules = self.forecasts.rules();
        let missing = |e: flexpool_rules::Missing| Problem::NotFound(e.to_string());
        let (fcr_gate, _) = rules.gate("fcr.gate", day).map_err(missing)?;
        let (afrr_gate, _) = rules.gate("afrr.gate", day).map_err(missing)?;
        let (share, _) = rules.share("fcr.battery-share", day).map_err(missing)?;
        let (lo, hi, _) = rules
            .price_limits("afrr.energy-price-limits", day)
            .map_err(missing)?;
        let tender = Tender {
            volume: rules
                .granularity("balancing.volume-granularity", day)
                .map_err(missing)?
                .0,
            price: rules
                .granularity("balancing.price-granularity", day)
                .map_err(missing)?
                .0,
            pricing: {
                let fcr = rules.pricing("fcr.pricing", day).map_err(missing)?.0;
                let afrr = rules.pricing("afrr.pricing", day).map_err(missing)?.0;
                [fcr, afrr, afrr]
            },
            energy: (
                lo.value().to_f64().unwrap_or(-15_000.0),
                hi.value().to_f64().unwrap_or(15_000.0),
            ),
        };
        let capacity: Capacity = self
            .forecasts
            .capacity_as_of(day, at)
            .map_err(Problem::NotFound)?;
        let (forecast, rho) = self
            .forecasts
            .as_of(day, model, at)
            .map_err(Problem::NotFound)?;
        let market = flexpool_plan::Market::from_rules(rules, day)
            .map_err(|e| Problem::NotFound(e.to_string()))?;
        // The day-ahead's seed: the same draws the day-ahead plan values the power with.
        let seed = u64::try_from(day.to_julian_day()).unwrap_or(0);
        let scenarios = draw(&forecast, rho, seed, market.lo, market.hi).map_err(Problem::Plan)?;
        let starts: Vec<OffsetDateTime> = forecast.intervals.iter().map(|i| i.start).collect();
        let hours = f64::from(forecast.minutes) / 60.0;
        let block = block_of(day, &starts);
        let endurance_h = self.endurance(day)?;
        let share = share.to_f64().unwrap_or(0.8);
        let bd = BusinessDay::new(day).map_err(|e| Problem::NotFound(e.to_string()))?;
        let starts_of = flexpool_sim::synthetic::blocks(&bd);
        let blocks = starts_of
            .iter()
            .enumerate()
            .map(|(i, s)| {
                (
                    *s,
                    starts_of.get(i + 1).copied().unwrap_or_else(|| bd.end()),
                )
            })
            .collect();
        let mut pools = Vec::new();
        let mut skipped = Vec::new();
        for p in self.pools(settings) {
            let skip = |reason: &str| SkippedView {
                pool: p.id.clone(),
                name: p.name.clone(),
                reason: reason.to_owned(),
            };
            let Some(storage) = p.storage else {
                skipped.push(skip("no-batteries"));
                continue;
            };
            let group = match self.group(&p.id) {
                Ok(g) => g,
                Err(reason) => {
                    skipped.push(skip(reason));
                    continue;
                }
            };
            let order_cap = match settings.max_order_mw {
                0 => f64::INFINITY,
                cap => f64::from(cap),
            };
            let direction = if settings.reserve_n_minus_1 {
                group.rated_mw - group.largest_mw
            } else {
                group.rated_mw
            }
            .min(storage.power_mw);
            if direction < 1.0 {
                skipped.push(skip(if settings.reserve_n_minus_1 {
                    "n-minus-1"
                } else {
                    "too-small"
                }));
                continue;
            }
            let has = |r: ReserveProduct| group.products.contains(&r);
            let fcr = if has(ReserveProduct::Fcr) {
                (share * group.rated_mw).min(direction).min(order_cap)
            } else {
                0.0
            };
            let afrr = if has(ReserveProduct::Afrr) {
                direction.min(order_cap)
            } else {
                0.0
            };
            let offer = Offer {
                cap: [fcr, afrr, afrr],
                direction,
                endurance_h,
            };
            let proposal = flexpool_plan::propose(
                &storage, &scenarios, hours, risk, &block, &offer, &capacity, &tender,
            )
            .map_err(Problem::Plan)?;
            pools.push(BalancingPool {
                id: p.id,
                name: p.name,
                group_mw: group.rated_mw,
                direction_mw: direction,
                offer,
                proposal,
            });
        }
        Ok(BalancingPlanned {
            day,
            model: forecast.model.clone(),
            risk,
            issued_at: forecast.issued_at,
            decided: at,
            fcr_gate,
            afrr_gate,
            settings,
            blocks,
            pools,
            skipped,
        })
    }

    /// [`Plans::balancing_at`] off the async runtime, one solve at a time (plan/SR-002).
    pub(crate) async fn balancing_now(
        self: &std::sync::Arc<Self>,
        day: Date,
        model: String,
        risk: Risk,
        at: OffsetDateTime,
        settings: Settings,
    ) -> Result<BalancingPlanned, Problem> {
        let Ok(_permit) = self.solving.acquire().await else {
            return Err(Problem::NotFound("the planner is shutting down".into()));
        };
        let p = std::sync::Arc::clone(self);
        tokio::task::spawn_blocking(move || p.balancing_at(day, &model, risk, at, settings))
            .await
            .unwrap_or_else(|_| {
                Err(Problem::Plan(flexpool_plan::PlanError::Solver(
                    "the planner failed".into(),
                )))
            })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "tests fail loudly")]
mod tests {
    use super::*;

    #[test]
    fn a_held_line_round_trips() {
        let mut held = Held::new();
        held.insert("nord".into(), vec![[5.0, 2.0, 0.0], [0.0, 0.0, 3.0]]);
        held.insert("sued".into(), vec![[0.0; 3]; 2]);
        let line = held_line(&held);
        assert_eq!(line, "nord=5,0|2,0|0,3");
        let back = parse_held(line.split_once('=').unwrap().1).unwrap();
        assert_eq!(back, held["nord"]);
        assert!(parse_held("1,2|3").is_none());
    }
}
