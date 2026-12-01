//! Alarms for flexpool.
//!
//! The alarm philosophy lives in the rule pack (`rules/alarms.toml`): alarm types with priority,
//! delays, cause, consequence and operator action, and the targets the alarm system is measured
//! against. This crate turns conditions into alarms and operator actions into a record:
//!
//! - [`Engine`] is event-sourced: [`Engine::evaluate`] and the actions only *produce*
//!   [`Record`]s; [`Engine::apply`] is the one place state changes, so replaying a journal after a
//!   restart gives exactly the state that was lost.
//! - [`Journal`] chains every record to its predecessor with SHA-256; [`verify`] names the first
//!   altered, removed, inserted or reordered line.
//! - [`Obligations`] folds what the outbox owes its receivers (`owed`, `delivered`, `failed`):
//!   ids, digests and receiver keys only, never the bytes.
//! - [`handover`] and [`kpis`] read the records.
//!
//! No I/O, no clock: callers pass `now` (Unix seconds) and persist the records.

mod engine;
mod journal;
mod outbox;
mod report;

pub use engine::{
    Action, Alarm, AlarmState, Condition, Definitions, DeliveryError, Engine, Halt, MAX_NOTE,
    MAX_REASON, Refusal, Shelved, Sink, alarm_id,
};
pub use journal::{Body, GENESIS, Journal, Kind, MAX_RECORDS, Record, VerifyError, verify};
pub use outbox::{Conflict, Obligation, Obligations, Outcome};
pub use report::{Handover, Kpis, TopAlarm, handover, kpis};
