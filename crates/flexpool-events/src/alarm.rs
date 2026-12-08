//! The `data` of `de.flexpool.alarm.raised` and `de.flexpool.alarm.cleared`.

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::{ALARM_CLEARED, ALARM_RAISED, EventType};

/// A text in German and English.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Text {
    /// German.
    pub de: String,
    /// English.
    pub en: String,
}

/// An alarm as paged: closed, like its schema. It names a pool, a connection or an asset by id,
/// never a person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Alarm {
    /// `<rule>/<subject>`, such as `alarm.asset-offline/bess-kiel-1`; also the subject.
    pub alarm: String,
    /// 1 (act now) to 3.
    pub priority: u8,
    /// What is wrong.
    pub title: Text,
    /// What to do.
    pub action: Text,
    /// Within how many minutes a person should respond.
    pub respond_minutes: u32,
    /// When the condition began (written in UTC).
    #[serde(with = "time::serde::rfc3339")]
    pub since: OffsetDateTime,
    /// How many assets the alarm covers.
    pub affected: u32,
    /// The alarm in the operator desk, when the desk's URL is configured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

/// A payload of one or more flexpool types.
pub trait Payload: Serialize + for<'de> Deserialize<'de> {
    /// The types whose `data` this is.
    const TYPES: &'static [EventType];
}

impl Payload for Alarm {
    const TYPES: &'static [EventType] = &[ALARM_RAISED, ALARM_CLEARED];
}
