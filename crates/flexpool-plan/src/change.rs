//! A change to a traded position in a later auction (030): the IDA1 re-plan and its paper fills.
//!
//! Once the day-ahead prices are published, the day-ahead revenue is sunk: maximising the revenue
//! of a change (new net − position) at the later auction's prices is maximising the whole schedule
//! at those prices. So the optimiser runs unchanged and the orders are the difference.

use rust_decimal::prelude::ToPrimitive;
use serde::Serialize;
use time::OffsetDateTime;

use crate::lp::{SOC_MAX, SOC_MIN, Schedule, Storage};
use crate::orders::{Fill, Market, Order, Side, orders};
use crate::{PlanError, Revenue, Risk, Step};

/// A pool's change in a later auction.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Change {
    /// The re-planned schedule, one per market time unit (net = position + change).
    pub steps: Vec<Step>,
    /// The orders: the quantised change per unit, sell positive.
    pub orders: Vec<Order>,
    /// The gain of the re-planned schedule over keeping the position, across the scenarios, €.
    pub gain: Revenue,
    /// The expected gain is below the threshold: the pool keeps its position (no orders).
    pub kept: bool,
}

/// Energy at the end of each unit for a net flow (sell positive), MW, from the start energy;
/// the storage window holds (a flow that would leave it is cut there).
fn levels(net: &[f64], storage: &Storage, hours: f64) -> Vec<f64> {
    let (lo, hi) = (SOC_MIN * storage.energy_mwh, SOC_MAX * storage.energy_mwh);
    let mut level = storage.start_mwh();
    net.iter()
        .map(|n| {
            level = if *n >= 0.0 {
                level - n * hours / storage.eta_discharge()
            } else {
                level - n * hours * storage.eta_charge()
            }
            .clamp(lo, hi);
            level
        })
        .collect()
}

/// Revenue of a net flow at `prices`, cycle cost included, with the energy left at the end
/// (above the start) valued at the mean price — as the day-ahead's paper execution values it.
fn value(net: &[f64], prices: &[f64], storage: &Storage, hours: f64) -> f64 {
    let flows: f64 = net
        .iter()
        .zip(prices)
        .map(|(n, p)| (p * n - storage.cycle_cost * n.max(0.0)) * hours)
        .sum();
    #[expect(clippy::cast_precision_loss, reason = "at most 100 units")]
    let mean = prices.iter().sum::<f64>() / prices.len().max(1) as f64;
    let end = levels(net, storage, hours).last().copied();
    flows + end.map_or(0.0, |e| (e - storage.start_mwh()) * mean)
}

/// Re-plans `storage` at `scenarios` (one price per unit starting at `starts`) given the traded
/// `position` (net MW per unit, sell positive). The orders are the change; below `min_gain` €
/// expected, the pool keeps its position.
///
/// # Errors
/// [`PlanError`] when the problem has no checked solution or a number cannot be quantised.
#[expect(
    clippy::too_many_arguments,
    reason = "the same inputs as `plan` plus the position"
)]
pub fn rebalance(
    storage: &Storage,
    position: &[f64],
    scenarios: &[Vec<f64>],
    starts: &[OffsetDateTime],
    hours: f64,
    risk: Risk,
    market: &Market,
    min_gain: f64,
    reserve: Option<&crate::Reserve>,
) -> Result<Change, PlanError> {
    if position.len() != starts.len() {
        return Err(PlanError::Limits(format!(
            "the position has {} units, the auction {}",
            position.len(),
            starts.len()
        )));
    }
    let schedule = crate::solve_with(storage, scenarios, hours, risk.beta(), reserve)?.schedule;
    let net: Vec<f64> = schedule
        .discharge
        .iter()
        .zip(&schedule.charge)
        .map(|(d, c)| d - c)
        .collect();
    let mut gains: Vec<f64> = scenarios
        .iter()
        .map(|p| value(&net, p, storage, hours) - value(position, p, storage, hours))
        .collect();
    gains.sort_by(f64::total_cmp);
    #[expect(clippy::cast_precision_loss, reason = "a few hundred scenarios")]
    let s = gains.len() as f64;
    let at = |level: f64| {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss,
            reason = "an index into a few hundred gains"
        )]
        let i = ((gains.len() - 1) as f64 * level).round() as usize;
        gains[i]
    };
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "a count of a few hundred"
    )]
    let tail = ((gains.len() as f64 * crate::CVAR_ALPHA).ceil() as usize).max(1);
    #[expect(clippy::cast_precision_loss, reason = "a count of a few hundred")]
    let gain = Revenue {
        expected: gains.iter().sum::<f64>() / s,
        p10: at(0.1),
        p90: at(0.9),
        cvar10: gains[..tail].iter().sum::<f64>() / tail as f64,
    };
    let expected: Vec<f64> = (0..starts.len())
        .map(|t| scenarios.iter().map(|p| p[t]).sum::<f64>() / s)
        .collect();
    let band: Vec<(f64, f64)> = (0..starts.len())
        .map(|t| {
            let mut ps: Vec<f64> = scenarios.iter().map(|p| p[t]).collect();
            ps.sort_by(f64::total_cmp);
            (ps[0], ps[ps.len() - 1])
        })
        .collect();
    let kept = gain.expected < min_gain;
    // The change as a schedule: the order builder quantises its net per unit toward zero, so the
    // position plus the change stays between the old and the new net — within the power limit.
    let change = Schedule {
        charge: net
            .iter()
            .zip(position)
            .map(|(n, p)| (p - n).max(0.0))
            .collect(),
        discharge: net
            .iter()
            .zip(position)
            .map(|(n, p)| (n - p).max(0.0))
            .collect(),
        soc: schedule.soc.clone(),
        water_value: schedule.water_value.clone(),
    };
    let orders = if kept {
        Vec::new()
    } else {
        orders(&change, starts, &expected, &band, market)?
    };
    let steps = starts
        .iter()
        .enumerate()
        .map(|(t, start)| Step {
            start: *start,
            charge_mw: schedule.charge[t],
            discharge_mw: schedule.discharge[t],
            soc_mwh: schedule.soc[t],
            water_value: schedule.water_value[t],
            expected_price: expected[t],
            low: band[t].0,
            high: band[t].1,
        })
        .collect();
    Ok(Change {
        steps,
        orders,
        gain,
        kept,
    })
}

/// Paper execution of a change: each order fills when the auction price meets its limit, cut so
/// the position plus the change keeps the storage window (never past the order, never against
/// it). Returns the fills (MW of change delivered) and the change's revenue, €: the price of the
/// change, the change in cycle cost and the change in energy left at the end.
#[must_use]
pub fn execute_change(
    position: &[f64],
    orders: &[Order],
    starts: &[OffsetDateTime],
    prices: &[f64],
    storage: &Storage,
    hours: f64,
) -> (Vec<Fill>, f64) {
    let (lo, hi) = (SOC_MIN * storage.energy_mwh, SOC_MAX * storage.energy_mwh);
    let mut level = storage.start_mwh();
    let mut combined = Vec::with_capacity(starts.len());
    let mut fills = Vec::with_capacity(orders.len());
    for (t, start) in starts.iter().enumerate() {
        let base = position.get(t).copied().unwrap_or(0.0);
        let price = prices[t];
        let order = orders.iter().find(|o| o.start == *start);
        let meets = order.is_some_and(|o| {
            let limit = o.limit.to_f64().unwrap_or(0.0);
            match o.side {
                Side::Sell => price >= limit,
                Side::Buy => price <= limit,
            }
        });
        let wanted = order.filter(|_| meets).map_or(0.0, |o| {
            let mw = o.mw.to_f64().unwrap_or(0.0);
            if o.side == Side::Sell { mw } else { -mw }
        });
        // What the window allows this unit, net, sell positive.
        let up = ((level - lo) * storage.eta_discharge() / hours).max(0.0);
        let down = -((hi - level) / (storage.eta_charge() * hours)).max(0.0);
        let net = (base + wanted).clamp(down.min(base), up.max(base));
        let delta = (net - base).clamp(wanted.min(0.0), wanted.max(0.0));
        let net = base + delta;
        level = if net >= 0.0 {
            level - net * hours / storage.eta_discharge()
        } else {
            level - net * hours * storage.eta_charge()
        };
        combined.push(net);
        if order.is_some() {
            fills.push(Fill {
                start: *start,
                filled: meets,
                mw: delta.abs(),
                price,
            });
        }
    }
    let revenue =
        value(&combined, prices, storage, hours) - value(position, prices, storage, hours);
    (fills, revenue)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::float_cmp, reason = "tests fail loudly")]
mod tests {
    use super::*;
    use flexpool_core::Granularity;
    use rust_decimal::Decimal;

    const STORAGE: Storage = Storage {
        power_mw: 1.0,
        energy_mwh: 2.0,
        round_trip: 0.9,
        cycle_cost: 0.0,
    };

    fn market() -> Market {
        Market {
            volume: Granularity::new(
                Decimal::new(1, 1),
                flexpool_core::RoundDirection::TowardZero,
            )
            .unwrap(),
            price: Granularity::new(
                Decimal::new(1, 2),
                flexpool_core::RoundDirection::NearestHalfEven,
            )
            .unwrap(),
            lo: -9999.0,
            hi: 9999.0,
        }
    }

    fn starts(n: usize) -> Vec<OffsetDateTime> {
        (0..n)
            .map(|i| {
                time::macros::datetime!(2025-10-01 22:00 UTC)
                    + time::Duration::hours(i64::try_from(i).unwrap())
            })
            .collect()
    }

    /// Cheap then dear: buy, then sell.
    fn prices() -> Vec<f64> {
        vec![10.0, 10.0, 10.0, 200.0, 200.0, 200.0]
    }

    /// 030 R3: from an idle position the change is the whole new schedule and gains; from the
    /// re-planned position itself there is nothing to gain, so the pool keeps it.
    #[test]
    fn the_change_is_the_difference_and_nothing_is_traded_twice() {
        let p = prices();
        let s = starts(p.len());
        let idle = vec![0.0; p.len()];
        let c = rebalance(
            &STORAGE,
            &idle,
            std::slice::from_ref(&p),
            &s,
            1.0,
            Risk::Neutral,
            &market(),
            1.0,
            None,
        )
        .unwrap();
        assert!(!c.kept && c.gain.expected > 100.0, "{:?}", c.gain);
        assert!(c.orders.iter().any(|o| o.side == Side::Buy));
        assert!(c.orders.iter().any(|o| o.side == Side::Sell));
        let replanned: Vec<f64> = c
            .steps
            .iter()
            .map(|x| x.discharge_mw - x.charge_mw)
            .collect();
        let again = rebalance(
            &STORAGE,
            &replanned,
            &[p],
            &s,
            1.0,
            Risk::Neutral,
            &market(),
            1.0,
            None,
        )
        .unwrap();
        assert!(again.kept, "{:?}", again.gain);
        assert!(again.orders.is_empty());
    }

    /// 030 FR-004: below the threshold, no orders.
    #[test]
    fn a_small_gain_keeps_the_position() {
        let p = prices();
        let s = starts(p.len());
        let c = rebalance(
            &STORAGE,
            &vec![0.0; p.len()],
            &[p],
            &s,
            1.0,
            Risk::Neutral,
            &market(),
            1e6,
            None,
        )
        .unwrap();
        assert!(c.kept && c.orders.is_empty());
    }

    /// 030 R4: a change fills where its price meets the limit and earns at the auction price;
    /// a missed limit keeps the position; the window holds.
    #[test]
    fn a_change_fills_on_its_limit_within_the_window() {
        let p = prices();
        let s = starts(p.len());
        let idle = vec![0.0; p.len()];
        let c = rebalance(
            &STORAGE,
            &idle,
            std::slice::from_ref(&p),
            &s,
            1.0,
            Risk::Neutral,
            &market(),
            1.0,
            None,
        )
        .unwrap();
        let (fills, revenue) = execute_change(&idle, &c.orders, &s, &p, &STORAGE, 1.0);
        assert!(fills.iter().all(|f| f.filled));
        assert!(revenue > 100.0, "{revenue}");
        // Every buy misses: the sells are cut to what the start energy allows.
        let dear: Vec<f64> = p.iter().map(|x| x + 1000.0).collect();
        let (fills, _) = execute_change(&idle, &c.orders, &s, &dear, &STORAGE, 1.0);
        let sold: f64 = fills
            .iter()
            .zip(&c.orders)
            .filter(|(_, o)| o.side == Side::Sell)
            .map(|(f, _)| f.mw)
            .sum();
        let room = (STORAGE.start_mwh() - SOC_MIN * STORAGE.energy_mwh) * STORAGE.eta_discharge();
        assert!(sold <= room + 1e-9, "{sold} > {room}");
        assert!(
            fills
                .iter()
                .zip(&c.orders)
                .filter(|(_, o)| o.side == Side::Buy)
                .all(|(f, _)| !f.filled && f.mw == 0.0)
        );
    }
}
