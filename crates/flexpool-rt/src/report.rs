//! What the core writes out every five seconds, and the signature both directions carry.
//!
//! Both bodies — the plan in, the report out — are signed with Ed25519 over their exact bytes, each
//! under a context of its own ([`PLAN_CONTEXT`], [`REPORT_CONTEXT`]) so that no signature for one
//! kind passes for the other; the signature travels hex-encoded in [`SIGNATURE_HEADER`]. Each zone keeps its own secret: the
//! planning plane cannot forge the core's reports, nor the core a plan (033-afrr-loop/SR-001,
//! SR-006). A report names technical units only (033-afrr-loop/SR-008).

use serde::{Deserialize, Serialize};

use crate::controller::{Band, Manual, Mode, QuarterVerdict};

/// The header carrying a body's signature.
pub const SIGNATURE_HEADER: &str = "x-flexpool-signature";

/// The context a plan is signed under.
pub const PLAN_CONTEXT: &str = "flexpool.rt.plan.v1";

/// The context a report is signed under.
pub const REPORT_CONTEXT: &str = "flexpool.rt.report.v1";

/// A report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    /// The core's name.
    pub core: String,
    /// The node of the core's group that wrote it: the one leading.
    pub node: u64,
    /// The voters of the core's group.
    pub voters: u64,
    /// The voters the leader reaches, itself included: with `voters / 2 + 1` the group still
    /// commits, but one more loss stops it.
    pub reachable: u64,
    /// Strictly increasing: Unix milliseconds when it was written.
    pub seq: u64,
    /// The core's clock, Unix seconds.
    pub t: i64,
    /// The core journal's head.
    pub journal_head: String,
    /// The core's clock at the last plan fetched, Unix seconds.
    pub planning_contact: Option<i64>,
    /// The plans held.
    pub plans: Vec<PlanRef>,
    /// The reserve groups.
    pub groups: Vec<GroupReport>,
    /// What happened since the last report.
    pub events: Vec<ReportEvent>,
}

/// A plan the core holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanRef {
    /// The delivery day.
    pub day: String,
    /// Its digest.
    pub digest: String,
    /// Issued, Unix seconds.
    pub issued_at: i64,
    /// Valid until, Unix seconds.
    pub valid_until: i64,
}

/// A reserve group's state and its last seconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupReport {
    /// The reserve group.
    pub id: String,
    /// Its mode.
    pub mode: Mode,
    /// The mode's start, Unix seconds.
    pub since: i64,
    /// The manual setpoint in force.
    pub manual: Option<Manual>,
    /// Positive aFRR held now, kW.
    pub afrr_pos_kw: i64,
    /// Negative aFRR held now, kW.
    pub afrr_neg_kw: i64,
    /// Every quarter closed in the last 36 hours, ascending, with its aFRR energy
    /// (035-afrr-energy/SR-003): a planner that missed reports is whole with the next one.
    pub quarters: Vec<QuarterVerdict>,
    /// The seconds since the last report.
    pub seconds: Vec<Second>,
}

/// One second of a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Second {
    /// Unix seconds.
    pub t: i64,
    /// The TSO's target, kW.
    pub target_kw: Option<i64>,
    /// The reserve setpoint, kW.
    pub setpoint_kw: i64,
    /// The corridor's lower edge, kW.
    pub low_kw: i64,
    /// The corridor's upper edge, kW.
    pub high_kw: i64,
    /// The measured reserve, kW.
    pub reserve_kw: Option<i64>,
    /// The judgement.
    pub band: Option<Band>,
}

/// Something the core decided.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportEvent {
    /// Unix seconds, the core's clock.
    pub t: i64,
    /// `setpoint-lost`, `setpoint-back`, `manual-set`, `manual-ended`, `plan-expired`,
    /// `plan-accepted`, `plan-refused`, `quarter`, `archive-closed`, `started`.
    pub kind: String,
    /// The reserve group, if one.
    pub group: Option<String>,
    /// In words.
    pub text: String,
}

/// Lower-case hex.
#[must_use]
pub fn to_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// Exactly `N` bytes from hex.
///
/// # Errors
/// Not `2·N` hex digits.
pub fn from_hex<const N: usize>(s: &str) -> Result<[u8; N], String> {
    let s = s.trim();
    if s.len() != 2 * N || !s.is_ascii() {
        return Err(format!("expected {} hex digits", 2 * N));
    }
    let mut out = [0u8; N];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[2 * i..2 * i + 2], 16)
            .map_err(|_| format!("expected {} hex digits", 2 * N))?;
    }
    Ok(out)
}
