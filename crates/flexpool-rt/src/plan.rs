//! The plan as the core receives it, and the check against what the core knows itself.
//!
//! The planning plane sits outside the critical zone, so the core trusts a plan only within its
//! own limits: every group and battery must be one its own portfolio read knows, no battery may
//! be given more than its rated power, no award more than the group's batteries, and a plan for a
//! day must be newer than the one held (033-afrr-loop/SR-001). The signature is checked before
//! this, by the daemon that holds the key.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;

/// A quarter hour, seconds.
pub const QUARTER_S: i64 = 900;

/// The plan for one delivery day.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    /// The delivery day, `YYYY-MM-DD`.
    pub day: String,
    /// When the planning plane issued it.
    #[serde(with = "time::serde::rfc3339")]
    pub issued_at: OffsetDateTime,
    /// The first instant it covers.
    #[serde(with = "time::serde::rfc3339")]
    pub valid_from: OffsetDateTime,
    /// The first instant it no longer covers.
    #[serde(with = "time::serde::rfc3339")]
    pub valid_until: OffsetDateTime,
    /// The planning journal's last record when it was built.
    pub journal_head: String,
    /// The reserve groups with aFRR.
    pub groups: Vec<GroupPlan>,
}

/// One reserve group's part of the plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupPlan {
    /// The reserve group.
    pub id: String,
    /// Its batteries, in the order of `operating_kw`.
    pub batteries: Vec<BatteryPlan>,
    /// The quarters, ascending.
    pub quarters: Vec<Quarter>,
}

/// A battery as the plan names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatteryPlan {
    /// The asset.
    pub id: String,
    /// Its rated power as the planning plane knows it, kW.
    pub rated_kw: i64,
}

/// One quarter hour of a group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Quarter {
    /// Its start.
    #[serde(with = "time::serde::rfc3339")]
    pub start: OffsetDateTime,
    /// Positive aFRR held, kW.
    pub afrr_pos_kw: i64,
    /// Negative aFRR held, kW (a magnitude).
    pub afrr_neg_kw: i64,
    /// Each battery's operating point, kW, injection positive.
    pub operating_kw: Vec<i64>,
}

/// A reserve group as the core's own portfolio read describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupDef {
    /// The reserve group.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its batteries.
    pub batteries: Vec<BatteryDef>,
}

impl GroupDef {
    /// The technical units, in order of first appearance.
    #[must_use]
    pub fn units(&self) -> Vec<String> {
        let mut units: Vec<String> = Vec::new();
        for b in &self.batteries {
            if !units.contains(&b.unit) {
                units.push(b.unit.clone());
            }
        }
        units
    }
}

/// A battery as the core's own portfolio read describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatteryDef {
    /// The asset; it never leaves the core (a unit may be homes, G7).
    pub id: String,
    /// Its technical unit: the level everything outside the controller is kept at.
    pub unit: String,
    /// Rated power, kW.
    pub rated_kw: i64,
}

/// Why a plan is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The signature does not verify against the configured key.
    BadSignature,
    /// Not a plan.
    Malformed(String),
    /// Older than the plan held for the day.
    Rollback,
    /// As old as the plan held for the day, but different.
    Conflict,
    /// A reserve group the core does not know.
    UnknownGroup(String),
    /// A battery the core does not know in that group.
    UnknownBattery(String),
    /// A value beyond the core's own limits.
    BeyondLimits(String),
}

impl Refusal {
    /// A stable code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::BadSignature => "bad-signature",
            Self::Malformed(_) => "malformed",
            Self::Rollback => "rollback",
            Self::Conflict => "conflict",
            Self::UnknownGroup(_) => "unknown-group",
            Self::UnknownBattery(_) => "unknown-battery",
            Self::BeyondLimits(_) => "beyond-limits",
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadSignature => f.write_str("the signature does not verify"),
            Self::Malformed(why) => write!(f, "not a plan: {why}"),
            Self::Rollback => f.write_str("older than the plan held for the day"),
            Self::Conflict => f.write_str("as old as the plan held for the day, but different"),
            Self::UnknownGroup(g) => write!(f, "unknown reserve group {g}"),
            Self::UnknownBattery(b) => write!(f, "unknown battery in its group: {b}"),
            Self::BeyondLimits(why) => write!(f, "beyond the core's limits: {why}"),
        }
    }
}

/// `sha256:<hex>` of `bytes`.
#[must_use]
pub fn digest(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(71);
    out.push_str("sha256:");
    for b in Sha256::digest(bytes) {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Parses a plan body.
///
/// # Errors
/// [`Refusal::Malformed`].
pub fn parse(body: &[u8]) -> Result<Plan, Refusal> {
    serde_json::from_slice(body).map_err(|e| Refusal::Malformed(e.to_string()))
}

/// What a checked plan means for the plans held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Newer than the held one: it takes over.
    Newer,
    /// The plan already held.
    Same,
}

/// A plan the core holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accepted {
    /// The plan.
    pub plan: Plan,
    /// Its digest.
    pub digest: String,
}

/// Checks `plan` (whose body has `digest`) against the core's own groups and the plan `held` for
/// its day (033-afrr-loop/SR-001).
///
/// # Errors
/// The first reason to refuse it.
pub fn check(
    plan: &Plan,
    digest: &str,
    groups: &[GroupDef],
    held: Option<&Accepted>,
) -> Result<Verdict, Refusal> {
    let limits = |why: String| Err(Refusal::BeyondLimits(why));
    if plan.valid_until <= plan.valid_from {
        return Err(Refusal::Malformed(
            "valid_until is not after valid_from".into(),
        ));
    }
    for g in &plan.groups {
        let Some(def) = groups.iter().find(|d| d.id == g.id) else {
            return Err(Refusal::UnknownGroup(g.id.clone()));
        };
        let mut seen: Vec<&str> = Vec::new();
        let mut rated_sum = 0_i64;
        for b in &g.batteries {
            let Some(known) = def.batteries.iter().find(|d| d.id == b.id) else {
                return Err(Refusal::UnknownBattery(b.id.clone()));
            };
            if seen.contains(&b.id.as_str()) {
                return Err(Refusal::Malformed(format!("{} named twice", b.id)));
            }
            seen.push(&b.id);
            if b.rated_kw <= 0 || b.rated_kw > known.rated_kw {
                return limits(format!(
                    "{} rated {} kW, the core knows {} kW",
                    b.id, b.rated_kw, known.rated_kw
                ));
            }
            rated_sum += b.rated_kw;
        }
        let mut last: Option<OffsetDateTime> = None;
        for q in &g.quarters {
            if q.start < plan.valid_from || q.start >= plan.valid_until {
                return Err(Refusal::Malformed(format!(
                    "{}: a quarter outside the plan's validity",
                    g.id
                )));
            }
            if last.is_some_and(|l| q.start <= l) {
                return Err(Refusal::Malformed(format!(
                    "{}: quarters not ascending",
                    g.id
                )));
            }
            last = Some(q.start);
            if q.operating_kw.len() != g.batteries.len() {
                return Err(Refusal::Malformed(format!(
                    "{}: one operating point per battery",
                    g.id
                )));
            }
            for (kw, b) in q.operating_kw.iter().zip(&g.batteries) {
                if kw.abs() > b.rated_kw {
                    return limits(format!(
                        "{} operating point {kw} kW beyond its {} kW",
                        b.id, b.rated_kw
                    ));
                }
            }
            for (name, kw) in [("positive", q.afrr_pos_kw), ("negative", q.afrr_neg_kw)] {
                if kw < 0 || kw > rated_sum {
                    return limits(format!(
                        "{}: {name} aFRR {kw} kW beyond its batteries' {rated_sum} kW",
                        g.id
                    ));
                }
            }
        }
    }
    match held {
        Some(h) if h.digest == digest => Ok(Verdict::Same),
        Some(h) if plan.issued_at < h.plan.issued_at => Err(Refusal::Rollback),
        Some(h) if plan.issued_at == h.plan.issued_at => Err(Refusal::Conflict),
        _ => Ok(Verdict::Newer),
    }
}

/// The plans the core holds, one per delivery day.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Held {
    days: BTreeMap<String, Accepted>,
}

impl Held {
    /// No plans.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The plan held for `day`.
    #[must_use]
    pub fn get(&self, day: &str) -> Option<&Accepted> {
        self.days.get(day)
    }

    /// Holds `accepted` for its day, replacing the one held.
    pub fn hold(&mut self, accepted: Accepted) {
        self.days.insert(accepted.plan.day.clone(), accepted);
    }

    /// Drops plans that ended before `t`, keeping the last one for the status.
    pub fn prune(&mut self, t: i64) {
        let ended: Vec<String> = self
            .days
            .iter()
            .filter(|(_, a)| a.plan.valid_until.unix_timestamp() < t - 86_400)
            .map(|(d, _)| d.clone())
            .collect();
        for d in ended {
            self.days.remove(&d);
        }
    }

    /// Every plan held, by day.
    pub fn iter(&self) -> impl Iterator<Item = &Accepted> {
        self.days.values()
    }

    /// The plan covering `t`.
    #[must_use]
    pub fn at(&self, t: i64) -> Option<&Accepted> {
        self.days.values().find(|a| {
            a.plan.valid_from.unix_timestamp() <= t && t < a.plan.valid_until.unix_timestamp()
        })
    }

    /// The quarter of `group` covering `t`, with the group's part of the plan.
    #[must_use]
    pub fn quarter(&self, group: &str, t: i64) -> Option<(&GroupPlan, &Quarter)> {
        let g = self.at(t)?.plan.groups.iter().find(|g| g.id == group)?;
        let q = g.quarters.iter().find(|q| {
            let s = q.start.unix_timestamp();
            s <= t && t < s + QUARTER_S
        })?;
        Some((g, q))
    }
}
