//! Balancing capacity bids from the storage programme (031).
//!
//! The reserve is chosen once per day against the expected capacity prices, rounded to the
//! product's volume step and then held: the duals of the held reserve are what each MW costs the
//! energy plan — the opportunity cost every bid price starts from. Pay-as-cleared products bid
//! that cost (a price taker's best answer); pay-as-bid products bid the price that maximises
//! (price − cost) × share of past clearing prices at or above it. aFRR energy prices come from the
//! water values of the block.

use flexpool_core::{Granularity, quantize};
use flexpool_rules::Pricing;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use serde::Serialize;

use crate::lp::{AFRR_NEG, AFRR_POS, FCR, Reserve, ReserveKind, Schedule, Storage, solve_with};
use crate::{PlanError, Risk};

/// What the balancing market rules say on the day.
#[derive(Debug, Clone, Copy)]
pub struct Tender {
    /// Volume step (whole MW, toward zero).
    pub volume: Granularity,
    /// Price step, capacity and energy.
    pub price: Granularity,
    /// How FCR, aFRR⁺ and aFRR⁻ pay their awards.
    pub pricing: [Pricing; 3],
    /// The aFRR energy price range, €/MWh.
    pub energy: (f64, f64),
}

/// What a pool may offer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Offer {
    /// MW per product; 0 for a product the reserve group is not prequalified for.
    pub cap: [f64; 3],
    /// MW per direction (FCR + aFRR⁺, FCR + aFRR⁻): the reserve group's power after N-1.
    pub direction: f64,
    /// Hours of full delivery kept in store per MW of each product.
    pub endurance_h: [f64; 3],
}

/// The past clearing prices per block and product, €/MW for the block, known at the decision.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Capacity {
    /// Per block, per product, the prices of past days.
    pub history: Vec<[Vec<f64>; 3]>,
}

impl Capacity {
    /// The mean past price of `product` in `block`, 0 without history.
    #[must_use]
    pub fn mean(&self, block: usize, product: usize) -> f64 {
        self.history.get(block).map_or(0.0, |h| {
            let v = &h[product];
            #[expect(clippy::cast_precision_loss, reason = "a few dozen days")]
            let n = v.len() as f64;
            if v.is_empty() {
                0.0
            } else {
                v.iter().sum::<f64>() / n
            }
        })
    }

    /// The share of past prices of `product` in `block` at or above `price`.
    #[must_use]
    pub fn share(&self, block: usize, product: usize, price: f64) -> f64 {
        self.history.get(block).map_or(0.0, |h| {
            let v = &h[product];
            #[expect(clippy::cast_precision_loss, reason = "a few dozen days")]
            let share = v.iter().filter(|p| **p >= price - 1e-9).count() as f64 / v.len() as f64;
            if v.is_empty() { 0.0 } else { share }
        })
    }

    /// The mean past payment of a pay-as-cleared award at `price`: the clearing price when it is
    /// at or above the bid, nothing otherwise.
    fn cleared(&self, block: usize, product: usize, price: f64) -> f64 {
        self.history.get(block).map_or(0.0, |h| {
            let v = &h[product];
            #[expect(clippy::cast_precision_loss, reason = "a few dozen days")]
            let n = v.len() as f64;
            if v.is_empty() {
                0.0
            } else {
                v.iter().filter(|p| **p >= price - 1e-9).sum::<f64>() / n
            }
        })
    }
}

/// One capacity bid.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Bid {
    /// The block, from 0.
    pub block: usize,
    /// [`FCR`], [`AFRR_POS`] or [`AFRR_NEG`].
    pub product: usize,
    /// MW, on the volume step.
    #[serde(with = "rust_decimal::serde::str")]
    pub mw: Decimal,
    /// €/MW for the block, on the price step.
    #[serde(with = "rust_decimal::serde::str")]
    pub price: Decimal,
    /// What one more MW costs the energy plan, €/MW for the block.
    pub cost: f64,
    /// The share of past clearing prices at or above the price.
    pub share: f64,
    /// Expected capacity payment, €.
    pub expected: f64,
    /// aFRR: the energy price, €/MWh (aFRR⁻: what the provider pays per MWh taken).
    #[serde(with = "rust_decimal::serde::str_option")]
    pub energy: Option<Decimal>,
}

/// The balancing proposal of a pool.
#[derive(Debug, Clone, PartialEq)]
pub struct Proposal {
    /// The bids, by block and product.
    pub bids: Vec<Bid>,
    /// MW held per block and product (the bids' volumes; 0 where there is none).
    pub held: Vec<[f64; 3]>,
    /// The opportunity cost per block and product, €/MW.
    pub cost: Vec<[f64; 3]>,
    /// The energy schedule that keeps the reserve.
    pub schedule: Schedule,
}

impl Proposal {
    /// The expected capacity payment of all bids, €.
    #[must_use]
    pub fn expected(&self) -> f64 {
        self.bids.iter().map(|b| b.expected).sum()
    }
}

/// The pay-as-bid price that maximises (price − `cost`) × share of `past` clearing prices at or
/// above it — the empirical expected-profit maximum, never below the cost; ties go to the lower
/// price, which wins more often.
#[must_use]
pub fn pay_as_bid(cost: f64, past: &[f64]) -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "a few dozen days")]
    let share = |x: f64| {
        if past.is_empty() {
            0.0
        } else {
            past.iter().filter(|p| **p >= x - 1e-9).count() as f64 / past.len() as f64
        }
    };
    let mut best = (0.0, cost);
    for x in past.iter().copied().filter(|p| *p >= cost) {
        let profit = (x - cost) * share(x);
        if profit > best.0 + 1e-9 || ((profit - best.0).abs() <= 1e-9 && x < best.1) {
            best = (profit, x);
        }
    }
    best.1
}

/// The least expected margin, €/MW for the block, for a reserve to be chosen.
const MARGIN: f64 = 0.5;

fn price_of(value: f64, step: Granularity) -> Result<Decimal, PlanError> {
    quantize(value, step)
        .map(|q| q.value)
        .map_err(|e| PlanError::Limits(e.to_string()))
}

/// The balancing proposal of `storage`: reserve per `block` (one per unit) chosen against the
/// expected capacity prices, whole MW, held, priced from its opportunity cost (031).
///
/// # Errors
/// [`PlanError`] when a problem has no checked solution or a number cannot be quantised.
#[expect(
    clippy::too_many_arguments,
    reason = "the plan's inputs plus the tender's"
)]
pub fn propose(
    storage: &Storage,
    scenarios: &[Vec<f64>],
    hours: f64,
    risk: Risk,
    block: &[usize],
    offer: &Offer,
    capacity: &Capacity,
    tender: &Tender,
) -> Result<Proposal, PlanError> {
    let blocks = block.last().map_or(0, |b| b + 1);
    // A reserve worth no more than its margin is not chosen: without it, an optimiser indifferent
    // between some reserve and none may return either.
    let value: Vec<[f64; 3]> = (0..blocks)
        .map(|b| [0, 1, 2].map(|k| capacity.mean(b, k) - MARGIN))
        .collect();
    let chosen = solve_with(
        storage,
        scenarios,
        hours,
        risk.beta(),
        Some(&Reserve {
            block: block.to_vec(),
            endurance_h: offer.endurance_h,
            kind: ReserveKind::Choose {
                value,
                cap: offer.cap,
                direction: offer.direction,
            },
        }),
    )?;
    // Whole MW, rounded toward zero: never more than the optimiser found room for.
    let mut held: Vec<[f64; 3]> = chosen
        .reserve
        .iter()
        .map(|r| {
            r.map(|mw| {
                quantize(mw, tender.volume)
                    .ok()
                    .and_then(|q| q.value.to_f64())
                    .unwrap_or(0.0)
                    .max(0.0)
            })
        })
        .collect();
    let hold = |held: &[[f64; 3]]| {
        solve_with(
            storage,
            scenarios,
            hours,
            risk.beta(),
            Some(&Reserve {
                block: block.to_vec(),
                endurance_h: offer.endurance_h,
                kind: ReserveKind::Hold(held.to_vec()),
            }),
        )
    };
    let mut solved = hold(&held)?;
    // A reserve whose cost no past clearing price reached would never be awarded: drop it and hold
    // the rest again, so the schedule does not keep room for it.
    let hopeless: Vec<(usize, usize)> = held
        .iter()
        .enumerate()
        .flat_map(|(b, h)| (0..3).map(move |k| (b, k, h[k])))
        .filter(|(b, k, mw)| {
            *mw > 0.0 && capacity.share(*b, *k, solved.cost[*b][*k].max(0.0) + 1e-6) <= 0.0
        })
        .map(|(b, k, _)| (b, k))
        .collect();
    if !hopeless.is_empty() {
        for (b, k) in hopeless {
            held[b][k] = 0.0;
        }
        solved = hold(&held)?;
    }
    let (eta_c, eta_d) = (storage.eta_charge(), storage.eta_discharge());
    let mut bids = Vec::new();
    for (b, h) in held.iter().enumerate() {
        let water: Vec<f64> = block
            .iter()
            .zip(&solved.schedule.water_value)
            .filter(|(k, _)| **k == b)
            .map(|(_, w)| *w)
            .collect();
        for k in [FCR, AFRR_POS, AFRR_NEG] {
            if h[k] < 0.5 {
                continue;
            }
            let cost = solved.cost[b][k].max(0.0);
            let target = match tender.pricing[k] {
                Pricing::PayAsCleared => cost,
                Pricing::PayAsBid => {
                    pay_as_bid(cost, capacity.history.get(b).map_or(&[][..], |v| &v[k]))
                }
            };
            let price = price_of(target, tender.price)?;
            let p = price.to_f64().unwrap_or(target);
            let share = capacity.share(b, k, p);
            let expected = h[k]
                * match tender.pricing[k] {
                    Pricing::PayAsCleared => capacity.cleared(b, k, p),
                    Pricing::PayAsBid => p * share,
                };
            let energy = match k {
                AFRR_POS => Some(
                    water.iter().copied().fold(f64::MIN, f64::max) / eta_d + storage.cycle_cost,
                ),
                AFRR_NEG => Some(water.iter().copied().fold(f64::MAX, f64::min) * eta_c),
                _ => None,
            }
            .map(|e| price_of(e.clamp(tender.energy.0, tender.energy.1), tender.price))
            .transpose()?;
            bids.push(Bid {
                block: b,
                product: k,
                mw: price_of(h[k], tender.volume)?,
                price,
                cost,
                share,
                expected,
                energy,
            });
        }
    }
    Ok(Proposal {
        bids,
        held,
        cost: solved.cost,
        schedule: solved.schedule,
    })
}

#[cfg(test)]
mod tests {
    use super::pay_as_bid;

    /// 031 R2: (x − 15) × share: 20 → 3.75, 30 → 7.5, 40 → 6.25.
    #[test]
    fn pay_as_bid_maximises_the_expected_margin() {
        assert!((pay_as_bid(15.0, &[10.0, 20.0, 30.0, 40.0]) - 30.0).abs() < 1e-9);
        assert!((pay_as_bid(50.0, &[10.0, 20.0]) - 50.0).abs() < 1e-9);
        assert!((pay_as_bid(5.0, &[]) - 5.0).abs() < 1e-9);
    }
}
