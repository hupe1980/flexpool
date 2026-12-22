//! The alarm engine: conditions and operator actions in, records out; `apply` folds records into
//! state. ISA-18.2 states, simplified: active-unacknowledged → active-acknowledged → normal;
//! active-unacknowledged → returned-unacknowledged → normal on acknowledgement; shelving is an
//! overlay with an expiry.

use std::collections::BTreeMap;

use flexpool_rules::{AlarmDef, RuleBook};
use serde::Serialize;
use time::Date;

use crate::journal::{Body, Journal, Kind, Record};
use crate::outbox::{Conflict, Obligations};

/// Longest note, characters (SR-008).
pub const MAX_NOTE: usize = 2_000;
/// Longest shelving reason, characters (SR-004).
pub const MAX_REASON: usize = 500;
/// Longest Fahrplan record (a nomination handed over, an answer), characters.
pub const MAX_FAHRPLAN: usize = 64_000;

/// The alarm id for `rule` and `subject`: `<rule>/<subject>`.
#[must_use]
pub fn alarm_id(rule: &str, subject: &str) -> String {
    format!("{rule}/{subject}")
}

/// Where an alarm stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum AlarmState {
    /// Active, nobody acknowledged it yet.
    ActiveUnacknowledged,
    /// Active and acknowledged.
    ActiveAcknowledged,
    /// Its condition cleared before anyone acknowledged it.
    ReturnedUnacknowledged,
}

/// A shelving.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Shelved {
    /// Since, Unix seconds.
    pub since: i64,
    /// Until, Unix seconds.
    pub until: i64,
    /// Who.
    pub by: String,
    /// Why.
    pub reason: String,
}

/// One alarm.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Alarm {
    /// `<rule>/<subject>`.
    pub id: String,
    /// The alarm type.
    pub rule: String,
    /// The connection, asset or pool.
    pub subject: String,
    /// 1 high, 2 medium, 3 low.
    pub priority: u8,
    /// State.
    pub state: AlarmState,
    /// Raised at, Unix seconds.
    pub raised_at: i64,
    /// Cleared at (returned unacknowledged).
    pub cleared_at: Option<i64>,
    /// Acknowledged by.
    pub acknowledged_by: Option<String>,
    /// Acknowledged at.
    pub acknowledged_at: Option<i64>,
    /// Shelving, if shelved.
    pub shelved: Option<Shelved>,
    /// Assets affected (a connection's assets; 1 otherwise).
    pub affected: u32,
}

/// A condition that holds now: `rule` applies to `subject` since `since`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Condition {
    /// The alarm type.
    pub rule: String,
    /// The connection, asset or pool.
    pub subject: String,
    /// When the condition began, Unix seconds.
    pub since: i64,
    /// Assets affected.
    pub affected: u32,
}

/// The alarm types and limits in force on a day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Definitions {
    /// Alarm types by rule id.
    pub alarms: BTreeMap<String, AlarmDef>,
    /// Longest shelving, seconds.
    pub shelve_max: u32,
    /// Target: count per window seconds.
    pub target: (u32, u32),
    /// Flood: count per window seconds.
    pub flood: (u32, u32),
    /// Chattering: raises per window seconds.
    pub chattering: (u32, u32),
    /// Standing after, seconds.
    pub standing: u32,
}

/// The alarm types this engine knows how to detect.
pub const RULES: [&str; 9] = [
    "alarm.pool-availability",
    "alarm.delivery-deviation",
    "alarm.connection-down",
    "alarm.asset-implausible",
    "alarm.asset-offline",
    "alarm.asset-stale",
    "alarm.rt-setpoint-lost",
    "alarm.rt-plan-expired",
    "alarm.rt-silent",
];

impl Definitions {
    /// The definitions in force on `day`.
    ///
    /// # Errors
    /// The first rule missing on that day.
    pub fn from_book(book: &RuleBook, day: Date) -> Result<Self, String> {
        let mut alarms = BTreeMap::new();
        for rule in RULES {
            let (def, _) = book.alarm(rule, day).map_err(|e| e.to_string())?;
            alarms.insert(rule.to_owned(), def.clone());
        }
        let rate = |r: &str| {
            book.rate(r, day)
                .map(|(c, w, _)| (c, w))
                .map_err(|e| e.to_string())
        };
        let secs = |r: &str| {
            book.seconds(r, day)
                .map(|(s, _)| s)
                .map_err(|e| e.to_string())
        };
        Ok(Self {
            alarms,
            shelve_max: secs("alarm.shelve-max")?,
            target: rate("alarm.target-rate")?,
            flood: rate("alarm.flood")?,
            chattering: rate("alarm.chattering")?,
            standing: secs("alarm.standing")?,
        })
    }
}

/// Why an operator action was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// No such alarm.
    #[error("no alarm {0}")]
    NotFound(String),
    /// The alarm is not active.
    #[error("alarm {0} is not active")]
    NotActive(String),
    /// A text is empty, too long or has control characters.
    #[error("{0}")]
    Text(String),
    /// The shelving is longer than allowed.
    #[error("shelving is limited to {0} minutes")]
    TooLong(u32),
    /// The journal could not be written; nothing changed.
    #[error("the journal could not be written, nothing changed: {0}")]
    Storage(String),
}

/// An operator action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Acknowledge an alarm.
    Acknowledge(String),
    /// Shelve an alarm for minutes with a reason.
    Shelve {
        /// Alarm id.
        alarm: String,
        /// Minutes.
        minutes: u32,
        /// Why.
        reason: String,
    },
    /// Take an alarm off the shelf.
    Unshelve(String),
    /// A note for the handover.
    Note(String),
    /// Accept the handover.
    AcceptHandover,
    /// A PQ rehearsal with its system-written description (032).
    Rehearsed(String),
    /// A trading event of the book: a release or withdrawal with its system-written text, or
    /// a halt or resume with the trader's reason.
    Trading {
        /// [`Kind::Released`], [`Kind::ReleasedIda1`] to [`Kind::ReleasedIda3`],
        /// [`Kind::ReleasedBalancing`], [`Kind::Withdrawn`], [`Kind::Halted`], [`Kind::Resumed`],
        /// [`Kind::Nominated`] or [`Kind::Answered`].
        kind: Kind,
        /// The reason or the release's description.
        text: String,
    },
}

/// Why an outbox record was not written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DeliveryError {
    /// It contradicts what the journal holds.
    #[error("{0}")]
    Conflict(Conflict),
    /// The journal could not be written; nothing changed.
    #[error("the journal could not be written, nothing changed: {0}")]
    Storage(String),
}

/// Trading is halted (the kill switch, 009) — folded from the journal.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Halt {
    /// Since, Unix seconds.
    pub since: i64,
    /// Who halted.
    pub by: String,
    /// Why.
    pub reason: String,
}

/// Checks a free text: not blank, at most `max` characters, no control characters but newline.
fn clean(what: &str, text: &str, max: usize) -> Result<String, Refusal> {
    if text.trim().is_empty() {
        return Err(Refusal::Text(format!("{what} must not be empty")));
    }
    if text.chars().count() > max {
        return Err(Refusal::Text(format!(
            "{what} is longer than {max} characters"
        )));
    }
    if text.chars().any(|c| c.is_control() && c != '\n') {
        return Err(Refusal::Text(format!(
            "{what} must not contain control characters"
        )));
    }
    Ok(text.to_owned())
}

/// Where a record goes before it counts — the caller's journal file. A failed write refuses the
/// change: memory never runs ahead of the file (an unreadable journal would stop the daemon).
pub type Sink<'a> = &'a mut dyn FnMut(&Record) -> Result<(), String>;

/// The alarm engine: alarms, shelvings, the journal, and what is needed to clear and date on time.
#[derive(Debug, Clone, Default)]
pub struct Engine {
    alarms: BTreeMap<String, Alarm>,
    /// Shelvings by alarm id, until they end — also while the alarm itself is gone (chattering).
    shelves: BTreeMap<String, Shelved>,
    /// When each alarm last cleared; a new raise is never dated before it.
    last_clear: BTreeMap<String, i64>,
    /// When an active alarm's condition was first seen absent (not journaled: re-seen after restart).
    absent: BTreeMap<String, i64>,
    /// No raise is dated before this: what happened before the engine watched is not known exactly.
    observing_since: Option<i64>,
    /// The kill switch: kept as state so it survives records leaving the in-memory window.
    halt: Option<Halt>,
    /// What the outbox owes its receivers: kept as state, so an obligation outlives the
    /// in-memory window of the journal.
    obligations: Obligations,
    journal: Journal,
}

impl Engine {
    /// An engine rebuilt from journal records (already verified), oldest first.
    #[must_use]
    pub fn replay(records: Vec<Record>) -> Self {
        let mut e = Self::default();
        for r in records {
            e.journal.push(r.clone());
            e.apply(&r);
        }
        e
    }

    /// Dates no raise before `t`: the instant the engine started watching (start-up, scenario start).
    pub fn observe_from(&mut self, t: i64) {
        self.observing_since = Some(t);
    }

    /// What the outbox owes its receivers.
    #[must_use]
    pub const fn obligations(&self) -> &Obligations {
        &self.obligations
    }

    /// Records an outbox fact (`owed`, `delivered`, `failed`) written by the daemon, not by an
    /// operator. Checked first: an id keeps its digest, an outcome answers what is owed.
    ///
    /// # Errors
    /// The [`Conflict`], or the sink's error when the journal cannot be written.
    pub fn record_delivery(&mut self, body: Body, sink: Sink<'_>) -> Result<Record, DeliveryError> {
        if !body.kind.is_some_and(Kind::is_delivery) {
            return Err(DeliveryError::Conflict(Conflict::Malformed(
                "not an outbox kind",
            )));
        }
        self.obligations
            .check(&body)
            .map_err(DeliveryError::Conflict)?;
        self.record(body, sink).map_err(DeliveryError::Storage)
    }

    /// Whether trading is halted, by whom and why.
    #[must_use]
    pub const fn halt(&self) -> Option<&Halt> {
        self.halt.as_ref()
    }

    /// The alarms, by id.
    pub fn alarms(&self) -> impl Iterator<Item = &Alarm> {
        self.alarms.values()
    }

    /// One alarm.
    #[must_use]
    pub fn alarm(&self, id: &str) -> Option<&Alarm> {
        self.alarms.get(id)
    }

    /// The journal.
    #[must_use]
    pub fn journal(&self) -> &Journal {
        &self.journal
    }

    fn record(&mut self, body: Body, sink: Sink<'_>) -> Result<Record, String> {
        let r = self.journal.next(body);
        sink(&r)?;
        self.journal.push(r.clone());
        self.apply(&r);
        Ok(r)
    }

    /// Folds one record into the state — the only place state changes.
    pub fn apply(&mut self, r: &Record) {
        let b = &r.body;
        match b.kind {
            Some(Kind::Halted) => {
                self.halt = Some(Halt {
                    since: b.at,
                    by: b.who.clone().unwrap_or_default(),
                    reason: b.text.clone().unwrap_or_default(),
                });
            }
            Some(Kind::Resumed) => self.halt = None,
            Some(Kind::Owed | Kind::Delivered | Kind::Failed) => self.obligations.apply(r),
            _ => {}
        }
        let Some(id) = b.alarm.clone() else { return };
        match b.kind {
            Some(Kind::Raised) => {
                let (rule, subject) = id.split_once('/').unwrap_or((id.as_str(), ""));
                let alarm = Alarm {
                    id: id.clone(),
                    rule: rule.to_owned(),
                    subject: subject.to_owned(),
                    priority: b.priority.unwrap_or(3),
                    state: AlarmState::ActiveUnacknowledged,
                    raised_at: b.at,
                    cleared_at: None,
                    acknowledged_by: None,
                    acknowledged_at: None,
                    shelved: self.shelves.get(&id).cloned(),
                    affected: b.affected.unwrap_or(1),
                };
                self.alarms.insert(id.clone(), alarm);
                self.absent.remove(&id);
            }
            Some(Kind::Cleared) => {
                self.absent.remove(&id);
                self.last_clear.insert(id.clone(), b.at);
                let remove = match self.alarms.get_mut(&id) {
                    // Nobody needs to acknowledge what was never shown, nor what was acknowledged.
                    Some(a) if a.shelved.is_some() || a.state == AlarmState::ActiveAcknowledged => {
                        true
                    }
                    Some(a) => {
                        a.state = AlarmState::ReturnedUnacknowledged;
                        a.cleared_at = Some(b.at);
                        false
                    }
                    None => false,
                };
                if remove {
                    self.alarms.remove(&id);
                }
            }
            Some(Kind::Acknowledged) => {
                let remove = match self.alarms.get_mut(&id) {
                    Some(a) if a.state == AlarmState::ReturnedUnacknowledged => true,
                    Some(a) => {
                        a.state = AlarmState::ActiveAcknowledged;
                        a.acknowledged_by.clone_from(&b.who);
                        a.acknowledged_at = Some(b.at);
                        false
                    }
                    None => false,
                };
                if remove {
                    self.alarms.remove(&id);
                }
            }
            Some(Kind::Shelved) => {
                let shelf = Shelved {
                    since: b.at,
                    until: b.until.unwrap_or(b.at),
                    by: b.who.clone().unwrap_or_default(),
                    reason: b.text.clone().unwrap_or_default(),
                };
                if let Some(a) = self.alarms.get_mut(&id) {
                    a.shelved = Some(shelf.clone());
                }
                self.shelves.insert(id, shelf);
            }
            Some(Kind::Unshelved | Kind::Returned) => {
                self.shelves.remove(&id);
                if let Some(a) = self.alarms.get_mut(&id) {
                    a.shelved = None;
                }
            }
            Some(
                Kind::Owed
                | Kind::Delivered
                | Kind::Failed
                | Kind::Note
                | Kind::HandoverAccepted
                | Kind::Released
                | Kind::ReleasedIda1
                | Kind::ReleasedIda2
                | Kind::ReleasedIda3
                | Kind::ReleasedBalancing
                | Kind::Withdrawn
                | Kind::Halted
                | Kind::Resumed
                | Kind::Nominated
                | Kind::Answered
                | Kind::PqRehearsal,
            )
            | None => {}
        }
    }

    /// [`Engine::evaluate_into`] without a journal file (tests, the sandbox).
    pub fn evaluate(
        &mut self,
        defs: &Definitions,
        now: i64,
        conditions: &[Condition],
    ) -> Vec<Record> {
        self.evaluate_into(defs, now, conditions, &mut |_| Ok(()))
            .unwrap_or_default()
    }

    /// Evaluates the conditions holding at `now`; each record is handed to `sink` before it counts.
    ///
    /// An alarm is raised once its condition lasted the on-delay — dated `since + delay`, but never
    /// before its last clear nor before the engine started watching — and cleared once absent for
    /// the off-delay. There is at most one alarm per rule and subject (SR-007). A shelving ends by
    /// itself when its time is up, whether or not the alarm is active then.
    ///
    /// # Errors
    /// The sink's error; records before it were written and count, none after it.
    pub fn evaluate_into(
        &mut self,
        defs: &Definitions,
        now: i64,
        conditions: &[Condition],
        sink: Sink<'_>,
    ) -> Result<Vec<Record>, String> {
        let mut out = Vec::new();
        let mut present = std::collections::BTreeSet::new();
        for c in conditions {
            let Some(def) = defs.alarms.get(&c.rule) else {
                continue;
            };
            let id = alarm_id(&c.rule, &c.subject);
            present.insert(id.clone());
            self.absent.remove(&id);
            let due = c.since + i64::from(def.on_delay_secs);
            match self.alarms.get_mut(&id) {
                Some(a) if a.state != AlarmState::ReturnedUnacknowledged => {
                    a.affected = c.affected; // live detail, not a transition
                }
                _ if now >= due => {
                    let floor = self
                        .last_clear
                        .get(&id)
                        .copied()
                        .max(self.observing_since)
                        .unwrap_or(i64::MIN);
                    out.push(self.record(
                        Body {
                            at: due.max(floor).min(now),
                            kind: Some(Kind::Raised),
                            alarm: Some(id),
                            priority: Some(def.priority),
                            affected: Some(c.affected),
                            ..Body::default()
                        },
                        sink,
                    )?);
                }
                _ => {}
            }
        }
        let active: Vec<(String, String)> = self
            .alarms
            .values()
            .filter(|a| a.state != AlarmState::ReturnedUnacknowledged && !present.contains(&a.id))
            .map(|a| (a.id.clone(), a.rule.clone()))
            .collect();
        for (id, rule) in active {
            let off = defs
                .alarms
                .get(&rule)
                .map_or(0, |d| i64::from(d.off_delay_secs));
            let since = *self.absent.entry(id.clone()).or_insert(now);
            if now - since >= off {
                out.push(self.record(
                    Body {
                        at: now,
                        kind: Some(Kind::Cleared),
                        alarm: Some(id),
                        ..Body::default()
                    },
                    sink,
                )?);
            }
        }
        let returning: Vec<(String, i64)> = self
            .shelves
            .iter()
            .filter(|(_, s)| s.until <= now)
            .map(|(id, s)| (id.clone(), s.until))
            .collect();
        for (id, until) in returning {
            out.push(self.record(
                Body {
                    at: until,
                    kind: Some(Kind::Returned),
                    alarm: Some(id),
                    ..Body::default()
                },
                sink,
            )?);
        }
        Ok(out)
    }

    /// [`Engine::act_into`] without a journal file (tests).
    ///
    /// # Errors
    /// See [`Engine::act_into`].
    pub fn act(
        &mut self,
        defs: &Definitions,
        who: &str,
        now: i64,
        action: Action,
    ) -> Result<Option<Record>, Refusal> {
        self.act_into(defs, who, now, action, &mut |_| Ok(()))
    }

    /// Carries out an operator action by `who` at `now`; the record goes to `sink` before it counts.
    /// `Ok(None)`: nothing to do (idempotent).
    ///
    /// # Errors
    /// [`Refusal`] for an unknown or inactive alarm, a bad text, a too-long shelving, or a journal
    /// that cannot be written.
    pub fn act_into(
        &mut self,
        defs: &Definitions,
        who: &str,
        now: i64,
        action: Action,
        sink: Sink<'_>,
    ) -> Result<Option<Record>, Refusal> {
        let body = |kind, alarm: Option<String>| Body {
            at: now,
            kind: Some(kind),
            alarm,
            who: Some(who.to_owned()),
            ..Body::default()
        };
        let body = match action {
            Action::Acknowledge(id) => {
                let a = self
                    .alarms
                    .get(&id)
                    .ok_or_else(|| Refusal::NotFound(id.clone()))?;
                if a.state == AlarmState::ActiveAcknowledged {
                    return Ok(None);
                }
                body(Kind::Acknowledged, Some(id))
            }
            Action::Shelve {
                alarm,
                minutes,
                reason,
            } => {
                let a = self
                    .alarms
                    .get(&alarm)
                    .ok_or_else(|| Refusal::NotFound(alarm.clone()))?;
                if a.state == AlarmState::ReturnedUnacknowledged {
                    return Err(Refusal::NotActive(alarm));
                }
                let reason = clean("the reason", &reason, MAX_REASON)?;
                let max = defs.shelve_max / 60;
                if minutes == 0 || minutes > max {
                    return Err(Refusal::TooLong(max));
                }
                Body {
                    text: Some(reason),
                    until: Some(now + i64::from(minutes) * 60),
                    ..body(Kind::Shelved, Some(alarm))
                }
            }
            Action::Unshelve(id) => {
                if !self.shelves.contains_key(&id) {
                    return if self.alarms.contains_key(&id) {
                        Ok(None)
                    } else {
                        Err(Refusal::NotFound(id))
                    };
                }
                body(Kind::Unshelved, Some(id))
            }
            Action::Note(text) => {
                let text = clean("a note", &text, MAX_NOTE)?;
                Body {
                    text: Some(text),
                    ..body(Kind::Note, None)
                }
            }
            Action::AcceptHandover => body(Kind::HandoverAccepted, None),
            Action::Rehearsed(text) => Body {
                text: Some(clean("the rehearsal", &text, MAX_NOTE)?),
                ..body(Kind::PqRehearsal, None)
            },
            Action::Trading { kind, text } => {
                let text = match kind {
                    Kind::Halted | Kind::Resumed => clean("the reason", &text, MAX_REASON)?,
                    Kind::Released
                    | Kind::ReleasedIda1
                    | Kind::ReleasedIda2
                    | Kind::ReleasedIda3
                    | Kind::ReleasedBalancing
                    | Kind::Withdrawn => clean("the release", &text, MAX_NOTE)?,
                    Kind::Nominated | Kind::Answered => {
                        clean("the Fahrplan record", &text, MAX_FAHRPLAN)?
                    }
                    _ => return Err(Refusal::Text(format!("{kind:?} is not a trading event"))),
                };
                match (kind, self.halt.is_some()) {
                    (Kind::Halted, true) | (Kind::Resumed, false) => return Ok(None),
                    _ => {}
                }
                Body {
                    text: Some(text),
                    ..body(kind, None)
                }
            }
        };
        self.record(body, sink).map(Some).map_err(Refusal::Storage)
    }
}
