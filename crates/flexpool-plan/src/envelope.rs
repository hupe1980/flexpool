//! What a pool's batteries can deliver together (048).
//!
//! The day-ahead plan treats a pool as one battery: the sum of its members' power and energy. That
//! sum is an outer approximation. A member that holds little energy for its power empties
//! before the others, so a schedule the summed battery can follow may have no split its members
//! can. [`Members::follow`] checks one: the smallest deviation from the schedule any split leaves,
//! per interval, as one linear programme over the members. Identical batteries are grouped, since
//! `n` equal batteries can do exactly what one of them can, times `n`.
//!
//! [`Members::sustained`] answers the bidder's question exactly: the largest constant block the
//! members can deliver over a window. [`Members::inner`] builds the inner approximation of
//! Zhai, Du and Chen (arXiv 2610.30428): the convex hull of support points, one per random
//! direction, each the sum of the members' own optima, so every point has a split by
//! construction. It is kept to compare against: in 24 to 96 dimensions it reaches none of a block
//! the members can deliver.
//!
//! [`Members::shared`] is what the plan plans on: the battery of the pool's own hours that every
//! member can carry its share of, so a schedule of it always has a split.
//!
//! Every battery follows the plan's model: usable energy between 10 % and 90 %, half full at the
//! start, √(round trip) each way, charge plus discharge at most the rated power.

use std::collections::BTreeMap;

use crate::PlanError;
use crate::linprog::{Lp, Row};
use crate::lp::{SOC_MAX, SOC_MIN, SOC_START};

/// One battery of a pool.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Member {
    /// Rated power, MW.
    pub power_mw: f64,
    /// Usable energy, MWh.
    pub energy_mwh: f64,
}

/// A pool's batteries, identical ones grouped.
#[derive(Debug, Clone, PartialEq)]
pub struct Members {
    /// Each kind of battery and how many the pool holds.
    kinds: Vec<(Member, f64)>,
    round_trip: f64,
}

/// How closely the members can follow a schedule.
#[derive(Debug, Clone, PartialEq)]
pub struct Follow {
    /// What no split can deliver, per interval, MW (0 where the members follow).
    pub short_mw: Vec<f64>,
}

/// Below this, a shortfall is the solver's noise: 1 kW.
pub const FOLLOW_TOLERANCE_MW: f64 = 0.001;

impl Follow {
    /// The largest shortfall, MW.
    #[must_use]
    pub fn worst_mw(&self) -> f64 {
        self.short_mw.iter().copied().fold(0.0, f64::max)
    }

    /// The first interval the members cannot follow, from 0.
    #[must_use]
    pub fn first_short(&self) -> Option<usize> {
        self.first_over(FOLLOW_TOLERANCE_MW)
    }

    /// The first interval the members miss by more than `mw`, from 0.
    #[must_use]
    pub fn first_over(&self, mw: f64) -> Option<usize> {
        self.short_mw.iter().position(|s| *s > mw)
    }

    /// Whether the members follow the schedule in every interval.
    #[must_use]
    pub fn follows(&self) -> bool {
        self.first_short().is_none()
    }
}

/// Columns of one kind of battery in a programme: charge, discharge and level per interval.
struct Cols {
    charge: usize,
    discharge: usize,
    level: usize,
}

impl Members {
    /// The batteries of a pool with the plan's round-trip efficiency in (0, 1].
    ///
    /// # Errors
    /// [`PlanError::Limits`] for a non-finite or non-positive power or energy, or a round trip
    /// outside (0, 1].
    pub fn new(members: &[Member], round_trip: f64) -> Result<Self, PlanError> {
        if !(round_trip > 0.0 && round_trip <= 1.0) {
            return Err(PlanError::Limits(format!(
                "round trip {round_trip} outside (0, 1]"
            )));
        }
        let mut kinds: BTreeMap<(u64, u64), (Member, f64)> = BTreeMap::new();
        for m in members {
            let ok = |v: f64| v.is_finite() && v > 0.0;
            if !ok(m.power_mw) || !ok(m.energy_mwh) {
                return Err(PlanError::Limits(format!(
                    "a battery of {} MW and {} MWh",
                    m.power_mw, m.energy_mwh
                )));
            }
            kinds
                .entry((m.power_mw.to_bits(), m.energy_mwh.to_bits()))
                .or_insert((*m, 0.0))
                .1 += 1.0;
        }
        Ok(Self {
            kinds: kinds.into_values().collect(),
            round_trip,
        })
    }

    /// The members as the plan sees them: one battery of their summed power and energy.
    #[must_use]
    pub fn summed(&self) -> Self {
        let (p, e) = self.kinds.iter().fold((0.0, 0.0), |(p, e), (m, n)| {
            (p + n * m.power_mw, e + n * m.energy_mwh)
        });
        Self {
            kinds: if p > 0.0 {
                vec![(
                    Member {
                        power_mw: p,
                        energy_mwh: e,
                    },
                    1.0,
                )]
            } else {
                Vec::new()
            },
            round_trip: self.round_trip,
        }
    }

    /// The summed power and energy, as one battery.
    #[must_use]
    pub fn total(&self) -> Member {
        let (power_mw, energy_mwh) = self.kinds.iter().fold((0.0, 0.0), |(p, e), (m, n)| {
            (p + n * m.power_mw, e + n * m.energy_mwh)
        });
        Member {
            power_mw,
            energy_mwh,
        }
    }

    /// The largest battery of the pool's own hours (summed energy over summed power) whose every
    /// schedule the members can follow: each carries a share in proportion to `min(P, E / r)`.
    /// A member's share never exceeds its power, and its share of the energy swing never exceeds
    /// its own, so the split is a proof (a homothetic inner approximation). `None` without members.
    #[must_use]
    pub fn shared(&self) -> Option<Member> {
        let total = self.total();
        if total.power_mw <= 0.0 {
            return None;
        }
        let r = total.energy_mwh / total.power_mw;
        let power_mw: f64 = self
            .kinds
            .iter()
            .map(|(m, n)| n * m.power_mw.min(m.energy_mwh / r))
            .sum();
        Some(Member {
            power_mw,
            energy_mwh: power_mw * r,
        })
    }

    /// How many kinds of battery the pool holds.
    #[must_use]
    pub fn kinds(&self) -> usize {
        self.kinds.len()
    }

    /// The pool's net power per interval of `x`: discharge minus charge, MW.
    fn net(&self, cols: &[Cols], t: usize, row: Row, sign: f64) -> Row {
        let mut row = row;
        for ((_, n), c) in self.kinds.iter().zip(cols) {
            row = row
                .with(c.discharge + t, sign * n)
                .with(c.charge + t, -sign * n);
        }
        row
    }

    /// Adds every kind's columns and constraints for `len` intervals of `hours`, from `first`.
    fn add(&self, lp: &mut Lp, first: usize, len: usize, hours: f64) -> Vec<Cols> {
        let eta = self.round_trip.sqrt();
        let mut cols = Vec::with_capacity(self.kinds.len());
        let mut at = first;
        for (m, _) in &self.kinds {
            let c = Cols {
                charge: at,
                discharge: at + len,
                level: at + 2 * len,
            };
            at += 3 * len;
            let (lo, hi) = (SOC_MIN * m.energy_mwh, SOC_MAX * m.energy_mwh);
            for t in 0..len {
                lp.bound(c.charge + t, 0.0, m.power_mw);
                lp.bound(c.discharge + t, 0.0, m.power_mw);
                lp.bound(c.level + t, lo, hi);
                lp.le(
                    Row::new()
                        .with(c.charge + t, 1.0)
                        .with(c.discharge + t, 1.0),
                    m.power_mw,
                );
                // level_t − level_{t−1} − h·η·charge + h·discharge/η = 0
                let mut row = Row::new()
                    .with(c.level + t, 1.0)
                    .with(c.charge + t, -hours * eta)
                    .with(c.discharge + t, hours / eta);
                let start = if t == 0 {
                    SOC_START * m.energy_mwh
                } else {
                    row = row.with(c.level + t - 1, -1.0);
                    0.0
                };
                lp.eq(row, start);
            }
            cols.push(c);
        }
        cols
    }

    fn columns(&self, len: usize) -> usize {
        3 * len * self.kinds.len()
    }

    /// The smallest deviation from `net_mw` (discharge minus charge per interval of `hours`) any
    /// split among the members leaves.
    ///
    /// # Errors
    /// [`PlanError::Limits`] for a non-finite schedule or `hours`; [`PlanError::Solver`] when the
    /// programme fails.
    pub fn follow(&self, net_mw: &[f64], hours: f64) -> Result<Follow, PlanError> {
        if !(hours.is_finite() && hours > 0.0) || net_mw.iter().any(|v| !v.is_finite()) {
            return Err(PlanError::Limits("a schedule that is not finite".into()));
        }
        let len = net_mw.len();
        let base = self.columns(len);
        // Slack above and below the schedule, per interval: what the split misses.
        let mut q = vec![0.0; base + 2 * len];
        for v in &mut q[base..] {
            *v = 1.0;
        }
        let mut lp = Lp::new(q);
        let cols = self.add(&mut lp, 0, len, hours);
        for (t, &want) in net_mw.iter().enumerate() {
            let (over, under) = (base + t, base + len + t);
            lp.bound(over, 0.0, f64::INFINITY);
            lp.bound(under, 0.0, f64::INFINITY);
            let row = self.net(&cols, t, Row::new().with(over, 1.0).with(under, -1.0), 1.0);
            lp.eq(row, want);
        }
        let x = lp.solve()?.x;
        Ok(Follow {
            short_mw: (0..len)
                .map(|t| (x[base + t] + x[base + len + t]).max(0.0))
                .collect(),
        })
    }

    /// The largest constant power the members can deliver together over intervals
    /// `from..from + len` of a day of `total` intervals of `hours`, idle outside it: discharge
    /// (selling) when `discharge`, else charge. MW.
    ///
    /// # Errors
    /// [`PlanError::Limits`] for a window outside the day; [`PlanError::Solver`] when the programme
    /// fails.
    pub fn sustained(
        &self,
        from: usize,
        len: usize,
        total: usize,
        hours: f64,
        discharge: bool,
    ) -> Result<f64, PlanError> {
        if len == 0 || from + len > total {
            return Err(PlanError::Limits(format!(
                "window {from}+{len} outside {total} intervals"
            )));
        }
        let base = self.columns(total);
        let mut q = vec![0.0; base + 1];
        q[base] = -1.0;
        let mut lp = Lp::new(q);
        lp.bound(base, 0.0, f64::INFINITY);
        let cols = self.add(&mut lp, 0, total, hours);
        let sign = if discharge { 1.0 } else { -1.0 };
        for t in 0..total {
            let inside = (from..from + len).contains(&t);
            let row = Row::new();
            let row = if inside { row.with(base, -1.0) } else { row };
            lp.eq(self.net(&cols, t, row, sign), 0.0);
        }
        Ok(lp.solve()?.x[base].max(0.0))
    }

    /// The inner approximation of arXiv 2610.30428 for a day of `total` intervals of `hours`: the
    /// support points of `directions` Gaussian directions drawn from `seed`.
    ///
    /// # Errors
    /// [`PlanError::Solver`] when a support programme fails.
    pub fn inner(
        &self,
        directions: usize,
        total: usize,
        hours: f64,
        seed: u64,
    ) -> Result<Hull, PlanError> {
        let mut rng = SplitMix(seed);
        let mut points = Vec::with_capacity(directions);
        for _ in 0..directions {
            let lambda: Vec<f64> = (0..total).map(|_| rng.gaussian()).collect();
            // The support point maximises λ·net; every kind solves its own part, summed.
            let base = self.columns(total);
            let mut q = vec![0.0; base];
            for ((_, n), k) in self.kinds.iter().zip(0..) {
                let at = 3 * total * k;
                for (t, l) in lambda.iter().enumerate() {
                    q[at + t] = l * n; // −(−λ·n) for charge
                    q[at + total + t] = -l * n;
                }
            }
            let mut lp = Lp::new(q);
            let cols = self.add(&mut lp, 0, total, hours);
            let x = lp.solve()?.x;
            points.push(
                (0..total)
                    .map(|t| {
                        self.kinds
                            .iter()
                            .zip(&cols)
                            .map(|((_, n), c)| n * (x[c.discharge + t] - x[c.charge + t]))
                            .sum()
                    })
                    .collect(),
            );
        }
        Ok(Hull { points })
    }
}

/// The convex hull of support points: every point in it has a split the members can follow.
#[derive(Debug, Clone, PartialEq)]
pub struct Hull {
    /// The support points, net MW per interval.
    pub points: Vec<Vec<f64>>,
}

impl Hull {
    /// [`Members::sustained`] inside the hull: the largest constant block over `from..from + len`
    /// that is a convex combination of the points, idle outside it.
    ///
    /// # Errors
    /// [`PlanError::Solver`] when the programme fails.
    pub fn sustained(&self, from: usize, len: usize, discharge: bool) -> Result<f64, PlanError> {
        let k = self.points.len();
        let Some(total) = self.points.first().map(Vec::len) else {
            return Ok(0.0);
        };
        let mut q = vec![0.0; k + 1];
        q[k] = -1.0;
        let mut lp = Lp::new(q);
        for j in 0..=k {
            lp.bound(j, 0.0, f64::INFINITY);
        }
        lp.eq((0..k).fold(Row::new(), |r, j| r.with(j, 1.0)), 1.0);
        let sign = if discharge { 1.0 } else { -1.0 };
        for t in 0..total {
            let mut row = self
                .points
                .iter()
                .enumerate()
                .fold(Row::new(), |r, (j, p)| r.with(j, sign * p[t]));
            if (from..from + len).contains(&t) {
                row = row.with(k, -1.0);
            }
            lp.eq(row, 0.0);
        }
        // Too few points to span the block: the hull holds no such block but zero, if that.
        match lp.solve() {
            Ok(s) => Ok(s.x[k].max(0.0)),
            Err(PlanError::Solver(_)) => Ok(0.0),
            Err(e) => Err(e),
        }
    }
}

/// A small deterministic generator: SplitMix64 and Box–Muller.
struct SplitMix(u64);

impl SplitMix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn uniform(&mut self) -> f64 {
        #[expect(clippy::cast_precision_loss, reason = "53 bits")]
        let u = (self.next() >> 11) as f64 / (1u64 << 53) as f64;
        u.max(f64::MIN_POSITIVE)
    }

    fn gaussian(&mut self) -> f64 {
        let (a, b) = (self.uniform(), self.uniform());
        (-2.0 * a.ln()).sqrt() * (std::f64::consts::TAU * b).cos()
    }
}

/// Each member's share of the shared battery ([`Members::shared`]), in order: `min(P, E / r)` over
/// its sum, with `r` the members' summed energy over their summed power. A schedule of the shared
/// battery split by these shares never asks a member for more than its power or its energy. All
/// zero without power.
#[must_use]
pub fn shares(members: &[Member]) -> Vec<f64> {
    let power: f64 = members.iter().map(|m| m.power_mw.max(0.0)).sum();
    let energy: f64 = members.iter().map(|m| m.energy_mwh.max(0.0)).sum();
    if power <= 0.0 {
        return vec![0.0; members.len()];
    }
    let r = energy / power;
    let counted: Vec<f64> = members
        .iter()
        .map(|m| {
            let p = m.power_mw.max(0.0);
            if r > 0.0 {
                p.min(m.energy_mwh.max(0.0) / r)
            } else {
                p
            }
        })
        .collect();
    let sum: f64 = counted.iter().sum();
    counted
        .into_iter()
        .map(|c| if sum > 0.0 { c / sum } else { 0.0 })
        .collect()
}

/// The batteries of `pool` in `portfolio`, as the plan sums them (every battery asset of the pool
/// with its rated power and usable energy).
#[must_use]
pub fn members_of(portfolio: &flexpool_portfolio::Portfolio, pool: &str) -> Vec<Member> {
    use rust_decimal::prelude::ToPrimitive;
    portfolio
        .assets()
        .filter(|a| {
            a.kind == flexpool_portfolio::AssetKind::Battery
                && portfolio.pool_of(a).is_some_and(|p| p.as_str() == pool)
        })
        .filter_map(|a| {
            Some(Member {
                power_mw: a.rated_kw.value().to_f64()? / 1000.0,
                energy_mwh: a.energy_kwh?.value().to_f64()? / 1000.0,
            })
        })
        .collect()
}
