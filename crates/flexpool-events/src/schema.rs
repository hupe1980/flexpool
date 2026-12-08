//! The committed JSON Schema (draft 2020-12) of each type's `data`, as published at its
//! `dataschema` URI.

use crate::EventType;

/// The schema `t`'s `data` follows; its `$id` is [`EventType::dataschema`].
#[must_use]
pub fn schema(t: EventType) -> &'static str {
    match t.as_str() {
        "de.flexpool.alarm.raised" => include_str!("../schemas/v1/de.flexpool.alarm.raised.json"),
        _ => include_str!("../schemas/v1/de.flexpool.alarm.cleared.json"),
    }
}
