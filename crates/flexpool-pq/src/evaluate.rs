//! The evaluation of the PQ conditions 2.3.2–2.3.4, 2.7.1 and 3.1.5.
//!
//! Per phase: the power change period (FCR: until the setpoint is first reached, at most
//! `pq.fcr.power-change`; aFRR: `pq.afrr.power-change`), FCR's transient period, the stationary
//! period and the phase mean (FCR over transient and stationary, aFRR over stationary). Per
//! direction: the prequalifiable power, MIN(activation means) − MAX(reservation means). Then every
//! value against the allowed and acceptable band around its phase mean, as a share of the
//! prequalifiable power; at least `pq.allowed-share` allowed, none outside.
//!
//! aFRR's power change corridor (figure 8, schematic in the conditions) is taken as the band
//! spanned by the previous and the new phase mean, widened by the bands.

use serde::Serialize;

use crate::programme::of_direction;
use crate::{Battery, Params, Phase, PhaseKind, Product, Seconds};

/// Which period of its phase a second belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Period {
    /// Power change period.
    Pcp,
    /// FCR's transient period.
    Tp,
    /// Stationary period.
    Sp,
}

impl Period {
    /// `pcp`, `tp` or `sp`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Pcp => "pcp",
            Self::Tp => "tp",
            Self::Sp => "sp",
        }
    }
}

/// How many evaluated values of a phase lie in which band.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct Counts {
    /// Within the allowed band.
    pub allowed: u32,
    /// Outside the allowed band but within the acceptable one.
    pub acceptable: u32,
    /// Outside the acceptable band.
    pub outside: u32,
}

impl Counts {
    fn add(&mut self, deviation: f64, allowed: f64, acceptable: f64) {
        if deviation <= allowed + 1e-9 {
            self.allowed += 1;
        } else if deviation <= acceptable + 1e-9 {
            self.acceptable += 1;
        } else {
            self.outside += 1;
        }
    }

    /// The share within the allowed band.
    #[must_use]
    pub fn allowed_share(&self) -> f64 {
        let n = self.allowed + self.acceptable + self.outside;
        if n == 0 {
            1.0
        } else {
            f64::from(self.allowed) / f64::from(n)
        }
    }
}

/// A check of a phase that failed, with its value and limit.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct PhaseCheck {
    /// `outside`, `allowed-share`, `reaction`, `not-reached` or `over-fulfilment`.
    pub check: &'static str,
    /// The value (count, share, s or kW).
    pub value: f64,
    /// Its limit.
    pub limit: f64,
}

/// One phase, evaluated for one direction.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PhaseResult {
    /// 0–8.
    pub index: usize,
    /// Reservation or activation.
    pub kind: PhaseKind,
    /// +1, −1 or 0.
    pub direction: i8,
    /// Start, Unix seconds.
    pub start: i64,
    /// End, Unix seconds.
    pub end: i64,
    /// The PQ-relevant mean of the reserve value, kW.
    pub mean_kw: f64,
    /// End of the power change period, Unix seconds.
    pub pcp_end: i64,
    /// The bands' half-widths in the stationary period, kW: allowed, acceptable.
    pub band_kw: (f64, f64),
    /// The values per band.
    pub counts: Counts,
    /// aFRR: the reaction time, s.
    pub reaction_s: Option<i64>,
    /// Activation: whether the prequalifiable power was reached in the power change period.
    pub reached: Option<bool>,
    /// Whether every check passed.
    pub passed: bool,
    /// The first check that failed.
    pub failed: Option<PhaseCheck>,
    /// Whether a battery stood at an empty or full storage during the phase.
    pub storage_limited: bool,
}

/// One direction of the test.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DirectionResult {
    /// +1 positive, −1 negative.
    pub direction: i8,
    /// MIN(activation means) − MAX(reservation means), kW (negative mirrored).
    pub prequalifiable_kw: f64,
    /// Its five phases.
    pub phases: Vec<PhaseResult>,
}

/// A storage requirement of the PQ conditions.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct StorageCheck {
    /// `fcr-power`, `fcr-energy`, `afrr-energy` or `afrr-pq-energy`.
    pub id: &'static str,
    /// What the group has: kW or kWh.
    pub value: f64,
    /// What the conditions ask for.
    pub limit: f64,
    /// `kW` or `kWh`.
    pub unit: &'static str,
    /// value ≥ limit.
    pub passed: bool,
}

/// Why a rehearsal failed: the first failing check.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Failure {
    /// The phase, if a phase failed.
    pub phase: Option<usize>,
    /// The direction, if a direction failed.
    pub direction: Option<i8>,
    /// A phase check, a storage check, `no-power` or `claimed-power`.
    pub check: &'static str,
    /// Its value.
    pub value: f64,
    /// Its limit.
    pub limit: f64,
}

/// The whole result.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Evaluation {
    /// Positive, then negative.
    pub directions: Vec<DirectionResult>,
    /// The storage requirements.
    pub storage: Vec<StorageCheck>,
    /// The period of every second.
    #[serde(skip)]
    pub periods: Vec<Period>,
    /// Whether the rehearsal passed.
    pub passed: bool,
    /// The first failure.
    pub failure: Option<Failure>,
}

struct Timing {
    pcp_end: i64,
    tp_end: i64,
    mean: f64,
}

/// −1, 0 or +1 (`f64::signum` gives 1 for 0).
fn sign(x: f64) -> f64 {
    if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        0.0
    }
}

fn idx(s: &Seconds, t: i64) -> usize {
    usize::try_from(t - s.start).unwrap_or_default()
}

fn mean(v: &[f64]) -> f64 {
    if v.is_empty() {
        0.0
    } else {
        v.iter().sum::<f64>() / v.len() as f64
    }
}

fn timing(product: Product, phases: &[Phase], s: &Seconds, p: &Params) -> Vec<Timing> {
    phases
        .iter()
        .enumerate()
        .map(|(k, ph)| {
            let prev = if k == 0 {
                ph.setpoint_kw
            } else {
                phases[k - 1].setpoint_kw
            };
            let sigma = sign(ph.setpoint_kw - prev);
            let (pcp_end, tp_end) = match product {
                _ if sigma == 0.0 => (ph.start, ph.start),
                Product::Fcr => {
                    let limit = ph.start + p.fcr_power_change_s;
                    let reached = (ph.start..limit)
                        .find(|&t| sigma * (s.actual_kw[idx(s, t)] - ph.setpoint_kw) >= 0.0)
                        .unwrap_or(limit);
                    (reached, ph.start + p.fcr_transient_s)
                }
                Product::Afrr => {
                    let end = ph.start + p.afrr_power_change_s;
                    (end, end)
                }
            };
            let from = idx(s, pcp_end);
            let to = idx(s, ph.end);
            Timing {
                pcp_end,
                tp_end: tp_end.max(pcp_end),
                mean: mean(&s.actual_kw[from..to]),
            }
        })
        .collect()
}

fn prequalifiable(direction: i8, means: &[f64]) -> f64 {
    let [r0, a0, r1, a1, r2] = of_direction(direction).map(|k| means[k]);
    let max = |a: f64, b: f64| a.max(b);
    let min = |a: f64, b: f64| a.min(b);
    if direction > 0 {
        min(a0, a1) - max(max(r0, r1), r2)
    } else {
        min(min(r0, r1), r2) - max(a0, a1)
    }
}

struct Ctx<'a> {
    product: Product,
    phases: &'a [Phase],
    timing: &'a [Timing],
    s: &'a Seconds,
    p: &'a Params,
}

#[expect(
    clippy::too_many_lines,
    reason = "one phase's checks, in the order the conditions list them"
)]
fn phase(c: &Ctx<'_>, direction: i8, pq: f64, k: usize) -> PhaseResult {
    let Ctx {
        product,
        phases,
        timing,
        s,
        p,
    } = *c;
    let ph = phases[k];
    let tm = &timing[k];
    let prev_mean = if k == 0 { tm.mean } else { timing[k - 1].mean };
    let prev_set = if k == 0 {
        ph.setpoint_kw
    } else {
        phases[k - 1].setpoint_kw
    };
    let sigma = sign(ph.setpoint_kw - prev_set);
    let a = |t: i64| s.actual_kw[idx(s, t)];
    let mut counts = Counts::default();
    let mut failed: Option<PhaseCheck> = None;
    let mut fail = |c: PhaseCheck| {
        failed.get_or_insert(c);
    };
    let (sp_allowed, sp_acceptable) = match product {
        Product::Fcr => p.fcr_stationary,
        Product::Afrr => p.afrr,
    };
    let mut reaction_s = None;
    let mut reached = None;
    match product {
        Product::Fcr => {
            if sigma != 0.0 {
                let over = (ph.start..tm.pcp_end)
                    .map(|t| sigma * (a(t) - ph.setpoint_kw))
                    .fold(0.0_f64, f64::max);
                if over > p.fcr_over_fulfilment * pq + 1e-9 {
                    fail(PhaseCheck {
                        check: "over-fulfilment",
                        value: over,
                        limit: p.fcr_over_fulfilment * pq,
                    });
                }
            }
            for t in tm.pcp_end..ph.end {
                let (al, ac) = if t < tm.tp_end {
                    p.fcr_transient
                } else {
                    p.fcr_stationary
                };
                counts.add((a(t) - tm.mean).abs(), al * pq, ac * pq);
            }
        }
        Product::Afrr => {
            let (al, ac) = p.afrr;
            if sigma != 0.0 {
                let last_inside = (ph.start..tm.pcp_end)
                    .rev()
                    .find(|&t| (a(t) - prev_mean).abs() <= al * pq);
                let r = last_inside.map_or(0, |t| t - ph.start + 1);
                reaction_s = Some(r);
                if r > p.afrr_reaction_s {
                    fail(PhaseCheck {
                        check: "reaction",
                        value: r as f64,
                        limit: p.afrr_reaction_s as f64,
                    });
                }
                let lo = prev_mean.min(tm.mean);
                let hi = prev_mean.max(tm.mean);
                for t in ph.start..tm.pcp_end {
                    let v = a(t);
                    counts.add((lo - v).max(v - hi).max(0.0), al * pq, ac * pq);
                }
            }
            for t in tm.pcp_end..ph.end {
                counts.add((a(t) - tm.mean).abs(), al * pq, ac * pq);
            }
        }
    }
    if ph.kind == PhaseKind::Activation {
        let until = match product {
            Product::Fcr => tm.pcp_end,
            Product::Afrr => tm.pcp_end - 1,
        };
        let r = (ph.start..=until).any(|t| f64::from(direction) * a(t) >= pq - 1e-9);
        reached = Some(r);
        if !r {
            fail(PhaseCheck {
                check: "not-reached",
                value: (ph.start..=until)
                    .map(|t| f64::from(direction) * a(t))
                    .fold(f64::MIN, f64::max),
                limit: pq,
            });
        }
    }
    if counts.outside > 0 {
        fail(PhaseCheck {
            check: "outside",
            value: f64::from(counts.outside),
            limit: 0.0,
        });
    }
    if counts.allowed_share() < p.allowed_share {
        fail(PhaseCheck {
            check: "allowed-share",
            value: counts.allowed_share(),
            limit: p.allowed_share,
        });
    }
    let storage_limited = s.storage_limited[idx(s, ph.start)..idx(s, ph.end)]
        .iter()
        .any(|x| *x);
    PhaseResult {
        index: k,
        kind: ph.kind,
        direction: ph.direction,
        start: ph.start,
        end: ph.end,
        mean_kw: tm.mean,
        pcp_end: tm.pcp_end,
        band_kw: (sp_allowed * pq, sp_acceptable * pq),
        counts,
        reaction_s,
        reached,
        passed: failed.is_none(),
        failed,
        storage_limited,
    }
}

fn storage(
    product: Product,
    claimed_kw: f64,
    pq_kw: f64,
    batteries: &[Battery],
    p: &Params,
) -> Vec<StorageCheck> {
    let rated: f64 = batteries.iter().map(|b| b.rated_kw).sum();
    let energy: f64 = batteries.iter().map(|b| b.energy_kwh).sum();
    let check = |id, value: f64, limit: f64, unit| StorageCheck {
        id,
        value,
        limit,
        unit,
        passed: value + 1e-9 >= limit,
    };
    match product {
        Product::Fcr => vec![
            check("fcr-power", rated, claimed_kw / p.fcr_power_share, "kW"),
            check(
                "fcr-energy",
                energy,
                claimed_kw * p.fcr_energy_s / 3600.0,
                "kWh",
            ),
        ],
        // Both directions are reserved, so each keeps its range (2.7.1).
        Product::Afrr => vec![
            check(
                "afrr-energy",
                energy,
                2.0 * claimed_kw * p.afrr_energy_s / 3600.0,
                "kWh",
            ),
            check(
                "afrr-pq-energy",
                energy,
                2.0 * pq_kw.max(0.0) * p.afrr_pq_energy_s / 3600.0,
                "kWh",
            ),
        ],
    }
}

/// Evaluates `seconds` of the `phases` for `claimed_kw` of `product`.
#[must_use]
pub fn evaluate(
    product: Product,
    claimed_kw: f64,
    phases: &[Phase],
    seconds: &Seconds,
    batteries: &[Battery],
    params: &Params,
) -> Evaluation {
    if phases.len() != 9
        || seconds.actual_kw.len()
            != usize::try_from(phases[8].end - phases[0].start).unwrap_or_default()
    {
        return Evaluation {
            directions: Vec::new(),
            storage: Vec::new(),
            periods: Vec::new(),
            passed: false,
            failure: Some(Failure {
                phase: None,
                direction: None,
                check: "programme",
                value: 0.0,
                limit: 9.0,
            }),
        };
    }
    let timing = timing(product, phases, seconds, params);
    let ctx = Ctx {
        product,
        phases,
        timing: &timing,
        s: seconds,
        p: params,
    };
    let means: Vec<f64> = timing.iter().map(|t| t.mean).collect();
    let directions: Vec<DirectionResult> = [1_i8, -1]
        .into_iter()
        .map(|d| {
            let pq = prequalifiable(d, &means);
            DirectionResult {
                direction: d,
                prequalifiable_kw: pq,
                phases: of_direction(d)
                    .iter()
                    .map(|&k| phase(&ctx, d, pq.max(0.0), k))
                    .collect(),
            }
        })
        .collect();
    let least = directions
        .iter()
        .map(|d| d.prequalifiable_kw)
        .fold(f64::MAX, f64::min);
    let storage = storage(product, claimed_kw, least, batteries, params);
    let mut failure = None;
    // The power proved comes first: within the rounding the conditions allow for it (1 %, 5.1).
    if let Some(d) = directions
        .iter()
        .filter(|d| d.prequalifiable_kw > 0.0 && d.prequalifiable_kw < claimed_kw * 0.99)
        .min_by(|a, b| a.prequalifiable_kw.total_cmp(&b.prequalifiable_kw))
    {
        failure = Some(Failure {
            phase: None,
            direction: Some(d.direction),
            check: "claimed-power",
            value: d.prequalifiable_kw,
            limit: claimed_kw,
        });
    }
    for d in &directions {
        if d.prequalifiable_kw <= 0.0 {
            failure.get_or_insert(Failure {
                phase: None,
                direction: Some(d.direction),
                check: "no-power",
                value: d.prequalifiable_kw,
                limit: 0.0,
            });
        }
        if let Some((ph, c)) = d
            .phases
            .iter()
            .find_map(|ph| ph.failed.map(|c| (ph.index, c)))
        {
            failure.get_or_insert(Failure {
                phase: Some(ph),
                direction: Some(d.direction),
                check: c.check,
                value: c.value,
                limit: c.limit,
            });
        }
    }
    if let Some(s) = storage.iter().find(|s| !s.passed) {
        failure.get_or_insert(Failure {
            phase: None,
            direction: None,
            check: s.id,
            value: s.value,
            limit: s.limit,
        });
    }
    let mut periods = Vec::with_capacity(seconds.actual_kw.len());
    for (ph, tm) in phases.iter().zip(&timing) {
        for t in ph.start..ph.end {
            periods.push(if t < tm.pcp_end {
                Period::Pcp
            } else if t < tm.tp_end {
                Period::Tp
            } else {
                Period::Sp
            });
        }
    }
    Evaluation {
        passed: failure.is_none(),
        failure,
        directions,
        storage,
        periods,
    }
}
