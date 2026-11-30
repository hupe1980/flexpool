//! Every CloudEvent flexpoold emits, in one table, and the one check for every event it
//! receives (conventions CE-1 to CE-8).
//!
//! An envelope is built only by [`envelope`], from a type declared in [`TYPES`] with its
//! `dataschema` and classification, so an undeclared type, a missing schema or a missing
//! classification cannot leave the daemon. Profile mappings (`profiles`) return documents only.
//!
//! | Type | `dataschema` | Classification |
//! |---|---|---|
//! | `de.flexpool.alarm.raised`, `.cleared` | flexpool's own, `…/schemas/events/v1/<type>.json` | `internal`; about a unit in a home: `confidential`, GDPR, `standard` |
//! | `de.flexpool.flex.prognosis.sent` | `urn:open-utility-stack:flex-prognosis:1` | `confidential` |
//! | `de.flexpool.flex.offer.sent` | `urn:open-utility-stack:flex-offer:1` | `confidential` (prices) |
//! | `de.flexpool.erasure.confirmed` | `urn:open-utility-stack:erasure:1#/$defs/Confirmation` | `confidential`, GDPR, `standard` |
//!
//! `source` names the deployment (`events.source`, such as
//! `https://estate.example/tenants/swm/flexpool`), so `source` + `id` is unique (CE-1).

use flexpool_service::trace::Trace;
#[cfg(test)]
use serde_json::json;
use serde_json::{Map, Value};

/// Where flexpool's own closed JSON Schemas are published (`site/static/schemas/events/v1/`).
pub const SCHEMAS: &str = "https://hupe1980.github.io/flexpool/schemas/events/v1";

/// CE-6: what an event's data may reveal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Classification {
    /// No person and no price in it: an alarm about a pool, a site or a connection.
    Internal,
    /// Commercially confidential, no person: offers and their prices.
    Confidential,
    /// About a person, or one unit or meter in a home: `confidential`, `GDPR`, `standard`.
    Personal,
}

impl Classification {
    fn attributes(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Internal => &[("dataclassification", "internal")],
            Self::Confidential => &[("dataclassification", "confidential")],
            Self::Personal => &[
                ("dataclassification", "confidential"),
                ("dataregulation", "GDPR"),
                ("datacategory", "standard"),
            ],
        }
    }
}

/// Where a type's `dataschema` lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Schema {
    /// flexpool's own schema, published at `SCHEMAS/<type>.json`.
    Own,
    /// An Open Utility Stack profile (or one of its documents), by URN.
    Profile(&'static str),
}

/// One declared event type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventType {
    /// `de.flexpool.<aggregate>.<event>`, past tense (CE-2).
    pub name: &'static str,
    /// Its `dataschema`.
    pub schema: Schema,
    /// Its classification.
    pub classification: Classification,
    /// Whether an event of this type about one unit in a home is personal data instead.
    pub personal_in_home: bool,
}

impl EventType {
    /// The `dataschema` URI (CE-3).
    #[must_use]
    pub fn dataschema(&self) -> String {
        match self.schema {
            Schema::Own => format!("{SCHEMAS}/{}.json", self.name),
            Schema::Profile(urn) => urn.to_owned(),
        }
    }
}

/// `de.flexpool.alarm.raised`.
pub const ALARM_RAISED: &str = "de.flexpool.alarm.raised";
/// `de.flexpool.alarm.cleared`.
pub const ALARM_CLEARED: &str = "de.flexpool.alarm.cleared";
/// `de.flexpool.flex.prognosis.sent`.
pub const FLEX_PROGNOSIS_SENT: &str = "de.flexpool.flex.prognosis.sent";
/// `de.flexpool.flex.offer.sent`.
pub const FLEX_OFFER_SENT: &str = "de.flexpool.flex.offer.sent";
/// `de.flexpool.erasure.confirmed`.
pub const ERASURE_CONFIRMED: &str = "de.flexpool.erasure.confirmed";

/// The profiles flexpoold reads, by `dataschema` (G2).
pub mod consumed {
    /// A grid operator asks for flexibility.
    pub const FLEX_REQUEST: &str = "urn:open-utility-stack:flex-request:1";
    /// A grid operator orders an offered option.
    pub const FLEX_ORDER: &str = "urn:open-utility-stack:flex-order:1";
    /// A grid operator settles an order.
    pub const FLEX_SETTLEMENT: &str = "urn:open-utility-stack:flex-settlement:1";
    /// Another role erased a person.
    pub const ERASURE: &str = "urn:open-utility-stack:erasure:1";
    /// Every one of them.
    pub const ALL: [&str; 4] = [FLEX_REQUEST, FLEX_ORDER, FLEX_SETTLEMENT, ERASURE];
}

/// Every type flexpoold may emit. Subjects and partition keys (CE-4, CE-5): an alarm's id
/// (`<rule>/<subject>`); an offer's congestion point; an erasure's subject id.
pub const TYPES: [EventType; 5] = [
    EventType {
        name: ALARM_RAISED,
        schema: Schema::Own,
        classification: Classification::Internal,
        personal_in_home: true,
    },
    EventType {
        name: ALARM_CLEARED,
        schema: Schema::Own,
        classification: Classification::Internal,
        personal_in_home: true,
    },
    EventType {
        name: FLEX_PROGNOSIS_SENT,
        schema: Schema::Profile("urn:open-utility-stack:flex-prognosis:1"),
        classification: Classification::Confidential,
        personal_in_home: false,
    },
    EventType {
        name: FLEX_OFFER_SENT,
        schema: Schema::Profile("urn:open-utility-stack:flex-offer:1"),
        classification: Classification::Confidential,
        personal_in_home: false,
    },
    EventType {
        name: ERASURE_CONFIRMED,
        schema: Schema::Profile("urn:open-utility-stack:erasure:1#/$defs/Confirmation"),
        classification: Classification::Personal,
        personal_in_home: false,
    },
];

/// The declared type `name`.
#[must_use]
pub fn declared(name: &str) -> Option<&'static EventType> {
    TYPES.iter().find(|t| t.name == name)
}

/// What caused an event (CE-7).
#[derive(Debug, Clone, Copy)]
pub struct Cause<'a> {
    /// The whole chain.
    pub correlation_id: &'a str,
    /// The direct cause's `id`.
    pub causation_id: &'a str,
}

/// One event to build.
#[derive(Debug, Clone)]
pub struct Event<'a> {
    /// A declared type.
    pub name: &'a str,
    /// Unique within `source`, at most 256 characters (CE-1).
    pub id: &'a str,
    /// The deployment, a URI.
    pub source: &'a str,
    /// The business reference, also the partition key (CE-4, CE-5).
    pub subject: &'a str,
    /// RFC 3339 in UTC, ending in `Z` (CE-12).
    pub time: &'a str,
    /// The document.
    pub data: Value,
    /// The cause, for an event caused by another (CE-7).
    pub cause: Option<Cause<'a>>,
    /// The trace that started the chain (CE-8); never rewritten per hop.
    pub trace: Option<Trace>,
    /// Whether the event is about one unit or meter in a home.
    pub in_home: bool,
}

/// A structured-mode CloudEvent of a declared type.
///
/// # Errors
/// An undeclared type, an id outside 1–256 characters, a `source` that is not a URI, a `time`
/// not in UTC, or a blank subject.
pub fn envelope(e: Event<'_>) -> Result<Value, String> {
    let declared =
        declared(e.name).ok_or_else(|| format!("{} is not a declared event type", e.name))?;
    if e.id.is_empty() || e.id.chars().count() > 256 {
        return Err(format!("id: {:?} is not 1 to 256 characters (CE-1)", e.id));
    }
    if !is_uri(e.source) {
        return Err(format!(
            "source: {:?} is not a URI naming the deployment (CE-1)",
            e.source
        ));
    }
    if !e.time.ends_with('Z') {
        return Err(format!("time: {:?} is not UTC with Z (CE-12)", e.time));
    }
    if e.subject.trim().is_empty() {
        return Err("subject: an event names what it is about (CE-4, CE-5)".into());
    }
    let mut attrs = Map::new();
    for (k, v) in [
        ("specversion", "1.0"),
        ("id", e.id),
        ("source", e.source),
        ("type", declared.name),
    ] {
        attrs.insert(k.into(), v.into());
    }
    attrs.insert("dataschema".into(), declared.dataschema().into());
    for (k, v) in [
        ("subject", e.subject),
        ("partitionkey", e.subject),
        ("time", e.time),
        ("datacontenttype", "application/json"),
    ] {
        attrs.insert(k.into(), v.into());
    }
    let classification = if e.in_home && declared.personal_in_home {
        Classification::Personal
    } else {
        declared.classification
    };
    for (k, v) in classification.attributes() {
        attrs.insert((*k).into(), (*v).into());
    }
    if let Some(c) = e.cause {
        attrs.insert("correlationid".into(), c.correlation_id.into());
        attrs.insert("causationid".into(), c.causation_id.into());
    }
    if let Some(t) = e.trace {
        attrs.insert("traceparent".into(), t.traceparent().into());
    }
    attrs.insert("data".into(), e.data);
    Ok(Value::Object(attrs))
}

/// An absolute URI: a scheme (`https`, `urn`) and something after its colon, no whitespace.
#[must_use]
pub fn is_uri(s: &str) -> bool {
    let Some((scheme, rest)) = s.split_once(':') else {
        return false;
    };
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        && !rest.is_empty()
        && !s.chars().any(char::is_whitespace)
}

/// An event flexpoold accepted.
#[derive(Debug, Clone)]
pub struct Inbound {
    /// Its `dataschema`, one of [`consumed::ALL`].
    pub dataschema: &'static str,
    /// `id`.
    pub id: String,
    /// `source`.
    pub source: String,
    /// `time`, if present.
    pub time: Option<String>,
    /// `correlationid`, if present.
    pub correlation_id: Option<String>,
    /// The trace that started the chain, if any.
    pub trace: Option<Trace>,
    /// `data`.
    pub data: Value,
}

impl Inbound {
    /// The cause of an event this one causes (CE-7): its chain, or itself as the chain's start.
    #[must_use]
    pub fn cause(&self) -> Cause<'_> {
        Cause {
            correlation_id: self.correlation_id.as_deref().unwrap_or(&self.id),
            causation_id: &self.id,
        }
    }
}

/// Selects `event` by `dataschema` alone (G2, CE-3), never by sender or `type`, and refuses a
/// missing or unknown classification (CE-6). Values are compared exactly, fragment included.
///
/// # Errors
/// A sentence starting with the attribute that is wrong.
pub fn accept(event: &Value) -> Result<Inbound, String> {
    let attr = |name: &str| event.get(name).and_then(Value::as_str);
    if !event.is_object() {
        return Err("event: not a structured-mode CloudEvent".into());
    }
    if attr("specversion") != Some("1.0") {
        return Err("specversion: not a CloudEvent 1.0".into());
    }
    let schema = attr("dataschema").ok_or("dataschema: the event names no contract (CE-3)")?;
    let dataschema = consumed::ALL
        .into_iter()
        .find(|s| *s == schema)
        .ok_or_else(|| format!("dataschema: {schema:?} is not a contract flexpool reads"))?;
    for (name, known) in [
        (
            "dataclassification",
            &["public", "internal", "confidential", "restricted"][..],
        ),
        ("dataregulation", &["GDPR"][..]),
        (
            "datacategory",
            &["standard", "sensitive", "special-category"][..],
        ),
    ] {
        match event.get(name) {
            None if name == "dataclassification" => {
                return Err(
                    "dataclassification: the event declares no classification (CE-6)".into(),
                );
            }
            None => {}
            Some(v) if v.as_str().is_some_and(|v| known.contains(&v)) => {}
            Some(v) => {
                return Err(format!(
                    "{name}: {v} is not a value flexpool recognises (CE-6)"
                ));
            }
        }
    }
    if event.get("dataregulation").is_some() && event.get("datacategory").is_none() {
        return Err("datacategory: required whenever dataregulation is set (CE-6)".into());
    }
    let id = attr("id")
        .filter(|s| !s.is_empty() && s.chars().count() <= 256)
        .ok_or("id: the event has no id of 1 to 256 characters (CE-1)")?;
    let source = attr("source")
        .filter(|s| !s.is_empty())
        .ok_or("source: the event names no source (CE-1)")?;
    let data = event
        .get("data")
        .cloned()
        .ok_or("data: the event carries no document")?;
    Ok(Inbound {
        dataschema,
        id: id.to_owned(),
        source: source.to_owned(),
        time: attr("time").map(str::to_owned),
        correlation_id: attr("correlationid").map(str::to_owned),
        trace: attr("traceparent").and_then(Trace::parse),
        data,
    })
}

/// A minimal valid envelope for tests and examples of `dataschema`.
#[cfg(test)]
pub(crate) fn sample(dataschema: &str) -> Value {
    json!({"specversion": "1.0", "id": "e-1", "source": "https://dso.example/fms", "type": "anything",
        "dataschema": dataschema, "time": "2026-11-30T11:00:00Z", "dataclassification": "internal", "data": {}})
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests fail loudly")]

    use super::*;
    use std::path::PathBuf;

    fn at<'a>(e: &'a Value, name: &str) -> Option<&'a str> {
        e.get(name).and_then(Value::as_str)
    }

    fn event(name: &str) -> Event<'_> {
        Event {
            name,
            id: "a-1",
            source: "https://estate.example/tenants/swm/flexpool",
            subject: "alarm.asset-offline/bess-kiel-1",
            time: "2026-11-29T10:00:00Z",
            data: json!({}),
            cause: None,
            trace: None,
            in_home: false,
        }
    }

    #[test]
    fn own_types_have_a_closed_published_schema_with_the_major_in_the_path() {
        let root =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../site/static/schemas/events/v1");
        for t in TYPES.iter().filter(|t| t.schema == Schema::Own) {
            let text = std::fs::read_to_string(root.join(format!("{}.json", t.name))).unwrap();
            let schema: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(at(&schema, "$id"), Some(t.dataschema().as_str()));
            assert!(
                t.dataschema().contains("/v1/"),
                "CE-3: the major is in the path"
            );
            assert_eq!(
                schema["additionalProperties"],
                Value::Bool(false),
                "{} is closed",
                t.name
            );
            let e = envelope(event(t.name)).unwrap();
            assert_eq!(at(&e, "dataschema"), at(&schema, "$id"));
            assert_eq!(at(&e, "dataclassification"), Some("internal"));
            assert_eq!(e.get("partitionkey"), e.get("subject"));
        }
    }

    #[test]
    fn undeclared_types_and_bad_attributes_cannot_leave() {
        assert!(envelope(event("de.flexpool.alarm.reopened")).is_err());
        let mut e = event(ALARM_RAISED);
        e.source = "flexpoold";
        assert!(envelope(e).unwrap_err().starts_with("source"));
        let mut e = event(ALARM_RAISED);
        e.time = "2026-11-29T11:00:00+01:00";
        assert!(envelope(e).unwrap_err().starts_with("time"));
        let long = "x".repeat(257);
        let mut e = event(ALARM_RAISED);
        e.id = &long;
        assert!(envelope(e).unwrap_err().starts_with("id"));
    }

    #[test]
    /// 013-flex-market/SR-007: an event about a unit in a home is confidential, GDPR.
    fn an_alarm_about_a_unit_in_a_home_is_personal_data() {
        let mut e = event(ALARM_RAISED);
        e.in_home = true;
        let e = envelope(e).unwrap();
        let personal = (
            at(&e, "dataclassification"),
            at(&e, "dataregulation"),
            at(&e, "datacategory"),
        );
        assert_eq!(
            personal,
            (Some("confidential"), Some("GDPR"), Some("standard"))
        );
        // An offer stays confidential: it aggregates a congestion point, not one home.
        let mut o = event(FLEX_OFFER_SENT);
        o.in_home = true;
        let o = envelope(o).unwrap();
        assert_eq!(
            (at(&o, "dataclassification"), at(&o, "dataregulation")),
            (Some("confidential"), None)
        );
        assert_eq!(
            at(&o, "dataschema"),
            Some("urn:open-utility-stack:flex-offer:1")
        );
        let c = envelope(event(ERASURE_CONFIRMED)).unwrap();
        assert_eq!(
            at(&c, "dataschema"),
            Some("urn:open-utility-stack:erasure:1#/$defs/Confirmation")
        );
        assert_eq!(at(&c, "dataregulation"), Some("GDPR"));
    }

    #[test]
    fn cause_and_trace_are_carried() {
        let t = Trace::parse("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01").unwrap();
        let mut e = event(FLEX_OFFER_SENT);
        e.cause = Some(Cause {
            correlation_id: "c-1",
            causation_id: "r-1",
        });
        e.trace = Some(t);
        let e = envelope(e).unwrap();
        assert_eq!(
            (at(&e, "correlationid"), at(&e, "causationid")),
            (Some("c-1"), Some("r-1"))
        );
        assert_eq!(
            at(&e, "traceparent"),
            Some("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01")
        );
        assert_eq!(
            envelope(event(ALARM_RAISED)).unwrap().get("traceparent"),
            None
        );
    }

    #[test]
    fn an_inbound_event_is_selected_by_dataschema_and_classification_alone() {
        let ok = sample(consumed::FLEX_ORDER);
        let inbound = accept(&ok).unwrap();
        assert_eq!(
            (inbound.dataschema, inbound.id.as_str()),
            (consumed::FLEX_ORDER, "e-1")
        );
        assert_eq!(
            inbound.cause().correlation_id,
            "e-1",
            "the first event starts its chain"
        );
        let refused = |change: &dyn Fn(&mut Map<String, Value>)| {
            let mut e = ok.clone();
            change(e.as_object_mut().unwrap());
            accept(&e).unwrap_err()
        };
        assert!(
            refused(&|e| drop(e.remove("dataclassification"))).starts_with("dataclassification")
        );
        assert!(
            refused(&|e| drop(e.insert("dataclassification".into(), json!("secret"))))
                .starts_with("dataclassification")
        );
        assert!(
            refused(&|e| drop(e.insert("dataregulation".into(), json!("GDPR"))))
                .starts_with("datacategory")
        );
        assert!(
            refused(&|e| drop(e.insert("dataregulation".into(), json!("CCPA"))))
                .starts_with("dataregulation")
        );
        assert!(
            refused(&|e| drop(e.insert(
                "dataschema".into(),
                json!("urn:open-utility-stack:flex-offer:1")
            )))
            .starts_with("dataschema")
        );
        assert!(refused(&|e| drop(e.remove("dataschema"))).starts_with("dataschema"));
        assert!(
            refused(&|e| drop(e.insert("specversion".into(), json!("0.3"))))
                .starts_with("specversion")
        );
        assert!(refused(&|e| drop(e.remove("source"))).starts_with("source"));
        // The fragment is part of the URI: a confirmation is not an erasure.
        let confirmation = "urn:open-utility-stack:erasure:1#/$defs/Confirmation";
        assert!(
            refused(&|e| drop(e.insert("dataschema".into(), json!(confirmation))))
                .starts_with("dataschema")
        );
        // G2: any type, any sender.
        let mut foreign = ok.clone();
        foreign["type"] = json!("com.vendor.whatever");
        assert!(accept(&foreign).is_ok());
    }
}
