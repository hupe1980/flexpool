//! The core: the plans it holds, the controller, the sandbox's plant and trace, the journal and
//! the archive, stepped one second at a time.
//!
//! The core never waits on the planning plane: a plan is *offered* to it by the
//! fetch loop and checked here — the signature against `planning.public_key`, then the plan
//! against the core's own portfolio read and the plan held (033-afrr-loop/SR-001). What leaves the
//! core — archive, status, report — is per technical unit (033-afrr-loop/SR-008).
//!
//! The core is the state machine of its group's journal (034-rt-failover/SR-003). It never writes
//! the journal itself: it hands out facts, which the node appends while it leads, and it changes
//! its state — a plan held, a person's manual setpoint set or ended — only when it applies a
//! committed record. Every node of the group, the leader included, applies the same records in
//! the same order, and a manual setpoint at the same sandbox second, so a standby is in the
//! leader's state when it takes over, and a restarted node replays to it.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::time::SystemTime;

use factlog::{Fact, Head, Journal, PublicKey, Record, Signature, SigningKey};
use flexpool_rt::{
    Accepted, Band, Controller, Event, GroupDef, GroupReport, Held, Mode, PLAN_CONTEXT, Plan,
    PlanRef, Plant, QuarterVerdict, REPORT_CONTEXT, Refusal, Report, ReportEvent, Row, Second,
    Tolerance, Trace, Verdict, check, digest, from_hex, parse,
};
use flexpool_telemetry::sim::Fault;
use serde::{Deserialize, Serialize};

use crate::archive::Archive;

/// How many seconds the status page shows per group.
pub const SHOWN_S: usize = 900;
/// How many events the status page shows.
const SHOWN_EVENTS: usize = 30;

/// How long closed quarters are kept and reported: a planner down for a day is whole again.
const QUARTERS_KEPT_S: i64 = 36 * 3600;

/// What the core is built from.
pub struct CoreConfig {
    /// Its name.
    pub id: String,
    /// The reserve groups, from its own portfolio read.
    pub groups: Vec<GroupDef>,
    /// The PQ tolerance.
    pub tolerance: Tolerance,
    /// The setpoint timeout, seconds (capped at 30).
    pub timeout_s: i64,
    /// The planning plane's public key.
    pub planning_key: PublicKey,
    /// The core's own key: signs the journal and the reports.
    pub signing_key: SigningKey,
    /// This node's directory of the group's journal (factlog's `journal/` and `raft/`).
    pub journal_dir: PathBuf,
    /// The archive directory.
    pub archive_dir: std::path::PathBuf,
    /// The sandbox's plant.
    pub plant: Plant,
    /// The sandbox's TSO trace.
    pub trace: Trace,
    /// The scenario's faults.
    pub faults: Vec<Fault>,
    /// The first second.
    pub start: i64,
}

/// A plan as journaled: the exact bytes and their signature, so a replay checks them again.
#[derive(Debug, Serialize, Deserialize)]
struct PlanFact {
    day: String,
    digest: String,
    issued_at: i64,
    valid_until: i64,
    signature: String,
    body: String,
}

/// A person's manual setpoint or its end, as journaled: applied by every node at second `t`.
#[derive(Debug, Clone, Deserialize)]
struct ManualFact {
    group: String,
    t: i64,
    kw: Option<i64>,
    by: Option<String>,
    reason: Option<String>,
    why: Option<String>,
}

/// A node that came to lead, as journaled.
#[derive(Debug, Serialize, Deserialize)]
struct TookOver {
    node: u64,
    t: i64,
}

/// A refusal as journaled.
#[derive(Debug, Serialize, Deserialize)]
struct RefusalFact {
    day: Option<String>,
    digest: String,
    reason: String,
    text: String,
}

/// The core.
pub struct Core {
    id: String,
    groups: Vec<GroupDef>,
    controller: Controller,
    held: Held,
    plant: Plant,
    trace: Trace,
    faults: Vec<Fault>,
    archive: Archive,
    /// This node's replica of the journal, read-only from here.
    journal_dir: PathBuf,
    /// The last record applied, and the head read with it.
    applied: u64,
    head: Head,
    /// Facts for the node to append while it leads.
    outbox: Vec<Fact>,
    /// Manual setpoints and their ends journaled for a second not yet stepped.
    scheduled: VecDeque<ManualFact>,
    /// When the first held plan was journaled: the sandbox clock's origin.
    origin: Option<SystemTime>,
    node: u64,
    voters: usize,
    leading: bool,
    leader: Option<u64>,
    /// On the leader, the voters it reaches, itself included.
    reachable: Option<usize>,
    /// The voters as `cluster.peers` names them, and as the group committed them (empty until
    /// known).
    configured: Vec<u64>,
    group: Vec<u64>,
    planning_key: PublicKey,
    signing_key: SigningKey,
    /// The last second stepped.
    t: i64,
    measured: BTreeMap<String, flexpool_rt::Measured>,
    /// The core's clock at the last plan answer, and the last trouble reaching the plane.
    planning_contact: Option<i64>,
    planning_trouble: Option<(i64, String)>,
    last_refusal: Option<(i64, String, String)>,
    shown: BTreeMap<String, VecDeque<Row>>,
    pending: BTreeMap<String, Vec<Second>>,
    pending_events: Vec<ReportEvent>,
    events: VecDeque<ReportEvent>,
    since: BTreeMap<String, (Mode, i64)>,
    /// Closed quarters per group and start, as journaled: the last 36 hours.
    quarters: BTreeMap<String, BTreeMap<i64, QuarterVerdict>>,
    last_seq: u64,
}

/// What came of an offered plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Offer {
    /// Journaled: it is held once the group committed it.
    Accepted,
    /// The plan already held.
    Same,
}

fn event_text(e: &Event) -> (String, Option<String>, String) {
    match e {
        Event::SetpointLost { group, .. } => (
            "setpoint-lost".into(),
            Some(group.clone()),
            "the TSO's setpoint is missing: the reserve ramps to 0".into(),
        ),
        Event::SetpointBack { group, .. } => (
            "setpoint-back".into(),
            Some(group.clone()),
            "the TSO's setpoint is back".into(),
        ),
        Event::ManualSet {
            group,
            kw,
            by,
            reason,
            ..
        } => (
            "manual-set".into(),
            Some(group.clone()),
            format!("{by} set {} MW: {reason}", crate::archive::mw(*kw)),
        ),
        Event::ManualEnded { group, why, .. } => (
            "manual-ended".into(),
            Some(group.clone()),
            format!("the manual setpoint ended: {why}"),
        ),
        Event::PlanExpired { group, .. } => (
            "plan-expired".into(),
            Some(group.clone()),
            "the held plan ended: reserve and operating points at 0".into(),
        ),
        Event::Quarter(q) => (
            "quarter".into(),
            Some(q.group.clone()),
            format!(
                "{}: {} of {} seconds allowed, {} outside",
                if q.passed { "passed" } else { "failed" },
                q.allowed,
                q.seconds,
                q.outside
            ),
        ),
    }
}

impl Core {
    /// Opens node `node` of a group of `voters`: its archive, and nothing applied yet from its
    /// replica of the journal in `journal_dir` (the node applies it).
    ///
    /// # Errors
    /// An archive that cannot be opened.
    pub fn open(
        c: CoreConfig,
        node: u64,
        voters: usize,
        journal_dir: PathBuf,
    ) -> Result<Self, String> {
        let archive = Archive::open(&c.archive_dir, &c.groups)
            .map_err(|e| format!("archive {}: {e}", c.archive_dir.display()))?;
        let mut core = Self {
            id: c.id,
            controller: Controller::new(c.groups.clone(), c.timeout_s, c.tolerance),
            groups: c.groups,
            held: Held::new(),
            plant: c.plant,
            trace: c.trace,
            faults: c.faults,
            archive,
            journal_dir,
            applied: 0,
            head: Head::EMPTY,
            outbox: Vec::new(),
            scheduled: VecDeque::new(),
            origin: None,
            node,
            voters,
            leading: false,
            leader: None,
            reachable: None,
            configured: Vec::new(),
            group: Vec::new(),
            planning_key: c.planning_key,
            signing_key: c.signing_key,
            t: c.start - 1,
            measured: BTreeMap::new(),
            planning_contact: None,
            planning_trouble: None,
            last_refusal: None,
            shown: BTreeMap::new(),
            pending: BTreeMap::new(),
            pending_events: Vec::new(),
            events: VecDeque::new(),
            since: BTreeMap::new(),
            quarters: BTreeMap::new(),
            last_seq: 0,
        };
        core.note(
            c.start,
            "started",
            None,
            format!("node {node} of {voters} started"),
        );
        Ok(core)
    }

    /// The last journal record applied.
    #[must_use]
    pub const fn applied(&self) -> u64 {
        self.applied
    }

    /// Applies the records the group committed after [`applied`](Self::applied), in order: plans
    /// held, manual setpoints scheduled for their second (034-rt-failover/SR-003).
    pub fn apply(&mut self, records: &[Record], head: Head) {
        for r in records {
            if r.seq() <= self.applied {
                continue;
            }
            self.apply_record(r);
            self.applied = r.seq();
        }
        self.head = head;
    }

    fn apply_record(&mut self, r: &Record) {
        match r.kind() {
            "plan-accepted" => {
                let Ok(f) = r.json::<PlanFact>() else { return };
                // Each node checks the plan again against its own portfolio read.
                if self.verified(f.body.as_bytes(), Some(&f.signature)).is_ok()
                    && let Ok(plan) = parse(f.body.as_bytes())
                    && let Ok(Verdict::Newer) =
                        check(&plan, &f.digest, &self.groups, self.held.get(&plan.day))
                {
                    self.origin.get_or_insert(r.time());
                    self.note(
                        self.t,
                        "plan-accepted",
                        None,
                        format!("plan for {} accepted ({})", plan.day, short(&f.digest)),
                    );
                    self.held.hold(Accepted {
                        plan,
                        digest: f.digest,
                    });
                }
            }
            "manual-set" | "manual-ended" => {
                if let Ok(mut m) = r.json::<ManualFact>() {
                    if r.kind() == "manual-ended" && m.why.is_none() {
                        return;
                    }
                    if r.kind() == "manual-set" {
                        m.why = None;
                    }
                    self.scheduled.push_back(m);
                    self.run_scheduled(self.t);
                }
            }
            "quarter-closed" => {
                if let Ok(q) = r.json::<QuarterVerdict>() {
                    let kept = self.quarters.entry(q.group.clone()).or_default();
                    kept.insert(q.start, q);
                    let newest = kept.keys().next_back().copied().unwrap_or_default();
                    kept.retain(|start, _| *start > newest - QUARTERS_KEPT_S);
                }
            }
            "took-over" => {
                if let Ok(f) = r.json::<TookOver>() {
                    self.note(self.t, "took-over", None, format!("node {} leads", f.node));
                }
            }
            _ => {}
        }
    }

    /// Applies the manual setpoints and ends journaled for seconds up to `t`.
    fn run_scheduled(&mut self, t: i64) {
        while self.scheduled.front().is_some_and(|m| m.t <= t) {
            let Some(m) = self.scheduled.pop_front() else {
                break;
            };
            let applied = match (&m.why, m.kw) {
                (None, Some(kw)) => self.controller.set_manual(
                    &m.group,
                    kw,
                    m.by.as_deref().unwrap_or_default(),
                    m.reason.as_deref().unwrap_or_default(),
                    self.t,
                ),
                (Some(why), _) => self.controller.end_manual(&m.group, why, self.t),
                (None, None) => continue,
            };
            // An end the controller already made itself (the TSO is back) is no news.
            if let Ok(e) = applied {
                let (kind, group, text) = event_text(&e);
                self.note(self.t, &kind, group, text);
            }
        }
    }

    /// The node's role now. Returns whether it has just come to lead: then the takeover is
    /// journaled (034-rt-failover/FR-005).
    pub fn set_role(
        &mut self,
        leading: bool,
        leader: Option<u64>,
        reachable: Option<usize>,
    ) -> bool {
        let took = leading && !self.leading;
        self.leading = leading;
        self.leader = leader;
        self.reachable = reachable.filter(|_| leading);
        if took {
            self.append(
                "took-over",
                &TookOver {
                    node: self.node,
                    t: self.t,
                },
            );
        }
        took
    }

    fn voter_count(&self) -> usize {
        if self.group.is_empty() {
            self.voters
        } else {
            self.group.len()
        }
    }

    /// The group's voters as committed, against those `cluster.peers` names; a change of the
    /// committed voters is an event.
    pub fn set_group(&mut self, configured: Vec<u64>, group: Vec<u64>) {
        if !self.group.is_empty() && !group.is_empty() && group != self.group {
            self.note(
                self.t,
                "voters-changed",
                None,
                format!("the group's voters are now {}", ids(&group)),
            );
        }
        self.configured = configured;
        if !group.is_empty() {
            self.group = group;
        }
    }

    /// Whether this node leads.
    #[must_use]
    pub const fn leading(&self) -> bool {
        self.leading
    }

    /// The leading node, if one is known.
    #[must_use]
    pub const fn leader(&self) -> Option<u64> {
        self.leader
    }

    /// The facts for the node to append, taken.
    pub fn take_facts(&mut self) -> Vec<Fact> {
        std::mem::take(&mut self.outbox)
    }

    /// When the first held plan was journaled: the group's sandbox clock starts there.
    #[must_use]
    pub const fn origin(&self) -> Option<SystemTime> {
        self.origin
    }

    fn verified(&self, body: &[u8], signature: Option<&str>) -> Result<(), Refusal> {
        let sig = signature
            .and_then(|s| from_hex::<64>(s).ok())
            .map(Signature::from_bytes)
            .ok_or(Refusal::BadSignature)?;
        self.planning_key
            .verify(PLAN_CONTEXT, body, &sig)
            .map_err(|_| Refusal::BadSignature)
    }

    fn append(&mut self, kind: &str, body: &impl Serialize) {
        let fact = match Fact::json(kind, body) {
            Ok(f) => f,
            Err(e) => {
                tracing::error!(kind, error = %e, "a fact cannot be written");
                return;
            }
        };
        self.outbox.push(fact);
    }

    fn note(&mut self, t: i64, kind: &str, group: Option<String>, text: String) {
        let e = ReportEvent {
            t,
            kind: kind.to_owned(),
            group,
            text,
        };
        self.pending_events.push(e.clone());
        self.events.push_back(e);
        while self.events.len() > SHOWN_EVENTS {
            self.events.pop_front();
        }
    }

    /// The planning plane answered `body` with `signature`: checked, journaled, held.
    ///
    /// # Errors
    /// Why it is refused; the held plan stays.
    pub fn offer(&mut self, body: &[u8], signature: Option<&str>) -> Result<Offer, Refusal> {
        self.planning_contact = Some(self.t);
        self.planning_trouble = None;
        let d = digest(body);
        let result = self.verified(body, signature).and_then(|()| {
            let plan = parse(body)?;
            let verdict = check(&plan, &d, &self.groups, self.held.get(&plan.day))?;
            Ok((plan, verdict))
        });
        match result {
            Ok((_, Verdict::Same)) => Ok(Offer::Same),
            Ok((plan, Verdict::Newer)) => {
                let fact = PlanFact {
                    day: plan.day.clone(),
                    digest: d.clone(),
                    issued_at: plan.issued_at.unix_timestamp(),
                    valid_until: plan.valid_until.unix_timestamp(),
                    signature: signature.unwrap_or_default().to_owned(),
                    body: String::from_utf8_lossy(body).into_owned(),
                };
                self.append("plan-accepted", &fact);
                Ok(Offer::Accepted)
            }
            Err(refusal) => {
                // Journaled once per plan and reason, not every ten seconds.
                let reason = refusal.code().to_owned();
                if self
                    .last_refusal
                    .as_ref()
                    .is_none_or(|(_, dg, r)| *dg != d || *r != reason)
                {
                    let day = parse(body).ok().map(|p| p.day);
                    self.append(
                        "plan-refused",
                        &RefusalFact {
                            day,
                            digest: d.clone(),
                            reason: reason.clone(),
                            text: refusal.to_string(),
                        },
                    );
                    self.note(
                        self.t,
                        "plan-refused",
                        None,
                        format!("plan refused: {refusal}"),
                    );
                    tracing::warn!(reason, %refusal, "a plan was refused");
                }
                self.last_refusal = Some((self.t, d, reason));
                Err(refusal)
            }
        }
    }

    /// The planning plane answered, without a plan for the day.
    pub fn reached(&mut self) {
        self.planning_contact = Some(self.t);
        self.planning_trouble = None;
    }

    /// The planning plane could not be reached or answered with an error.
    pub fn unreachable(&mut self, why: &str) {
        if self.planning_trouble.is_none() {
            tracing::warn!(
                why,
                "the planning plane is unreachable; delivering on the held plan"
            );
        }
        let since = self.planning_trouble.as_ref().map_or(self.t, |(s, _)| *s);
        self.planning_trouble = Some((since, why.to_owned()));
    }

    /// The last second stepped.
    #[must_use]
    pub const fn now(&self) -> i64 {
        self.t
    }

    /// The days the fetch loop asks for: today's and tomorrow's.
    #[must_use]
    pub fn days(&self) -> Vec<String> {
        let t = self.t + 1;
        [t, t + 86_400]
            .iter()
            .filter_map(|t| {
                time::OffsetDateTime::from_unix_timestamp(*t)
                    .ok()
                    .and_then(|i| flexpool_core::BusinessDay::containing(i).ok())
                    .map(|d| d.date().to_string())
            })
            .collect()
    }

    /// Steps every second up to and including `t`.
    pub fn run_to(&mut self, t: i64) {
        while self.t < t {
            self.tick();
        }
    }

    /// One second.
    pub fn tick(&mut self) {
        let t = self.t + 1;
        self.run_scheduled(self.t);
        self.t = t;
        let measured = self.plant.step(t, &self.faults);
        let mut targets = BTreeMap::new();
        for g in &self.groups {
            if let Some((_, q)) = self.held.quarter(&g.id, t)
                && let Some(kw) = self.trace.kw(&g.id, t, q.afrr_pos_kw, q.afrr_neg_kw)
            {
                targets.insert(g.id.clone(), kw);
            }
        }
        let step = self.controller.step(t, &self.held, &targets, &measured);
        self.plant.command(&step.setpoints);
        self.measured = measured;
        for e in &step.events {
            self.record(e);
        }
        match self.archive.write(&step.rows) {
            Ok(closed) => {
                for c in closed {
                    self.append("archive-closed", &c);
                    self.note(
                        t,
                        "archive-closed",
                        Some(c.group.clone()),
                        format!("{} closed: {} rows, {}", c.day, c.rows, short(&c.sha256)),
                    );
                }
            }
            Err(e) => tracing::error!(error = %e, "the archive is not writable"),
        }
        for row in step.rows {
            let entry = self.since.entry(row.group.clone()).or_insert((row.mode, t));
            if entry.0 != row.mode {
                *entry = (row.mode, t);
            }
            self.pending
                .entry(row.group.clone())
                .or_default()
                .push(Second {
                    t,
                    target_kw: row.target_kw,
                    setpoint_kw: row.setpoint_kw,
                    low_kw: row.low_kw,
                    high_kw: row.high_kw,
                    reserve_kw: row.reserve_kw,
                    band: row.band,
                });
            let shown = self.shown.entry(row.group.clone()).or_default();
            shown.push_back(row);
            while shown.len() > SHOWN_S {
                shown.pop_front();
            }
        }
        self.held.prune(t);
    }

    fn record(&mut self, e: &Event) {
        let (kind, group, text) = event_text(e);
        let t = match e {
            Event::SetpointLost { t, .. }
            | Event::SetpointBack { t, .. }
            | Event::ManualSet { t, .. }
            | Event::ManualEnded { t, .. }
            | Event::PlanExpired { t, .. } => *t,
            Event::Quarter(q) => q.start,
        };
        match e {
            // The quarter with its aFRR energy is the provider's record against the TSO's
            // settlement: journaled, and applied on every node (035-afrr-energy/SR-003).
            Event::Quarter(q) => self.append("quarter-closed", q),
            _ => self.append(&kind, e),
        }
        self.note(t, &kind, group, text);
    }

    /// A person's manual setpoint on the TSO's instruction (PQ conditions 3.2.1), checked and
    /// made a fact: it takes effect when the node has journaled it and applies it.
    ///
    /// # Errors
    /// Why it is refused.
    pub fn manual(
        &self,
        group: &str,
        mw: f64,
        by: &str,
        reason: &str,
    ) -> Result<Fact, ManualError> {
        let reason = reason.trim();
        if reason.is_empty() {
            return Err(ManualError::NoReason);
        }
        if reason.chars().count() > 500 {
            return Err(ManualError::ReasonTooLong);
        }
        if !mw.is_finite() || mw.abs() > 10_000.0 {
            return Err(ManualError::NotMw);
        }
        #[expect(clippy::cast_possible_truncation, reason = "bounded above")]
        let kw = (mw * 1000.0).round() as i64;
        self.controller
            .may_set_manual(group, kw)
            .map_err(ManualError::Refused)?;
        fact(&Event::ManualSet {
            group: group.to_owned(),
            t: self.t,
            kw,
            by: by.to_owned(),
            reason: reason.to_owned(),
        })
    }

    /// A person's end of a manual setpoint, checked and made a fact.
    ///
    /// # Errors
    /// Why it is refused.
    pub fn end(&self, group: &str, by: &str) -> Result<Fact, ManualError> {
        match self.controller.mode(group) {
            None => Err(ManualError::Refused(
                flexpool_rt::ManualRefusal::UnknownGroup,
            )),
            Some((_, None)) => Err(ManualError::Refused(flexpool_rt::ManualRefusal::NoneSet)),
            Some((_, Some(_))) => fact(&Event::ManualEnded {
                group: group.to_owned(),
                t: self.t,
                why: by.to_owned(),
            }),
        }
    }

    /// The report since the last one, and its signature (033-afrr-loop/SR-006).
    pub fn report(&mut self, wall_ms: u64) -> (Vec<u8>, String) {
        let seq = wall_ms.max(self.last_seq + 1);
        self.last_seq = seq;
        let groups = self
            .groups
            .iter()
            .map(|g| {
                let last = self.shown.get(&g.id).and_then(VecDeque::back);
                let (mode, since) = self
                    .since
                    .get(&g.id)
                    .copied()
                    .unwrap_or((Mode::NoPlan, self.t));
                GroupReport {
                    id: g.id.clone(),
                    mode,
                    since,
                    manual: self.controller.mode(&g.id).and_then(|(_, m)| m.cloned()),
                    afrr_pos_kw: last.map_or(0, |r| r.afrr_pos_kw),
                    afrr_neg_kw: last.map_or(0, |r| r.afrr_neg_kw),
                    quarters: self
                        .quarters
                        .get(&g.id)
                        .map(|q| q.values().cloned().collect())
                        .unwrap_or_default(),
                    seconds: self.pending.remove(&g.id).unwrap_or_default(),
                }
            })
            .collect();
        let report = Report {
            core: self.id.clone(),
            node: self.node,
            voters: u64::try_from(self.voter_count()).unwrap_or(u64::MAX),
            reachable: u64::try_from(self.reachable.unwrap_or(1)).unwrap_or(u64::MAX),
            seq,
            t: self.t,
            journal_head: self.head.to_string(),
            planning_contact: self.planning_contact,
            plans: self.plan_refs(),
            groups,
            events: std::mem::take(&mut self.pending_events),
        };
        let body = serde_json::to_vec(&report).unwrap_or_default();
        let signature = self.signing_key.sign(REPORT_CONTEXT, &body).to_string();
        (body, signature)
    }

    fn plan_refs(&self) -> Vec<PlanRef> {
        self.held
            .iter()
            .map(|a| PlanRef {
                day: a.plan.day.clone(),
                digest: a.digest.clone(),
                issued_at: a.plan.issued_at.unix_timestamp(),
                valid_until: a.plan.valid_until.unix_timestamp(),
            })
            .collect()
    }

    /// What the status page shows.
    #[must_use]
    pub fn status(&self) -> Status {
        let units_of = |g: &GroupDef| g.units();
        Status {
            core: self.id.clone(),
            t: self.t,
            node: self.node,
            voters: self.voter_count(),
            leading: self.leading,
            leader: self.leader,
            reachable: self.reachable,
            configured: self.configured.clone(),
            group: self.group.clone(),
            journal_head: self.head.to_string(),
            journal_records: self.head.seq,
            timeout_s: self.controller.timeout_s(),
            planning_contact: self.planning_contact,
            planning_trouble: self.planning_trouble.clone(),
            last_refusal: self
                .last_refusal
                .as_ref()
                .map(|(t, d, r)| (*t, format!("{r} ({})", short(d)))),
            plans: self.plan_refs(),
            groups: self
                .groups
                .iter()
                .map(|g| {
                    let shown = self.shown.get(&g.id);
                    let last = shown.and_then(VecDeque::back).cloned();
                    let (mode, since) = self
                        .since
                        .get(&g.id)
                        .copied()
                        .unwrap_or((Mode::NoPlan, self.t));
                    GroupStatus {
                        id: g.id.clone(),
                        name: g.name.clone(),
                        mode,
                        since,
                        manual: self.controller.mode(&g.id).and_then(|(_, m)| m.cloned()),
                        units: units_of(g),
                        last,
                        quarter: self
                            .quarters
                            .get(&g.id)
                            .and_then(|q| q.values().next_back().cloned()),
                        recent: shown
                            .map(|s| {
                                s.iter()
                                    .map(|r| Recent {
                                        setpoint_kw: r.setpoint_kw,
                                        low_kw: r.low_kw,
                                        high_kw: r.high_kw,
                                        reserve_kw: r.reserve_kw,
                                        band: r.band,
                                    })
                                    .collect()
                            })
                            .unwrap_or_default(),
                    }
                })
                .collect(),
            events: self.events.iter().rev().cloned().collect(),
        }
    }

    /// Whether any plan is held: until one is, the sandbox clock waits.
    #[must_use]
    pub fn holds_plan(&self) -> bool {
        self.held.iter().next().is_some()
    }

    /// The plan held for `day`.
    #[must_use]
    pub fn held(&self, day: &str) -> Option<&Plan> {
        self.held.get(day).map(|a| &a.plan)
    }

    /// The journal's records of `kind`, oldest first (for tests and the status page).
    ///
    /// # Errors
    /// The journal cannot be read.
    pub fn facts(&self, kind: &str) -> Result<Vec<serde_json::Value>, String> {
        let journal = Journal::open_read_only(&self.journal_dir).map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for r in journal.records().map_err(|e| e.to_string())? {
            let r = r.map_err(|e| e.to_string())?;
            if r.kind() == kind {
                out.push(r.json::<serde_json::Value>().map_err(|e| e.to_string())?);
            }
        }
        Ok(out)
    }
}

fn fact(e: &Event) -> Result<Fact, ManualError> {
    let kind = event_text(e).0;
    Fact::json(kind, e).map_err(|_| ManualError::NotJournaled)
}

fn short(digest: &str) -> String {
    digest
        .trim_start_matches("sha256:")
        .chars()
        .take(12)
        .collect()
}

/// What the status page shows.
#[derive(Debug, Clone, Serialize)]
pub struct Status {
    /// The core's name.
    pub core: String,
    /// Its clock, Unix seconds.
    pub t: i64,
    /// This node's id.
    pub node: u64,
    /// The voters of its group.
    pub voters: usize,
    /// Whether this node leads.
    pub leading: bool,
    /// The leading node, if one is known.
    pub leader: Option<u64>,
    /// On the leader, the voters it reaches, itself included: below a majority + 1 the group
    /// has no spare.
    pub reachable: Option<usize>,
    /// The voters `cluster.peers` names.
    pub configured: Vec<u64>,
    /// The voters the group committed; empty until this node knows them.
    pub group: Vec<u64>,
    /// Its journal's head.
    pub journal_head: String,
    /// Records in it.
    pub journal_records: u64,
    /// The setpoint timeout, seconds.
    pub timeout_s: i64,
    /// The core's clock at the last answer of the planning plane.
    pub planning_contact: Option<i64>,
    /// Since when, and why, the planning plane cannot be reached.
    pub planning_trouble: Option<(i64, String)>,
    /// The last plan refused, and why.
    pub last_refusal: Option<(i64, String)>,
    /// The plans held.
    pub plans: Vec<PlanRef>,
    /// The reserve groups.
    pub groups: Vec<GroupStatus>,
    /// Recent events, newest first.
    pub events: Vec<ReportEvent>,
}

/// A reserve group on the status page.
#[derive(Debug, Clone, Serialize)]
pub struct GroupStatus {
    /// The reserve group.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its mode.
    pub mode: Mode,
    /// Since, Unix seconds.
    pub since: i64,
    /// The manual setpoint in force.
    pub manual: Option<flexpool_rt::Manual>,
    /// Its technical units, in the order of `last.units_kw`.
    pub units: Vec<String>,
    /// The last second.
    pub last: Option<Row>,
    /// The last quarter judged.
    pub quarter: Option<QuarterVerdict>,
    /// The last seconds, oldest first.
    pub recent: Vec<Recent>,
}

/// One second for the chart.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Recent {
    /// Reserve setpoint, kW.
    pub setpoint_kw: i64,
    /// Corridor, kW.
    pub low_kw: i64,
    /// Corridor, kW.
    pub high_kw: i64,
    /// Measured reserve, kW.
    pub reserve_kw: Option<i64>,
    /// The judgement.
    pub band: Option<Band>,
}

/// Why a manual setpoint is not taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManualError {
    /// No reason given.
    NoReason,
    /// A reason longer than 500 characters.
    ReasonTooLong,
    /// Not a number of MW.
    NotMw,
    /// The controller refused it.
    Refused(flexpool_rt::ManualRefusal),
    /// This node stands by: the leading node, if one is known, takes it.
    Standby(Option<u64>),
    /// The group did not commit it (the leader lost its lease meanwhile).
    NotJournaled,
}

impl ManualError {
    /// A stable code, for a form to say it in its own language.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        use flexpool_rt::ManualRefusal as R;
        match self {
            Self::NoReason => "no-reason",
            Self::ReasonTooLong => "reason-too-long",
            Self::NotMw => "not-mw",
            Self::Refused(R::UnknownGroup) => "unknown-group",
            Self::Refused(R::TsoPresent) => "tso-present",
            Self::Refused(R::NoAward) => "no-award",
            Self::Refused(R::NoneSet) => "none-set",
            Self::Refused(R::BeyondAward(..)) => "beyond-award",
            Self::Standby(_) => "standby",
            Self::NotJournaled => "not-journaled",
        }
    }
}

impl std::fmt::Display for ManualError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoReason => f.write_str("a reason is required: whose instruction, when"),
            Self::ReasonTooLong => f.write_str("the reason is longer than 500 characters"),
            Self::NotMw => f.write_str("mw must be a number of MW"),
            Self::Refused(r) => r.fmt(f),
            Self::Standby(Some(l)) => write!(f, "this node stands by: node {l} leads and takes it"),
            Self::Standby(None) => f.write_str("this node stands by and no node leads now"),
            Self::NotJournaled => {
                f.write_str("the group did not journal it: the leader changed; try again")
            }
        }
    }
}

/// Node ids as people read them: `1, 2, 4`.
#[must_use]
pub fn ids(ids: &[u64]) -> String {
    ids.iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}
