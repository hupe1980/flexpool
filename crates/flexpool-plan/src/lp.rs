//! The storage linear programme: expected revenue and CVaR, solved by Clarabel.

use clarabel::algebra::CscMatrix;
use clarabel::solver::{
    DefaultSettingsBuilder, DefaultSolver, IPSolver, NonnegativeConeT, SolverStatus,
    SupportedConeT, ZeroConeT,
};

use crate::PlanError;

/// The CVaR tail: the worst 10 % of scenarios.
pub const CVAR_ALPHA: f64 = 0.1;
/// State of charge window as shares of usable energy.
pub const SOC_MIN: f64 = 0.1;
/// Upper end of the window.
pub const SOC_MAX: f64 = 0.9;
/// Start (and minimum end) state of charge as a share of usable energy.
pub const SOC_START: f64 = 0.5;
/// Interior-point iteration bound: deterministic, unlike a time limit.
const MAX_ITER: u32 = 200;

/// One pool's batteries as one storage.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Storage {
    /// Rated power, MW (charge plus discharge never exceed it).
    pub power_mw: f64,
    /// Usable energy, MWh.
    pub energy_mwh: f64,
    /// Round-trip efficiency in (0, 1].
    pub round_trip: f64,
    /// Cost per MWh discharged, €/MWh.
    pub cycle_cost: f64,
}

impl Storage {
    /// Charge efficiency (√ round trip).
    #[must_use]
    pub fn eta_charge(&self) -> f64 {
        self.round_trip.sqrt()
    }

    /// Discharge efficiency (√ round trip).
    #[must_use]
    pub fn eta_discharge(&self) -> f64 {
        self.round_trip.sqrt()
    }

    /// The energy the plan starts with, MWh.
    #[must_use]
    pub fn start_mwh(&self) -> f64 {
        SOC_START * self.energy_mwh
    }
}

/// A solved schedule.
#[derive(Debug, Clone, PartialEq)]
pub struct Schedule {
    /// Charge per interval, MW.
    pub charge: Vec<f64>,
    /// Discharge per interval, MW.
    pub discharge: Vec<f64>,
    /// Energy at the end of each interval, MWh.
    pub soc: Vec<f64>,
    /// The value of one more MWh stored at the end of each interval, €/MWh (the energy-balance duals).
    pub water_value: Vec<f64>,
}

impl Schedule {
    /// Revenue of the schedule at `prices`, € (cycle cost included).
    #[must_use]
    pub fn revenue(&self, prices: &[f64], storage: &Storage, hours: f64) -> f64 {
        prices
            .iter()
            .zip(self.charge.iter().zip(&self.discharge))
            .map(|(p, (c, d))| ((p - storage.cycle_cost) * d - p * c) * hours)
            .sum()
    }
}

/// The balancing products, in this order wherever three values stand side by side.
pub const FCR: usize = 0;
/// Positive aFRR: the storage discharges more (or charges less) on activation.
pub const AFRR_POS: usize = 1;
/// Negative aFRR: the storage charges more (or discharges less) on activation.
pub const AFRR_NEG: usize = 2;

/// Balancing reserve over the units of a day (031): power kept free in both directions and the
/// energy to sustain it, per 4-hour block and product.
#[derive(Debug, Clone, PartialEq)]
pub struct Reserve {
    /// The block of each unit, starting at 0, never decreasing.
    pub block: Vec<usize>,
    /// Hours of full delivery kept in store per MW of each product.
    pub endurance_h: [f64; 3],
    /// Chosen or held.
    pub kind: ReserveKind,
}

/// Whether the reserve is chosen by the optimiser or held at given values.
#[derive(Debug, Clone, PartialEq)]
pub enum ReserveKind {
    /// Choose MW per block and product, each worth `value` €/MW for the block, at most `cap` MW per
    /// product and `direction` MW per direction (FCR + aFRR⁺, FCR + aFRR⁻).
    Choose {
        /// €/MW per block and product.
        value: Vec<[f64; 3]>,
        /// MW per product.
        cap: [f64; 3],
        /// MW per direction.
        direction: f64,
    },
    /// Hold these MW per block and product: a hard limit of the schedule.
    Hold(Vec<[f64; 3]>),
}

impl Reserve {
    /// The number of blocks.
    #[must_use]
    pub fn blocks(&self) -> usize {
        self.block.last().map_or(0, |b| b + 1)
    }

    /// The same reserve over the units from `first` on.
    #[must_use]
    pub fn after(&self, first: usize) -> Self {
        let skip = self.block.get(first).copied().unwrap_or(0);
        let tail = |v: &[[f64; 3]]| v.get(skip..).unwrap_or_default().to_vec();
        Self {
            block: self.block.iter().skip(first).map(|b| b - skip).collect(),
            endurance_h: self.endurance_h,
            kind: match &self.kind {
                ReserveKind::Hold(held) => ReserveKind::Hold(tail(held)),
                ReserveKind::Choose {
                    value,
                    cap,
                    direction,
                } => ReserveKind::Choose {
                    value: tail(value),
                    cap: *cap,
                    direction: *direction,
                },
            },
        }
    }
}

/// A solved schedule with its reserve.
#[derive(Debug, Clone, PartialEq)]
pub struct Solved {
    /// The schedule.
    pub schedule: Schedule,
    /// MW per block and product (empty without a reserve).
    pub reserve: Vec<[f64; 3]>,
    /// What one more MW held costs the objective per block and product, €/MW (held reserve only):
    /// the opportunity cost of the reserve, from the duals.
    pub cost: Vec<[f64; 3]>,
}

/// Solves max (1 − β)·E(R) + β·CVaR₀.₁(R) over `scenarios` (each one price per interval of
/// `hours`).
///
/// # Errors
/// [`PlanError::Solver`] if the solver does not report a solution; [`PlanError::Limits`] if the
/// solution leaves a limit by more than the tolerance.
pub fn solve(
    storage: &Storage,
    scenarios: &[Vec<f64>],
    hours: f64,
    beta: f64,
) -> Result<Schedule, PlanError> {
    solve_with(storage, scenarios, hours, beta, None).map(|s| s.schedule)
}

/// [`solve`] with a balancing reserve: chosen at its value (added to the objective) or held. A held
/// reserve keeps, in every unit of its block, discharge − charge + FCR + aFRR⁺ ≤ power and
/// charge − discharge + FCR + aFRR⁻ ≤ power, and the state of charge from the start to the end of
/// the block at least the upward and at most the downward endurance energy away from the window.
///
/// # Errors
/// As [`solve`]; [`PlanError::Limits`] if the reserve's blocks do not match the units.
pub fn solve_with(
    storage: &Storage,
    scenarios: &[Vec<f64>],
    hours: f64,
    beta: f64,
    reserve: Option<&Reserve>,
) -> Result<Solved, PlanError> {
    solve_from(
        storage,
        storage.start_mwh(),
        scenarios,
        hours,
        beta,
        reserve,
    )
}

/// [`solve_with`] from `start` MWh in store instead of the day's start: what is left of a day.
/// The day still ends at or above [`Storage::start_mwh`].
///
/// # Errors
/// As [`solve_with`].
#[expect(clippy::too_many_lines, reason = "one problem, built in one place")]
pub fn solve_from(
    storage: &Storage,
    start: f64,
    scenarios: &[Vec<f64>],
    hours: f64,
    beta: f64,
    reserve: Option<&Reserve>,
) -> Result<Solved, PlanError> {
    let t_len = scenarios.first().map_or(0, Vec::len);
    let s_len = scenarios.len();
    if t_len == 0 || s_len == 0 {
        return Err(PlanError::Solver("no scenarios".to_owned()));
    }
    let mut start = start;
    if let Some(r) = reserve {
        let held = match &r.kind {
            ReserveKind::Hold(h) => Some(h.len()),
            ReserveKind::Choose { value, .. } => Some(value.len()),
        };
        if r.block.len() != t_len
            || r.block.windows(2).any(|w| w[1] < w[0] || w[1] > w[0] + 1)
            || r.block.first().is_some_and(|b| *b != 0)
            || held != Some(r.blocks())
        {
            return Err(PlanError::Limits(
                "the reserve's blocks do not match the units".to_owned(),
            ));
        }
        // What is left of a day starts where the day stands. Say so where that cannot carry the
        // reserve, rather than report a problem without a solution.
        if let ReserveKind::Hold(held) = &r.kind {
            let (low, high) = window(storage, r.endurance_h, &held[0]);
            let slack = 1e-3 * storage.energy_mwh.max(1.0);
            if start < low - slack || start > high + slack {
                return Err(PlanError::Limits(format!(
                    "{start:.1} MWh in store cannot carry the reserve held: it needs {low:.1} to \
                     {high:.1} MWh"
                )));
            }
            // Within the slack, left by orders rounded to the market's step, it counts as on the
            // edge: the programme's own rows have none.
            start = start.max(low).min(high);
        }
    }
    let risky = beta > 0.0;
    // Variables: c_t, d_t, e_t, then (risky) the net flow n_t = d_t − c_t, the day's discharge D,
    // η and z_s. The scenario rows read n_t and D only: half as dense as with c_t and d_t.
    let (c, d, e) = (0, t_len, 2 * t_len);
    let net = 3 * t_len;
    let total = net + t_len;
    let eta = total + 1;
    let z = eta + 1;
    let base = if risky { z + s_len } else { 3 * t_len };
    let nb = reserve.map_or(0, Reserve::blocks);
    let rv = |b: usize, k: usize| base + 3 * b + k;
    let n = base + 3 * nb;
    #[expect(clippy::cast_precision_loss, reason = "a few hundred scenarios")]
    let s_f = s_len as f64;
    let mean: Vec<f64> = (0..t_len)
        .map(|t| scenarios.iter().map(|s| s[t]).sum::<f64>() / s_f)
        .collect();
    let (eta_c, eta_d, cost) = (
        storage.eta_charge(),
        storage.eta_discharge(),
        storage.cycle_cost,
    );
    // Minimise the negative objective.
    let mut q = vec![0.0; n];
    for t in 0..t_len {
        q[c + t] = (1.0 - beta) * mean[t] * hours;
        q[d + t] = -(1.0 - beta) * (mean[t] - cost) * hours;
    }
    if risky {
        q[eta] = -beta;
        for s in 0..s_len {
            q[z + s] = beta / (CVAR_ALPHA * s_f);
        }
    }
    // A reserve's capacity payment is the same in every scenario: it shifts the mean and the CVaR
    // alike, so it enters the objective once, with full weight.
    if let Some(Reserve {
        kind: ReserveKind::Choose { value, .. },
        ..
    }) = reserve
    {
        for (b, v) in value.iter().enumerate() {
            for k in 0..3 {
                q[rv(b, k)] = -v[k];
            }
        }
    }
    let (mut rows, mut cols, mut vals, mut b) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut row = 0;
    let mut put = |r: usize, col: usize, v: f64| {
        rows.push(r);
        cols.push(col);
        vals.push(v);
    };
    // Energy balance (zero cone): e_t − e_{t−1} − η_c·Δ·c_t + Δ/η_d·d_t = (e_0 for t = 0).
    for t in 0..t_len {
        put(row, e + t, 1.0);
        if t > 0 {
            put(row, e + t - 1, -1.0);
        }
        put(row, c + t, -eta_c * hours);
        put(row, d + t, hours / eta_d);
        b.push(if t == 0 { start } else { 0.0 });
        row += 1;
    }
    if risky {
        // n_t − d_t + c_t = 0 and D − Σ d_t = 0.
        for t in 0..t_len {
            put(row, net + t, 1.0);
            put(row, d + t, -1.0);
            put(row, c + t, 1.0);
            b.push(0.0);
            row += 1;
        }
        put(row, total, 1.0);
        for t in 0..t_len {
            put(row, d + t, -1.0);
        }
        b.push(0.0);
        row += 1;
    }
    // A held reserve: r = R (zero cone), so each row's dual is what one more MW costs.
    let mut held_rows = Vec::new();
    if let Some(Reserve {
        kind: ReserveKind::Hold(held),
        ..
    }) = reserve
    {
        for (blk, h) in held.iter().enumerate() {
            for (k, mw) in h.iter().enumerate() {
                put(row, rv(blk, k), 1.0);
                b.push(*mw);
                held_rows.push(row);
                row += 1;
            }
        }
    }
    let balance_rows = row;
    // Inequalities (nonnegative cone, Ax ≤ b).
    for t in 0..t_len {
        put(row, c + t, -1.0);
        b.push(0.0);
        put(row + 1, d + t, -1.0);
        b.push(0.0);
        put(row + 2, c + t, 1.0);
        put(row + 2, d + t, 1.0);
        b.push(storage.power_mw);
        put(row + 3, e + t, 1.0);
        b.push(SOC_MAX * storage.energy_mwh);
        put(row + 4, e + t, -1.0);
        b.push(-SOC_MIN * storage.energy_mwh);
        row += 5;
    }
    put(row, e + t_len - 1, -1.0);
    b.push(-storage.start_mwh());
    row += 1;
    if let Some(r) = reserve {
        let p_max = storage.power_mw;
        let (lo, hi) = (SOC_MIN * storage.energy_mwh, SOC_MAX * storage.energy_mwh);
        let [tf, tp, tn] = r.endurance_h;
        // Energy kept for upward delivery, drawn through the discharge efficiency, and room kept
        // for downward delivery, filled through the charge efficiency.
        let (up_f, up_p) = (tf / eta_d, tp / eta_d);
        let (dn_f, dn_n) = (tf * eta_c, tn * eta_c);
        for t in 0..t_len {
            let blk = r.block[t];
            let (f, pos, neg) = (rv(blk, FCR), rv(blk, AFRR_POS), rv(blk, AFRR_NEG));
            // Power: d − c + FCR + aFRR⁺ ≤ P and c − d + FCR + aFRR⁻ ≤ P.
            put(row, d + t, 1.0);
            put(row, c + t, -1.0);
            put(row, f, 1.0);
            put(row, pos, 1.0);
            b.push(p_max);
            put(row + 1, c + t, 1.0);
            put(row + 1, d + t, -1.0);
            put(row + 1, f, 1.0);
            put(row + 1, neg, 1.0);
            b.push(p_max);
            // Energy at the end of the unit: e ≥ lo + up, e ≤ hi − down.
            put(row + 2, e + t, -1.0);
            put(row + 2, f, up_f);
            put(row + 2, pos, up_p);
            b.push(-lo);
            put(row + 3, e + t, 1.0);
            put(row + 3, f, dn_f);
            put(row + 3, neg, dn_n);
            b.push(hi);
            row += 4;
            // And at the start of the block: the end of the unit before, or the start of the day.
            if t == 0 || r.block[t - 1] != blk {
                if t > 0 {
                    put(row, e + t - 1, -1.0);
                    b.push(-lo);
                    put(row + 1, e + t - 1, 1.0);
                    b.push(hi);
                } else {
                    b.push(start - lo);
                    b.push(hi - start);
                }
                put(row, f, up_f);
                put(row, pos, up_p);
                put(row + 1, f, dn_f);
                put(row + 1, neg, dn_n);
                row += 2;
            }
        }
        if let ReserveKind::Choose { cap, direction, .. } = &r.kind {
            for blk in 0..nb {
                for (k, mw) in cap.iter().enumerate() {
                    put(row, rv(blk, k), -1.0);
                    b.push(0.0);
                    put(row + 1, rv(blk, k), 1.0);
                    b.push(mw.max(0.0));
                    row += 2;
                }
                put(row, rv(blk, FCR), 1.0);
                put(row, rv(blk, AFRR_POS), 1.0);
                b.push(direction.max(0.0));
                put(row + 1, rv(blk, FCR), 1.0);
                put(row + 1, rv(blk, AFRR_NEG), 1.0);
                b.push(direction.max(0.0));
                row += 2;
            }
        }
    }
    if risky {
        // η − R_s − z_s ≤ 0 with R_s = Σ p·n_t·Δ − cost·Δ·D, and z_s ≥ 0.
        for (s, prices) in scenarios.iter().enumerate() {
            put(row, eta, 1.0);
            for (t, p) in prices.iter().enumerate() {
                put(row, net + t, -p * hours);
            }
            if cost != 0.0 {
                put(row, total, cost * hours);
            }
            put(row, z + s, -1.0);
            b.push(0.0);
            put(row + 1, z + s, -1.0);
            b.push(0.0);
            row += 2;
        }
    }
    let a = CscMatrix::new_from_triplets(row, n, rows, cols, vals);
    let p = CscMatrix::zeros((n, n));
    let cones: [SupportedConeT<f64>; 2] = [
        ZeroConeT(balance_rows),
        NonnegativeConeT(row - balance_rows),
    ];
    let settings = DefaultSettingsBuilder::default()
        .verbose(false)
        .max_iter(MAX_ITER)
        .build()
        .map_err(|e| PlanError::Solver(e.to_string()))?;
    let mut solver = DefaultSolver::new(&p, &q, &a, &b, &cones, settings)
        .map_err(|e| PlanError::Solver(format!("{e:?}")))?;
    solver.solve();
    let sol = &solver.solution;
    // AlmostSolved: reduced accuracy, still a solution; the limit checks below decide.
    if !matches!(
        sol.status,
        SolverStatus::Solved | SolverStatus::AlmostSolved
    ) {
        return Err(PlanError::Solver(format!("{:?}", sol.status)));
    }
    let tol = tolerance(storage);
    let schedule = rounded(
        storage,
        start,
        hours,
        &sol.x[c..c + t_len],
        &sol.x[d..d + t_len],
        sol.z[..t_len].to_vec(),
    )?;
    let held: Vec<[f64; 3]> = (0..nb)
        .map(|blk| match reserve.map(|r| &r.kind) {
            Some(ReserveKind::Hold(h)) => h[blk],
            _ => [0, 1, 2].map(|k| sol.x[rv(blk, k)].max(0.0)),
        })
        .collect();
    // ∂ objective / ∂ R of the held rows: the revenue one more MW of reserve gives up.
    let cost: Vec<[f64; 3]> = if held_rows.is_empty() {
        Vec::new()
    } else {
        held_rows
            .chunks(3)
            .map(|rows| [0, 1, 2].map(|k| -sol.z[rows[k]]))
            .collect()
    };
    if let Some(r) = reserve {
        check_reserve(storage, start, &schedule, r, &held, tol)?;
    }
    Ok(Solved {
        schedule,
        reserve: held,
        cost,
    })
}

/// How far an interior-point solution may sit outside a bound, MW or MWh.
fn tolerance(storage: &Storage) -> f64 {
    1e-5 * (1.0 + storage.power_mw.max(storage.energy_mwh))
}

/// Flows below this are the solver's noise, not a plan, MW.
fn noise(storage: &Storage) -> f64 {
    1e-4 * storage.power_mw
}

/// How far the state of charge can move when every flow below [`noise`] is dropped, MWh.
#[expect(clippy::cast_precision_loss, reason = "about a hundred units")]
fn drift(storage: &Storage, hours: f64, units: usize) -> f64 {
    noise(storage) * hours / storage.eta_discharge() * units as f64
}

/// The solver's flows as a schedule: noise dropped, each flow within the power, and the state of
/// charge exactly the one the flows give. Dropping noise can push a flow past the energy window by a
/// hair; that flow is then shortened to end on it. A violation larger than solver tolerance and
/// dropped noise explain is refused.
fn rounded(
    storage: &Storage,
    start: f64,
    hours: f64,
    charge: &[f64],
    discharge: &[f64],
    water_value: Vec<f64>,
) -> Result<Schedule, PlanError> {
    let (power, tol) = (storage.power_mw, tolerance(storage));
    let outside = |what: &str, v: f64, lo: f64, hi: f64| {
        PlanError::Limits(format!("{what} = {v} outside [{lo}, {hi}]"))
    };
    let flow = |v: f64, what: &str| {
        if (-tol..=power + tol).contains(&v) {
            Ok(if v < noise(storage) {
                0.0
            } else {
                v.min(power)
            })
        } else {
            Err(outside(what, v, 0.0, power))
        }
    };
    let units = charge.len();
    let (lo, hi) = (SOC_MIN * storage.energy_mwh, SOC_MAX * storage.energy_mwh);
    #[expect(clippy::cast_precision_loss, reason = "about a hundred units")]
    let slack = drift(storage, hours, units) + tol * hours * units as f64;
    // Energy stored per MW charged, and drawn per MW discharged, in one unit.
    let (stored, drawn) = (
        storage.eta_charge() * hours,
        hours / storage.eta_discharge(),
    );
    let mut schedule = Schedule {
        charge: Vec::with_capacity(units),
        discharge: Vec::with_capacity(units),
        soc: Vec::with_capacity(units),
        water_value,
    };
    let mut level = start;
    for (c, d) in charge.iter().zip(discharge) {
        let (mut c, mut d) = (flow(*c, "charge")?, flow(*d, "discharge")?);
        if c + d > power + tol {
            return Err(PlanError::Limits(format!(
                "charge + discharge = {} above {power}",
                c + d
            )));
        }
        let next = level + stored * c - drawn * d;
        if !(lo - slack..=hi + slack).contains(&next) {
            return Err(outside("state of charge", next, lo, hi));
        }
        if next > hi {
            c = (c - (next - hi) / stored).max(0.0);
        } else if next < lo {
            d = (d - (lo - next) / drawn).max(0.0);
        }
        level = (level + stored * c - drawn * d).clamp(lo, hi);
        schedule.charge.push(c);
        schedule.discharge.push(d);
        schedule.soc.push(level);
    }
    Ok(schedule)
}

/// The energy in store that can deliver `held` MW per product for its endurance, MWh: (low, high).
fn window(storage: &Storage, endurance_h: [f64; 3], held: &[f64; 3]) -> (f64, f64) {
    let [tf, tp, tn] = endurance_h;
    let up = (tf * held[FCR] + tp * held[AFRR_POS]) / storage.eta_discharge();
    let down = (tf * held[FCR] + tn * held[AFRR_NEG]) * storage.eta_charge();
    (
        SOC_MIN * storage.energy_mwh + up,
        SOC_MAX * storage.energy_mwh - down,
    )
}

/// Whether `schedule`, from `start` MWh in store, keeps `held` (MW per block and product) as
/// [`solve_with`] promises — the check every schedule passes before it is used: no plan leaves the
/// solver unchecked.
fn check_reserve(
    storage: &Storage,
    start: f64,
    schedule: &Schedule,
    reserve: &Reserve,
    held: &[[f64; 3]],
    tol: f64,
) -> Result<(), PlanError> {
    // Dropping the solver's noise moves the state of charge by at most about this much.
    let e_tol =
        tol + 1e-3 * storage.energy_mwh.max(1.0) + drift(storage, 0.25, schedule.charge.len());
    let mut before = start;
    for t in 0..schedule.charge.len() {
        let Some(h) = reserve.block.get(t).and_then(|b| held.get(*b)) else {
            return Err(PlanError::Limits(
                "the reserve has no block for a unit".into(),
            ));
        };
        let net = schedule.discharge[t] - schedule.charge[t];
        let (low, high) = window(storage, reserve.endurance_h, h);
        let first = t == 0 || reserve.block[t - 1] != reserve.block[t];
        let ends = if first {
            vec![before, schedule.soc[t]]
        } else {
            vec![schedule.soc[t]]
        };
        if net + h[FCR] + h[AFRR_POS] > storage.power_mw + tol
            || -net + h[FCR] + h[AFRR_NEG] > storage.power_mw + tol
            || ends.iter().any(|e| *e < low - e_tol || *e > high + e_tol)
        {
            return Err(PlanError::Limits(format!(
                "unit {t} does not keep the reserve {h:?}"
            )));
        }
        before = schedule.soc[t];
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const POOL: Storage = Storage {
        power_mw: 30.0,
        energy_mwh: 60.0,
        round_trip: 0.88,
        cycle_cost: 0.0,
    };

    /// Found on real prices (DE-LU, 2026-05-08): flows too small to keep add up over a day, and
    /// without them a flow that ended exactly on the energy window ends a hair past it. The plan
    /// stands, with that flow a hair shorter.
    #[test]
    fn dropped_noise_never_costs_the_plan() {
        // 90 units of a charge below the noise floor, then 2 units down to the bottom.
        let hair = 0.9 * noise(&POOL);
        let mut charge = vec![hair; 90];
        let mut discharge = vec![0.0; 90];
        let held = POOL.start_mwh() + 90.0 * hair * POOL.eta_charge() * 0.25;
        let down = (held - SOC_MIN * POOL.energy_mwh) * POOL.eta_discharge() / 0.25;
        for share in [0.25; 4] {
            charge.push(0.0);
            discharge.push(share * down);
        }
        let s = rounded(
            &POOL,
            POOL.start_mwh(),
            0.25,
            &charge,
            &discharge,
            Vec::new(),
        )
        .expect("a plan");
        let mut level = POOL.start_mwh();
        for ((c, d), soc) in s.charge.iter().zip(&s.discharge).zip(&s.soc) {
            level += 0.25 * (POOL.eta_charge() * c - d / POOL.eta_discharge());
            assert!((level - soc).abs() < 1e-9, "the flows give the level");
            assert!((6.0 - 1e-9..=54.0 + 1e-9).contains(&level), "{level}");
        }
        assert!((level - 6.0).abs() < 1e-9 && s.charge.iter().all(|c| *c == 0.0));
        // Half a MWh past the window is no rounding: refused.
        discharge[93] += 2.0;
        assert!(matches!(
            rounded(
                &POOL,
                POOL.start_mwh(),
                0.25,
                &charge,
                &discharge,
                Vec::new()
            ),
            Err(PlanError::Limits(_))
        ));
    }
}
