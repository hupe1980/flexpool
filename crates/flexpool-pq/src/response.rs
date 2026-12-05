//! A group of batteries answering the programme, second by second, as the sandbox's batteries
//! would: each takes its share of the setpoint by rated power after a dead time, ramps towards it,
//! carries a little measurement noise, stops at its rated power and when its storage is empty or
//! full, and suffers the scenario's faults.

use flexpool_core::AssetId;
use flexpool_telemetry::sim::{Fault, FaultKind};

use crate::Phase;

/// A battery of the reserve group.
#[derive(Debug, Clone, PartialEq)]
pub struct Battery {
    /// The asset: it names faults and seeds the battery's behaviour, and never leaves the crate's
    /// results (a unit may be homes, G7).
    pub id: AssetId,
    /// The technical unit it belongs to: the level evidence is kept at.
    pub unit: String,
    /// Rated power, kW.
    pub rated_kw: f64,
    /// Usable energy, kWh.
    pub energy_kwh: f64,
    /// State of charge at the start, 0–1.
    pub soc: f64,
}

/// The seconds of a rehearsal.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Seconds {
    /// The first second, Unix seconds.
    pub start: i64,
    /// The setpoint per second, kW.
    pub setpoint_kw: Vec<f64>,
    /// The group's measured power per second, kW to the watt; missing values count as nothing.
    pub actual_kw: Vec<f64>,
    /// The technical units, in order of first appearance.
    pub units: Vec<String>,
    /// Measured power per unit and second, kW to the watt; `None` when none of its batteries
    /// reported.
    pub unit_kw: Vec<Vec<Option<f64>>>,
    /// Whether a battery stood at an empty or full storage in that second.
    pub storage_limited: Vec<bool>,
}

fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn hash(s: &str) -> u64 {
    s.bytes().fold(0xCBF2_9CE4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3)
    })
}

/// A uniform number in [0, 1) from a key.
fn unit(key: u64) -> f64 {
    (mix(key) >> 11) as f64 / (1u64 << 53) as f64
}

fn watts(kw: f64) -> f64 {
    (kw * 1000.0).round() / 1000.0
}

/// The group's answer to `phases`, per second. `round_trip` is the storage's round-trip efficiency
/// (0–1], split evenly between charge and discharge.
#[must_use]
pub fn respond(
    phases: &[Phase],
    batteries: &[Battery],
    faults: &[Fault],
    seed: u64,
    round_trip: f64,
) -> Seconds {
    let (Some(first), Some(last)) = (phases.first(), phases.last()) else {
        return Seconds::default();
    };
    let n = usize::try_from(last.end - first.start).unwrap_or_default();
    let total: f64 = batteries.iter().map(|b| b.rated_kw).sum();
    let eta = round_trip.clamp(0.01, 1.0).sqrt();
    let mut units: Vec<String> = Vec::new();
    for b in batteries {
        if !units.contains(&b.unit) {
            units.push(b.unit.clone());
        }
    }
    let setpoint: Vec<f64> = (0..n)
        .map(|i| {
            let t = first.start + i as i64;
            phases
                .iter()
                .find(|p| p.start <= t && t < p.end)
                .map_or(0.0, |p| p.setpoint_kw)
        })
        .collect();
    let mut out = Seconds {
        start: first.start,
        setpoint_kw: setpoint.clone(),
        actual_kw: vec![0.0; n],
        unit_kw: vec![vec![None; n]; units.len()],
        units,
        storage_limited: vec![false; n],
    };
    for b in batteries {
        let key = seed ^ hash(b.id.as_str());
        // Dead time 1–2 s, ramp time constant 1–4 s: a battery inverter on a fast controller.
        let dead = 1 + usize::from(unit(key ^ 1) >= 0.5);
        let alpha = 1.0 - (-1.0 / (1.0 + 3.0 * unit(key ^ 2))).exp();
        let share = if total > 0.0 { b.rated_kw / total } else { 0.0 };
        let mut energy = b.energy_kwh * b.soc.clamp(0.0, 1.0);
        let mut power = 0.0_f64;
        let mut frozen: Option<f64> = None;
        let u = out
            .units
            .iter()
            .position(|x| *x == b.unit)
            .unwrap_or_default();
        for i in 0..n {
            let t = first.start + i as i64;
            let fault = faults
                .iter()
                .find(|f| f.asset == b.id && f.from <= t && t < f.to)
                .map(|f| f.kind);
            let target = share * setpoint[i.saturating_sub(dead)] * f64::from(u8::from(i >= dead));
            power += (target - power) * alpha;
            let noise = b.rated_kw * 0.01 * (2.0 * unit(key ^ (i as u64).wrapping_mul(31)) - 1.0);
            let mut p = (power + noise).clamp(-b.rated_kw, b.rated_kw);
            if matches!(fault, Some(FaultKind::Tripped | FaultKind::Offline)) {
                p = 0.0;
                power = 0.0;
            }
            // The storage: discharge needs energy, charge needs room.
            let limited = (p > 0.0 && energy <= 0.0) || (p < 0.0 && energy >= b.energy_kwh);
            if limited {
                p = 0.0;
                out.storage_limited[i] = true;
            }
            energy = if p > 0.0 {
                (energy - p / 3600.0 / eta).max(0.0)
            } else {
                (energy - p / 3600.0 * eta).min(b.energy_kwh)
            };
            let measured = match fault {
                Some(FaultKind::Offline) => None,
                Some(FaultKind::Stuck) => Some(*frozen.get_or_insert(p)),
                _ => {
                    frozen = None;
                    Some(p)
                }
            };
            if let Some(m) = measured {
                let cell = &mut out.unit_kw[u][i];
                *cell = Some(cell.unwrap_or(0.0) + m);
                out.actual_kw[i] += m;
            }
        }
    }
    for v in &mut out.actual_kw {
        *v = watts(*v);
    }
    for col in &mut out.unit_kw {
        for v in col.iter_mut().flatten() {
            *v = watts(*v);
        }
    }
    out
}
