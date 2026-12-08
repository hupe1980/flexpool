//! The CloudEvents types flexpool sends, and nothing else.
//!
//! Every [`EventType`] is one flexpool puts on the wire under a schema of its own. Each carries
//! its name (`de.flexpool.<aggregate>.<event>`, past tense), the versioned URI of the JSON Schema
//! its `data` follows ([`EventType::dataschema`], no fragment), the lowest classification it is
//! ever sent with ([`EventType::classification`]), and whether an event about one unit in a home
//! is personal data ([`EventType::personal_in_home`]).
//!
//! With default features the crate has no dependency and no `std`. `serde` adds the typed
//! payload ([`alarm::Alarm`]), `envelope` builds and opens the events themselves on
//! cloudevents-kit, and `schema` returns each type's committed JSON Schema.
//!
//! ```
//! use flexpool_events::{ALARM_RAISED, Classification, EventType};
//!
//! let t: EventType = "de.flexpool.alarm.raised".parse().expect("a flexpool type");
//! assert_eq!(t, ALARM_RAISED);
//! assert_eq!(t.classification(), Classification::Internal);
//! assert!(t.dataschema().ends_with("/v1/de.flexpool.alarm.raised.json"));
//! assert!("de.flexpool.alarm.reopened".parse::<EventType>().is_err());
//! ```

#![cfg_attr(not(feature = "serde"), no_std)]
#![forbid(unsafe_code)]

use core::fmt;
use core::str::FromStr;

#[cfg(feature = "serde")]
pub mod alarm;
#[cfg(feature = "envelope")]
pub mod envelope;
#[cfg(feature = "schema")]
pub mod schema;

/// The prefix of every flexpool event type.
pub const PREFIX: &str = "de.flexpool.";

/// Where flexpool publishes its event schemas; each type's `dataschema` is `<SCHEMAS>/<type>.json`.
pub const SCHEMAS: &str = "https://hupe1980.github.io/flexpool/schemas/events/v1";

/// The `dataregulation` value of an event that carries personal data.
pub const GDPR: &str = "GDPR";

/// What an event's data may reveal (the CloudEvents `dataclassification` extension), least to most
/// restricted.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Classification {
    /// Anyone may read it.
    Public,
    /// No person and no price: an alarm about a pool, a site or a connection.
    Internal,
    /// Commercially confidential, or about a person.
    Confidential,
    /// Only named recipients.
    Restricted,
}

impl Classification {
    /// Every level, least restricted first.
    pub const ALL: [Self; 4] = [
        Self::Public,
        Self::Internal,
        Self::Confidential,
        Self::Restricted,
    ];

    /// The attribute value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Internal => "internal",
            Self::Confidential => "confidential",
            Self::Restricted => "restricted",
        }
    }

    /// Parses an attribute value.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.as_str() == s)
    }
}

impl fmt::Display for Classification {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One flexpool event type.
///
/// Only this crate makes one, so an envelope built from an `EventType` names a type that exists.
/// Look one up from the wire with [`str::parse`] or [`find`].
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct EventType {
    name: &'static str,
    dataschema: &'static str,
    classification: Classification,
    personal_in_home: bool,
}

impl EventType {
    /// The CloudEvents `type`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.name
    }

    /// The versioned URI of the schema `data` follows, the CloudEvents `dataschema`. Receivers
    /// select by it, exactly (G2).
    #[must_use]
    pub const fn dataschema(self) -> &'static str {
        self.dataschema
    }

    /// The lowest `dataclassification` an event of this type is sent with. A sender may raise it,
    /// never lower it.
    #[must_use]
    pub const fn classification(self) -> Classification {
        self.classification
    }

    /// Whether an event of this type about one unit or meter in a home is personal data, sent as
    /// `confidential`, `GDPR`, `standard`.
    #[must_use]
    pub const fn personal_in_home(self) -> bool {
        self.personal_in_home
    }
}

impl fmt::Display for EventType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name)
    }
}

/// An alarm was raised: its condition holds. Subject and partition key: the alarm id.
pub const ALARM_RAISED: EventType = EventType {
    name: "de.flexpool.alarm.raised",
    dataschema: "https://hupe1980.github.io/flexpool/schemas/events/v1/de.flexpool.alarm.raised.json",
    classification: Classification::Internal,
    personal_in_home: true,
};

/// An alarm was cleared: its condition no longer holds. Subject and partition key: the alarm id.
pub const ALARM_CLEARED: EventType = EventType {
    name: "de.flexpool.alarm.cleared",
    dataschema: "https://hupe1980.github.io/flexpool/schemas/events/v1/de.flexpool.alarm.cleared.json",
    classification: Classification::Internal,
    personal_in_home: true,
};

/// Every flexpool event type.
pub const ALL: [EventType; 2] = [ALARM_RAISED, ALARM_CLEARED];

/// The type named `name`.
#[must_use]
pub fn find(name: &str) -> Option<EventType> {
    ALL.into_iter().find(|t| t.name == name)
}

/// A `type` that is not one of flexpool's.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct UnknownType;

impl fmt::Display for UnknownType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a flexpool event type")
    }
}

impl core::error::Error for UnknownType {}

impl FromStr for EventType {
    type Err = UnknownType;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        find(s).ok_or(UnknownType)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_type_is_flexpools_and_its_schema_is_versioned_without_a_fragment() {
        for t in ALL {
            assert!(t.as_str().starts_with(PREFIX));
            assert!(t.dataschema().starts_with(SCHEMAS));
            assert!(t.dataschema().ends_with(".json"));
            assert!(t.dataschema().contains(t.as_str()));
            assert!(!t.dataschema().contains('#'));
            assert_eq!(find(t.as_str()), Some(t));
        }
    }

    #[test]
    fn classifications_are_ordered_and_round_trip() {
        assert!(Classification::Internal < Classification::Confidential);
        for c in Classification::ALL {
            assert_eq!(Classification::parse(c.as_str()), Some(c));
        }
        assert_eq!(Classification::parse("secret"), None);
    }
}
