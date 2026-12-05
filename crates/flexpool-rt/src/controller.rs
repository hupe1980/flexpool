//! The aFRR controller: one step per second for every reserve group.
//!
//! In each step the group's reserve setpoint follows the TSO's target within the award; when the
//! target is older than the timeout it ramps to 0 MW at the full-activation gradient
//! (033-afrr-loop/SR-003), unless a person entered a manual setpoint on the TSO's
//! instruction (PQ conditions 3.2.1). The group's command — the operating points plus the reserve
//! setpoint and a small integral correction — is split over the available batteries by rated
//! power: a battery that is tripped, offline or out of charge in that direction takes nothing and
//! the others take its part (2.6.2), never beyond their rated power. Every second is judged
//! against the corridor the setpoint spanned during the full activation time, and every quarter
//! against the allowed share. What leaves a step is per technical unit, never per battery, except
//! the setpoints themselves (033-afrr-loop/SR-008).

use std::collections::{BTreeMap, VecDeque};

use flexpool_core::{Granularity, RoundDirection, quantize};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use serde::{Deserialize, Serialize};

use crate::plan::{GroupDef, Held};

/// The longest a setpoint may be missing before the reserve ramps to 0, seconds: flexpool's own rule, stricter than the PQ conditions.
pub const MAX_TIMEOUT_S: i64 = 30;

/// Integral gain of the error correction, per second.
const GAIN: f64 = 0.05;
/// The integral's bound, as a share of the larger award (anti-windup).
const INTEGRAL_SHARE: f64 = 0.1;

/// The PQ conditions' tolerance for aFRR (rules `pq.afrr.allowed`, `pq.afrr.acceptable`,
/// `pq.afrr.power-change`, `pq.allowed-share`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tolerance {
    /// Allowed band, half-width as a share of the award.
    pub allowed: f64,
    /// Acceptable band, likewise.
    pub acceptable: f64,
    /// Full activation time, seconds: the corridor's length and the ramp's.
    pub power_change_s: i64,
    /// Share of seconds that must be allowed in a quarter.
    pub allowed_share: f64,
}

/// What a group does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// No plan covers the second: everything at 0.
    NoPlan,
    /// No reserve held this quarter: operating points only.
    Off,
    /// Following the TSO's target.
    Following,
    /// The target is missing: ramping to 0.
    SetpointLost,
    /// A person's setpoint on the TSO's instruction.
    Manual,
}

impl Mode {
    /// The wire name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::NoPlan => "no-plan",
            Self::Off => "off",
            Self::Following => "following",
            Self::SetpointLost => "setpoint-lost",
            Self::Manual => "manual",
        }
    }
}

/// A manual setpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manual {
    /// Reserve, kW, injection positive.
    pub kw: i64,
    /// Who entered it.
    pub by: String,
    /// Why (the TSO's instruction).
    pub reason: String,
    /// Since, Unix seconds.
    pub since: i64,
}

/// A battery's measurement this second.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measured {
    /// Its power, kW, injection positive; `None` when it reported nothing.
    pub kw: Option<f64>,
    /// Whether it can follow a setpoint (not tripped or offline).
    pub available: bool,
    /// Whether it has charge to discharge.
    pub can_discharge: bool,
    /// Whether it has room to charge.
    pub can_charge: bool,
}

/// Where a second's reserve lay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Band {
    /// Within the allowed band.
    Allowed,
    /// Outside the allowed, within the acceptable band.
    Acceptable,
    /// Outside the acceptable band.
    Outside,
}

/// One second of one group, per technical unit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    /// Unix seconds.
    pub t: i64,
    /// The reserve group.
    pub group: String,
    /// The mode.
    pub mode: Mode,
    /// The TSO's target this second, kW.
    pub target_kw: Option<i64>,
    /// The reserve setpoint, kW.
    pub setpoint_kw: i64,
    /// The corridor's lower edge, kW.
    pub low_kw: i64,
    /// The corridor's upper edge, kW.
    pub high_kw: i64,
    /// Positive aFRR held, kW.
    pub afrr_pos_kw: i64,
    /// Negative aFRR held, kW.
    pub afrr_neg_kw: i64,
    /// The operating point, kW.
    pub operating_kw: i64,
    /// The measured power, kW.
    pub actual_kw: Option<i64>,
    /// The measured reserve: actual minus operating point, kW.
    pub reserve_kw: Option<i64>,
    /// Reserve held and judged this second (status `ON`).
    pub on: bool,
    /// The judgement.
    pub band: Option<Band>,
    /// Measured power per technical unit, in the order of [`GroupDef::units`].
    pub units_kw: Vec<Option<i64>>,
}

/// A quarter's verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuarterVerdict {
    /// The reserve group.
    pub group: String,
    /// The quarter's start, Unix seconds.
    pub start: i64,
    /// Seconds judged.
    pub seconds: u32,
    /// Allowed.
    pub allowed: u32,
    /// Acceptable, not allowed.
    pub acceptable: u32,
    /// Outside.
    pub outside: u32,
    /// At least the allowed share allowed and none outside.
    pub passed: bool,
    /// Positive aFRR energy the setpoint asked for, Wh.
    pub requested_pos_wh: u64,
    /// Negative aFRR energy the setpoint asked for, Wh (a magnitude).
    pub requested_neg_wh: u64,
    /// Positive reserve energy measured, Wh.
    pub delivered_pos_wh: u64,
    /// Negative reserve energy measured, Wh (a magnitude).
    pub delivered_neg_wh: u64,
    /// Positive energy inside the acceptance channel: what the TSO books as aFRR energy, Wh.
    pub accepted_pos_wh: u64,
    /// Negative energy inside the acceptance channel, Wh (a magnitude).
    pub accepted_neg_wh: u64,
}

/// What the controller decided beside the setpoints: the facts the core journals and reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Event {
    /// The TSO's setpoint is missing for longer than the timeout.
    SetpointLost {
        /// The reserve group.
        group: String,
        /// Unix seconds.
        t: i64,
    },
    /// The TSO's setpoint is back.
    SetpointBack {
        /// The reserve group.
        group: String,
        /// Unix seconds.
        t: i64,
    },
    /// A person set a manual setpoint.
    ManualSet {
        /// The reserve group.
        group: String,
        /// Unix seconds.
        t: i64,
        /// Reserve, kW.
        kw: i64,
        /// Who.
        by: String,
        /// Why.
        reason: String,
    },
    /// A manual setpoint ended.
    ManualEnded {
        /// The reserve group.
        group: String,
        /// Unix seconds.
        t: i64,
        /// `tso-back`, `plan-ended` or the person who ended it.
        why: String,
    },
    /// The held plan ended without a newer one.
    PlanExpired {
        /// The reserve group.
        group: String,
        /// Unix seconds.
        t: i64,
    },
    /// A quarter was judged.
    Quarter(QuarterVerdict),
}

/// Why a manual setpoint is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManualRefusal {
    /// No such group.
    UnknownGroup,
    /// The TSO's setpoint is present: it has precedence.
    TsoPresent,
    /// No reserve held now.
    NoAward,
    /// No manual setpoint to end.
    NoneSet,
    /// Beyond the reserve held now: positive and negative kW.
    BeyondAward(i64, i64),
}

impl std::fmt::Display for ManualRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownGroup => f.write_str("unknown reserve group"),
            Self::TsoPresent => f.write_str("the TSO's setpoint is present and has precedence"),
            Self::NoAward => f.write_str("no reserve is held now"),
            Self::NoneSet => f.write_str("no manual setpoint is set"),
            Self::BeyondAward(pos, neg) => write!(
                f,
                "beyond the reserve held now: at most +{} MW and -{} MW",
                Decimal::new(*pos, 3).normalize(),
                Decimal::new(*neg, 3).normalize()
            ),
        }
    }
}

/// One step's output.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Step {
    /// Every battery's setpoint, kW, whole.
    pub setpoints: Vec<(String, i64)>,
    /// One row per group.
    pub rows: Vec<Row>,
    /// Facts.
    pub events: Vec<Event>,
}

#[derive(Debug, Clone, Default)]
struct Count {
    start: i64,
    seconds: u32,
    allowed: u32,
    acceptable: u32,
    outside: u32,
    /// kW·s, each direction as a magnitude: requested, delivered, accepted.
    requested: Energy,
    delivered: Energy,
    accepted: Energy,
}

/// Positive and negative kW·s.
#[derive(Debug, Clone, Copy, Default)]
struct Energy {
    pos: u64,
    neg: u64,
}

impl Energy {
    fn add(&mut self, kw: i64) {
        if kw > 0 {
            self.pos += kw.unsigned_abs();
        } else {
            self.neg += kw.unsigned_abs();
        }
    }
}

/// Whole Wh of `kws` kW·s, rounded half up.
const fn wh(kws: u64) -> u64 {
    (kws * 1000 + 1800) / 3600
}

#[derive(Debug, Clone)]
struct Group {
    def: GroupDef,
    units: Vec<String>,
    mode: Mode,
    manual: Option<Manual>,
    last_target: Option<(i64, f64)>,
    setpoint: f64,
    integral: f64,
    history: VecDeque<(i64, f64)>,
    had_plan: bool,
    /// The reserve held in the last step: positive, negative kW.
    award: (i64, i64),
    count: Option<Count>,
}

/// The controller of all reserve groups.
#[derive(Debug, Clone)]
pub struct Controller {
    groups: Vec<Group>,
    timeout_s: i64,
    tolerance: Tolerance,
    started: Option<i64>,
}

/// A whole kW through the quantisation boundary (`flexpool_core::quantize`).
fn whole_kw(kw: f64) -> i64 {
    Granularity::new(Decimal::ONE, RoundDirection::NearestHalfEven)
        .ok()
        .and_then(|g| quantize(kw, g).ok())
        .and_then(|q| q.value.to_i64())
        .unwrap_or(0)
}

fn toward_zero(v: f64, step: f64) -> f64 {
    if v > 0.0 {
        (v - step).max(0.0)
    } else {
        (v + step).min(0.0)
    }
}

impl Controller {
    /// A controller for `groups`; `timeout_s` is capped at [`MAX_TIMEOUT_S`].
    #[must_use]
    pub fn new(groups: Vec<GroupDef>, timeout_s: i64, tolerance: Tolerance) -> Self {
        Self {
            groups: groups
                .into_iter()
                .map(|def| Group {
                    units: def.units(),
                    def,
                    mode: Mode::NoPlan,
                    manual: None,
                    award: (0, 0),
                    last_target: None,
                    setpoint: 0.0,
                    integral: 0.0,
                    history: VecDeque::new(),
                    had_plan: false,
                    count: None,
                })
                .collect(),
            timeout_s: timeout_s.clamp(1, MAX_TIMEOUT_S),
            tolerance,
            started: None,
        }
    }

    /// The timeout in force, seconds.
    #[must_use]
    pub const fn timeout_s(&self) -> i64 {
        self.timeout_s
    }

    /// The groups' definitions.
    pub fn groups(&self) -> impl Iterator<Item = &GroupDef> {
        self.groups.iter().map(|g| &g.def)
    }

    /// A group's mode and manual setpoint.
    #[must_use]
    pub fn mode(&self, group: &str) -> Option<(Mode, Option<&Manual>)> {
        self.groups
            .iter()
            .find(|g| g.def.id == group)
            .map(|g| (g.mode, g.manual.as_ref()))
    }

    /// Sets a manual setpoint while the group's TSO setpoint is lost; it is bounded by the award
    /// in every step (033-afrr-loop/SR-003).
    ///
    /// # Errors
    /// Why it is refused.
    pub fn set_manual(
        &mut self,
        group: &str,
        kw: i64,
        by: &str,
        reason: &str,
        t: i64,
    ) -> Result<Event, ManualRefusal> {
        self.may_set_manual(group, kw)?;
        let g = self
            .groups
            .iter_mut()
            .find(|g| g.def.id == group)
            .ok_or(ManualRefusal::UnknownGroup)?;
        g.manual = Some(Manual {
            kw,
            by: by.to_owned(),
            reason: reason.to_owned(),
            since: t,
        });
        Ok(Event::ManualSet {
            group: group.to_owned(),
            t,
            kw,
            by: by.to_owned(),
            reason: reason.to_owned(),
        })
    }

    /// Whether a manual setpoint of `kw` would be taken now, without taking it.
    ///
    /// # Errors
    /// Why it would be refused.
    pub fn may_set_manual(&self, group: &str, kw: i64) -> Result<(), ManualRefusal> {
        let g = self
            .groups
            .iter()
            .find(|g| g.def.id == group)
            .ok_or(ManualRefusal::UnknownGroup)?;
        match g.mode {
            Mode::Following => return Err(ManualRefusal::TsoPresent),
            Mode::NoPlan | Mode::Off => return Err(ManualRefusal::NoAward),
            Mode::SetpointLost | Mode::Manual => {}
        }
        let (pos, neg) = g.award;
        if kw > pos || -kw > neg {
            return Err(ManualRefusal::BeyondAward(pos, neg));
        }
        Ok(())
    }

    /// Ends a manual setpoint; the reserve ramps to 0 again.
    ///
    /// # Errors
    /// Why it is refused.
    pub fn end_manual(&mut self, group: &str, by: &str, t: i64) -> Result<Event, ManualRefusal> {
        let g = self
            .groups
            .iter_mut()
            .find(|g| g.def.id == group)
            .ok_or(ManualRefusal::UnknownGroup)?;
        if g.manual.take().is_none() {
            return Err(ManualRefusal::NoneSet);
        }
        Ok(Event::ManualEnded {
            group: group.to_owned(),
            t,
            why: by.to_owned(),
        })
    }

    /// One second: `targets` holds the TSO's target per group received in this second (kW),
    /// `measured` each battery's measurement.
    pub fn step(
        &mut self,
        t: i64,
        held: &Held,
        targets: &BTreeMap<String, f64>,
        measured: &BTreeMap<String, Measured>,
    ) -> Step {
        let started = *self.started.get_or_insert(t);
        let mut out = Step::default();
        let timeout = self.timeout_s;
        let tol = self.tolerance;
        for g in &mut self.groups {
            if let Some(kw) = targets.get(&g.def.id) {
                g.last_target = Some((t, *kw));
            }
            let Some((gp, q)) = held.quarter(&g.def.id, t) else {
                if g.had_plan && g.mode != Mode::NoPlan {
                    out.events.push(Event::PlanExpired {
                        group: g.def.id.clone(),
                        t,
                    });
                }
                if g.manual.take().is_some() {
                    out.events.push(Event::ManualEnded {
                        group: g.def.id.clone(),
                        t,
                        why: "plan-ended".into(),
                    });
                }
                if let Some(v) = close(g, &tol) {
                    out.events.push(Event::Quarter(v));
                }
                g.mode = Mode::NoPlan;
                g.award = (0, 0);
                g.setpoint = 0.0;
                g.integral = 0.0;
                g.history.clear();
                for b in &g.def.batteries {
                    out.setpoints.push((b.id.clone(), 0));
                }
                out.rows.push(Row {
                    t,
                    group: g.def.id.clone(),
                    mode: Mode::NoPlan,
                    target_kw: targets.get(&g.def.id).map(|v| whole_kw(*v)),
                    setpoint_kw: 0,
                    low_kw: 0,
                    high_kw: 0,
                    afrr_pos_kw: 0,
                    afrr_neg_kw: 0,
                    operating_kw: 0,
                    actual_kw: None,
                    reserve_kw: None,
                    on: false,
                    band: None,
                    units_kw: units_kw(g, measured),
                });
                continue;
            };
            g.had_plan = true;
            g.award = (q.afrr_pos_kw, q.afrr_neg_kw);
            let pos = q.afrr_pos_kw as f64;
            let neg = q.afrr_neg_kw as f64;
            let award = pos.max(neg);
            let fresh = match g.last_target {
                Some((at, _)) => t - at <= timeout,
                None => t - started <= timeout,
            };
            let target = g.last_target.map_or(0.0, |(_, kw)| kw);
            if award <= 0.0 {
                if g.manual.take().is_some() {
                    out.events.push(Event::ManualEnded {
                        group: g.def.id.clone(),
                        t,
                        why: "no-award".into(),
                    });
                }
                g.mode = Mode::Off;
                g.setpoint = 0.0;
            } else if fresh {
                if g.manual.take().is_some() {
                    out.events.push(Event::ManualEnded {
                        group: g.def.id.clone(),
                        t,
                        why: "tso-back".into(),
                    });
                }
                if matches!(g.mode, Mode::SetpointLost | Mode::Manual) {
                    out.events.push(Event::SetpointBack {
                        group: g.def.id.clone(),
                        t,
                    });
                }
                g.mode = Mode::Following;
                g.setpoint = target.clamp(-neg, pos);
            } else if let Some(m) = &g.manual {
                g.mode = Mode::Manual;
                g.setpoint = (m.kw as f64).clamp(-neg, pos);
            } else {
                if g.mode != Mode::SetpointLost {
                    out.events.push(Event::SetpointLost {
                        group: g.def.id.clone(),
                        t,
                    });
                }
                g.mode = Mode::SetpointLost;
                let pc = tol.power_change_s.max(1) as f64;
                let slope = if g.setpoint > 0.0 { pos } else { neg } / pc;
                g.setpoint = toward_zero(g.setpoint.clamp(-neg, pos), slope);
            }
            let on = award > 0.0;

            // Measured power and reserve.
            let mut actual: Option<f64> = None;
            let mut operating = 0.0;
            for (b, op) in gp.batteries.iter().zip(&q.operating_kw) {
                operating += *op as f64;
                if let Some(kw) = measured.get(&b.id).and_then(|m| m.kw) {
                    *actual.get_or_insert(0.0) += kw;
                }
            }
            let reserve = actual.map(|a| a - operating);

            // The corridor over the full activation time; before reserve was held it was 0.
            if g.history.is_empty() {
                g.history.push_back((t - 1, 0.0));
            }
            g.history.push_back((t, g.setpoint));
            while g
                .history
                .front()
                .is_some_and(|(s, _)| *s <= t - tol.power_change_s)
            {
                g.history.pop_front();
            }
            if !on {
                g.history.clear();
            }
            let low = g
                .history
                .iter()
                .map(|(_, v)| *v)
                .fold(f64::INFINITY, f64::min);
            let high = g
                .history
                .iter()
                .map(|(_, v)| *v)
                .fold(f64::NEG_INFINITY, f64::max);
            let band = match (on, reserve) {
                (true, Some(r)) => {
                    let a = tol.allowed * award;
                    let b = tol.acceptable * award;
                    Some(if r >= low - a && r <= high + a {
                        Band::Allowed
                    } else if r >= low - b && r <= high + b {
                        Band::Acceptable
                    } else {
                        Band::Outside
                    })
                }
                _ => None,
            };

            // Quarter counts.
            let qs = q.start.unix_timestamp();
            if g.count.as_ref().is_some_and(|c| c.start != qs)
                && let Some(v) = close(g, &tol)
            {
                out.events.push(Event::Quarter(v));
            }
            let c = g.count.get_or_insert_with(|| Count {
                start: qs,
                ..Count::default()
            });
            if on {
                // aFRR energy (035-afrr-energy/SR-002): the setpoint asked for, the reserve
                // delivered, and the part of it inside the acceptance channel (the corridor
                // widened by the acceptable tolerance) in the setpoint's direction.
                let asked = whole_kw(g.setpoint);
                c.requested.add(asked);
                if let Some(r) = reserve {
                    let b = tol.acceptable * award;
                    c.delivered.add(whole_kw(r));
                    let accepted = if asked > 0 {
                        r.clamp(0.0, high + b)
                    } else if asked < 0 {
                        r.clamp(low - b, 0.0)
                    } else {
                        0.0
                    };
                    c.accepted.add(whole_kw(accepted));
                }
            }
            if let Some(b) = band {
                c.seconds += 1;
                match b {
                    Band::Allowed => c.allowed += 1,
                    Band::Acceptable => c.acceptable += 1,
                    Band::Outside => c.outside += 1,
                }
            }

            // Integral correction with anti-windup.
            let bound = INTEGRAL_SHARE * award;
            match (on, reserve) {
                (true, Some(r)) => {
                    g.integral = (g.integral + GAIN * (g.setpoint - r)).clamp(-bound, bound);
                }
                _ => g.integral = 0.0,
            }
            let command = if on { g.setpoint + g.integral } else { 0.0 };

            // Split: own operating point, plus a share by rated power of the reserve command and
            // of the operating points of batteries that cannot follow.
            let n = gp.batteries.len();
            let mut sp = vec![0.0_f64; n];
            let mut extra = command;
            let mut avail = vec![false; n];
            for (i, (b, op)) in gp.batteries.iter().zip(&q.operating_kw).enumerate() {
                let m = measured.get(&b.id);
                avail[i] = m.is_some_and(|m| m.available);
                if avail[i] {
                    sp[i] = *op as f64;
                } else {
                    extra += *op as f64;
                }
            }
            let mut set: Vec<usize> = (0..n)
                .filter(|&i| {
                    avail[i]
                        && measured.get(&gp.batteries[i].id).is_some_and(|m| {
                            if extra > 0.0 {
                                m.can_discharge
                            } else if extra < 0.0 {
                                m.can_charge
                            } else {
                                true
                            }
                        })
                })
                .collect();
            let mut remaining = extra;
            for _ in 0..n.max(1) {
                if set.is_empty() || remaining.abs() < 0.5 {
                    break;
                }
                let rated: f64 = set.iter().map(|&i| gp.batteries[i].rated_kw as f64).sum();
                if rated <= 0.0 {
                    break;
                }
                let mut left = 0.0;
                let mut keep = Vec::with_capacity(set.len());
                for &i in &set {
                    let r = gp.batteries[i].rated_kw as f64;
                    let want = sp[i] + remaining * r / rated;
                    let got = want.clamp(-r, r);
                    left += want - got;
                    sp[i] = got;
                    if (want - got).abs() < 1e-9 {
                        keep.push(i);
                    }
                }
                set = keep;
                remaining = left;
            }
            for b in &g.def.batteries {
                let kw = gp
                    .batteries
                    .iter()
                    .position(|p| p.id == b.id)
                    .map_or(0, |i| {
                        let r = gp.batteries[i].rated_kw;
                        whole_kw(sp[i]).clamp(-r, r)
                    });
                out.setpoints.push((b.id.clone(), kw));
            }
            out.rows.push(Row {
                t,
                group: g.def.id.clone(),
                mode: g.mode,
                target_kw: targets.get(&g.def.id).map(|v| whole_kw(*v)),
                setpoint_kw: whole_kw(g.setpoint),
                low_kw: whole_kw(low),
                high_kw: whole_kw(high),
                afrr_pos_kw: q.afrr_pos_kw,
                afrr_neg_kw: q.afrr_neg_kw,
                operating_kw: whole_kw(operating),
                actual_kw: actual.map(whole_kw),
                reserve_kw: reserve.map(whole_kw),
                on,
                band,
                units_kw: units_kw(g, measured),
            });
        }
        out
    }
}

fn close(g: &mut Group, tol: &Tolerance) -> Option<QuarterVerdict> {
    let c = g.count.take()?;
    if c.seconds == 0 {
        return None;
    }
    let passed = f64::from(c.allowed) / f64::from(c.seconds) >= tol.allowed_share && c.outside == 0;
    Some(QuarterVerdict {
        group: g.def.id.clone(),
        start: c.start,
        seconds: c.seconds,
        allowed: c.allowed,
        acceptable: c.acceptable,
        outside: c.outside,
        passed,
        requested_pos_wh: wh(c.requested.pos),
        requested_neg_wh: wh(c.requested.neg),
        delivered_pos_wh: wh(c.delivered.pos),
        delivered_neg_wh: wh(c.delivered.neg),
        accepted_pos_wh: wh(c.accepted.pos),
        accepted_neg_wh: wh(c.accepted.neg),
    })
}

fn units_kw(g: &Group, measured: &BTreeMap<String, Measured>) -> Vec<Option<i64>> {
    g.units
        .iter()
        .map(|u| {
            let mut sum: Option<f64> = None;
            for b in g.def.batteries.iter().filter(|b| &b.unit == u) {
                if let Some(kw) = measured.get(&b.id).and_then(|m| m.kw) {
                    *sum.get_or_insert(0.0) += kw;
                }
            }
            sum.map(whole_kw)
        })
        .collect()
}
