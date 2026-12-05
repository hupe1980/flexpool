//! The sandbox's batteries, one second at a time: each follows its setpoint after a dead time of
//! 1–2 s with a first-order ramp, carries ±0.2 % of its rated power as measurement noise (a meter of
//! accuracy class 0.2, counted against rated power rather than reading), stops at its rated power and
//! when its storage is empty or full, and suffers the scenario's faults. Everything follows from
//! the seed, so a run is replayable to the watt.

use std::collections::{BTreeMap, VecDeque};

use flexpool_telemetry::sim::{Fault, FaultKind};

use crate::controller::Measured;

/// Measurement noise as a share of rated power: accuracy class 0.2.
pub const METER_ACCURACY: f64 = 0.002;

/// A battery of the plant.
#[derive(Debug, Clone, PartialEq)]
pub struct SimBattery {
    /// The asset.
    pub id: String,
    /// Rated power, kW.
    pub rated_kw: f64,
    /// Usable energy, kWh.
    pub energy_kwh: f64,
    /// State of charge at the start, 0–1.
    pub soc: f64,
}

#[derive(Debug, Clone)]
struct State {
    b: SimBattery,
    key: u64,
    alpha: f64,
    queue: VecDeque<f64>,
    power: f64,
    energy: f64,
    frozen: Option<f64>,
}

/// The plant.
#[derive(Debug, Clone)]
pub struct Plant {
    batteries: Vec<State>,
    eta: f64,
}

pub(crate) fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

pub(crate) fn hash(s: &str) -> u64 {
    s.bytes().fold(0xCBF2_9CE4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3)
    })
}

/// A uniform number in [0, 1) from a key.
pub(crate) fn unit(key: u64) -> f64 {
    (mix(key) >> 11) as f64 / (1u64 << 53) as f64
}

impl Plant {
    /// A plant of `batteries`; `round_trip` is the storage's round-trip efficiency (0–1].
    #[must_use]
    pub fn new(batteries: Vec<SimBattery>, seed: u64, round_trip: f64) -> Self {
        Self {
            batteries: batteries
                .into_iter()
                .map(|b| {
                    let key = seed ^ hash(&b.id);
                    let dead = 1 + usize::from(unit(key ^ 1) >= 0.5);
                    State {
                        alpha: 1.0 - (-1.0 / (1.0 + 3.0 * unit(key ^ 2))).exp(),
                        queue: VecDeque::from(vec![0.0; dead]),
                        power: 0.0,
                        energy: b.energy_kwh * b.soc.clamp(0.0, 1.0),
                        frozen: None,
                        key,
                        b,
                    }
                })
                .collect(),
            eta: round_trip.clamp(0.01, 1.0).sqrt(),
        }
    }

    /// Takes this second's setpoints, kW; they act after each battery's dead time.
    pub fn command(&mut self, setpoints: &[(String, i64)]) {
        for s in &mut self.batteries {
            let kw = setpoints
                .iter()
                .find(|(id, _)| *id == s.b.id)
                .map_or(0.0, |(_, kw)| *kw as f64);
            s.queue.push_back(kw);
        }
    }

    /// Advances one second to `t` and measures.
    pub fn step(&mut self, t: i64, faults: &[Fault]) -> BTreeMap<String, Measured> {
        let mut out = BTreeMap::new();
        for s in &mut self.batteries {
            let fault = faults
                .iter()
                .find(|f| f.asset.as_str() == s.b.id && f.from <= t && t < f.to)
                .map(|f| f.kind);
            let target = s.queue.pop_front().unwrap_or(0.0);
            s.power += (target - s.power) * s.alpha;
            let noise = s.b.rated_kw
                * METER_ACCURACY
                * (2.0 * unit(s.key ^ (t as u64).wrapping_mul(31)) - 1.0);
            let mut p = (s.power + noise).clamp(-s.b.rated_kw, s.b.rated_kw);
            let down = matches!(fault, Some(FaultKind::Tripped | FaultKind::Offline));
            if down {
                p = 0.0;
                s.power = 0.0;
            }
            if (p > 0.0 && s.energy <= 0.0) || (p < 0.0 && s.energy >= s.b.energy_kwh) {
                p = 0.0;
            }
            s.energy = if p > 0.0 {
                (s.energy - p / 3600.0 / self.eta).max(0.0)
            } else {
                (s.energy - p / 3600.0 * self.eta).min(s.b.energy_kwh)
            };
            let kw = match fault {
                Some(FaultKind::Offline) => None,
                Some(FaultKind::Stuck) => Some(*s.frozen.get_or_insert(p)),
                _ => {
                    s.frozen = None;
                    Some(p)
                }
            };
            let margin = s.b.energy_kwh * 0.01;
            out.insert(
                s.b.id.clone(),
                Measured {
                    kw: kw.map(|v| (v * 1000.0).round() / 1000.0),
                    available: !down,
                    can_discharge: s.energy > margin,
                    can_charge: s.energy < s.b.energy_kwh - margin,
                },
            );
        }
        out
    }
}
