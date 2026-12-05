//! A TSO's aFRR setpoint for the sandbox: per reserve group, a new level every two minutes within
//! ±90 % of the award, reached linearly within one minute, from the seed. The scenario's line gaps
//! remove seconds: a missing second is a missing setpoint.

use crate::plant::{hash, unit};

/// A gap in the TSO's setpoint for one group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gap {
    /// The reserve group.
    pub group: String,
    /// Start, Unix seconds (inclusive).
    pub from: i64,
    /// End, Unix seconds (exclusive).
    pub to: i64,
}

/// The trace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trace {
    seed: u64,
    gaps: Vec<Gap>,
}

const SEGMENT_S: i64 = 120;
const RAMP_S: i64 = 60;

impl Trace {
    /// A trace from `seed` with `gaps`.
    #[must_use]
    pub const fn new(seed: u64, gaps: Vec<Gap>) -> Self {
        Self { seed, gaps }
    }

    fn level(&self, group: u64, segment: i64) -> f64 {
        (2.0 * unit(self.seed ^ group ^ (segment as u64).wrapping_mul(0x9E37_79B9)) - 1.0) * 0.9
    }

    /// The setpoint of `group` at `t` as a share of the award in its direction, −1 to 1; `None`
    /// in a gap.
    #[must_use]
    pub fn share(&self, group: &str, t: i64) -> Option<f64> {
        if self
            .gaps
            .iter()
            .any(|g| g.group == group && g.from <= t && t < g.to)
        {
            return None;
        }
        let key = hash(group);
        let segment = t.div_euclid(SEGMENT_S);
        let within = t.rem_euclid(SEGMENT_S);
        let cur = self.level(key, segment);
        if within >= RAMP_S {
            return Some(cur);
        }
        let prev = self.level(key, segment - 1);
        Some(prev + (cur - prev) * within as f64 / RAMP_S as f64)
    }

    /// The setpoint in kW for awards `pos` and `neg` (magnitudes).
    #[must_use]
    pub fn kw(&self, group: &str, t: i64, pos: i64, neg: i64) -> Option<f64> {
        self.share(group, t).map(|s| {
            if s >= 0.0 {
                s * pos as f64
            } else {
                s * neg as f64
            }
        })
    }
}
