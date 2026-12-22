//! Every CloudEvent flexpoold emits, in one table, and the one check for every event it
//! receives (conventions CE-1 to CE-8).
//!
//! An envelope is built only by [`envelope`], on `flexpool_events::envelope`: flexpool's own types
//! come from the published catalogue (`flexpool-events`) with their typed payload, the types that
//! carry a stack profile from [`PROFILE_TYPES`] here (D-018: no published crate knows the stack).
//! So an undeclared type, a missing schema or a missing classification cannot leave the daemon.
//! Profile mappings (`profiles`) return documents only.
//!
//! | Type | `dataschema` | Classification |
//! |---|---|---|
//! | `de.flexpool.alarm.raised`, `.cleared` | flexpool's own, `…/schemas/events/v1/<type>.json` | `internal`; about a unit in a home: `confidential`, GDPR, `standard` |
//! | `de.flexpool.flex.prognosis.sent` | `urn:open-utility-stack:flex-prognosis:1` | `confidential` |
//! | `de.flexpool.flex.offer.sent` | `urn:open-utility-stack:flex-offer:1` | `confidential` (prices) |
//! | `de.flexpool.erasure.confirmed` | `urn:open-utility-stack:erasure:1:confirmation` | `confidential`, GDPR, `standard` |
//!
//! Received, on `POST /api/v1/events` and selected by `dataschema` alone (CE-3):
//!
//! | `dataschema` | What |
//! |---|---|
//! | `urn:open-utility-stack:flex-request:1`, `flex-order:1`, `flex-settlement:1` | a grid operator's request, order and settlement ([`crate::market`]) |
//! | `urn:open-utility-stack:erasure:1` | another role erased a person ([`crate::erasure`]) |
//! | `urn:open-utility-stack:fahrplan-acceptance:1` | the answer to a submitted Fahrplan, per balance group ([`crate::fahrplan`]) |
//!
//! `source` names the deployment (`events.source`, such as
//! `https://estate.example/tenants/swm/flexpool`), so `source` + `id` is unique (CE-1).

use flexpool_events::Classification;
use flexpool_events::alarm::Alarm;
pub use flexpool_events::envelope::Actor;
use flexpool_events::envelope::{Correlation, Envelope, Required};
use flexpool_service::trace::Trace;
use serde_json::Value;
#[cfg(test)]
use serde_json::{Map, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// Who caused an event, as it may leave the installation: a token by its fingerprint
/// (`token:<8 hex>`, `api_key`), anyone else (a proxy user, `local@<address>`) by a pseudonym,
/// `user:` and the first 16 hex digits of SHA-256 of the identity (`user`). flexpool keeps the
/// identity (an offer's `sent_by`), so a person can resolve the pseudonym; a grid operator
/// receiving the event cannot read a name or an address from it (G7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Principal {
    user: bool,
    id: String,
}

impl Principal {
    /// The principal of a request's identity.
    #[must_use]
    pub fn of(identity: &str) -> Self {
        use sha2::Digest as _;
        if identity.starts_with("token:") {
            return Self {
                user: false,
                id: identity.to_owned(),
            };
        }
        let digest = sha2::Sha256::digest(identity.as_bytes());
        let hex: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
        Self {
            user: true,
            id: format!("user:{hex}"),
        }
    }

    /// As the envelope's actor.
    #[must_use]
    pub fn actor(&self) -> Actor<'_> {
        if self.user {
            Actor::User(&self.id)
        } else {
            Actor::ApiKey(&self.id)
        }
    }
}

/// `de.flexpool.alarm.raised`.
pub const ALARM_RAISED: &str = flexpool_events::ALARM_RAISED.as_str();
/// `de.flexpool.alarm.cleared`.
pub const ALARM_CLEARED: &str = flexpool_events::ALARM_CLEARED.as_str();
/// `de.flexpool.flex.prognosis.sent`.
pub const FLEX_PROGNOSIS_SENT: &str = "de.flexpool.flex.prognosis.sent";
/// `de.flexpool.flex.offer.sent`.
pub const FLEX_OFFER_SENT: &str = "de.flexpool.flex.offer.sent";
/// `de.flexpool.erasure.confirmed`.
pub const ERASURE_CONFIRMED: &str = "de.flexpool.erasure.confirmed";

/// A type flexpoold emits under a stack profile: the profile document is `data` (one event per
/// fact).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProfileType {
    /// `de.flexpool.<aggregate>.<event>`, past tense (CE-2).
    pub name: &'static str,
    /// The profile's URN, without a fragment (D-025).
    pub dataschema: &'static str,
    /// Its classification floor.
    pub classification: Classification,
    /// Whether it always carries personal data (`GDPR`, `standard`).
    pub personal: bool,
}

/// The profile types flexpoold may emit. Subjects and partition keys (CE-4, CE-5): an offer's or
/// prognosis' congestion point; an erasure's subject id.
pub const PROFILE_TYPES: [ProfileType; 3] = [
    ProfileType {
        name: FLEX_PROGNOSIS_SENT,
        dataschema: "urn:open-utility-stack:flex-prognosis:1",
        classification: Classification::Confidential,
        personal: false,
    },
    ProfileType {
        name: FLEX_OFFER_SENT,
        dataschema: "urn:open-utility-stack:flex-offer:1",
        classification: Classification::Confidential,
        personal: false,
    },
    ProfileType {
        name: ERASURE_CONFIRMED,
        dataschema: "urn:open-utility-stack:erasure:1:confirmation",
        classification: Classification::Confidential,
        personal: true,
    },
];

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
    /// The answer to a submitted Fahrplan: delivered, rejected or accepted, per balance group.
    pub const FAHRPLAN_ACCEPTANCE: &str = "urn:open-utility-stack:fahrplan-acceptance:1";
    /// Every one of them.
    pub const ALL: [&str; 5] = [
        FLEX_REQUEST,
        FLEX_ORDER,
        FLEX_SETTLEMENT,
        ERASURE,
        FAHRPLAN_ACCEPTANCE,
    ];
}

/// Whether flexpoold may emit `name`.
#[must_use]
pub fn declared(name: &str) -> bool {
    flexpool_events::find(name).is_some() || PROFILE_TYPES.iter().any(|t| t.name == name)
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
    /// RFC 3339; written in UTC (CE-12).
    pub time: &'a str,
    /// The document.
    pub data: Value,
    /// The cause, for an event caused by another (CE-7).
    pub cause: Option<Cause<'a>>,
    /// Who acted (auth context); `None` only for a pass the clock or the alarm engine started.
    pub actor: Option<Actor<'a>>,
    /// The trace that started the chain (CE-8); never rewritten per hop.
    pub trace: Option<Trace>,
    /// Whether the event is about one unit or meter in a home.
    pub in_home: bool,
}

/// A structured-mode CloudEvent of a declared type, built on `flexpool_events::envelope`.
///
/// # Errors
/// An undeclared type, data that is not its type's payload, an id outside 1–256 characters, a
/// `source` that is not a URI, a `time` that is not RFC 3339, or a blank subject; the attribute
/// first.
pub fn envelope(e: Event<'_>) -> Result<Value, String> {
    if !is_uri(e.source) {
        return Err(format!(
            "source: {:?} is not a URI naming the deployment (CE-1)",
            e.source
        ));
    }
    let time = OffsetDateTime::parse(e.time, &Rfc3339)
        .map_err(|_| format!("time: {:?} is not RFC 3339 (CE-12)", e.time))?;
    let traceparent = e.trace.map(|t| t.traceparent());
    let r = Required {
        source: e.source,
        id: e.id,
        time,
        correlation: e.cause.map(|c| Correlation {
            correlationid: c.correlation_id,
            causationid: c.causation_id,
        }),
        actor: e.actor,
        traceparent: traceparent.as_deref(),
    };
    let built = if let Some(own) = flexpool_events::find(e.name) {
        let alarm: Alarm = serde_json::from_value(e.data)
            .map_err(|err| format!("data: not the payload of {} ({err})", e.name))?;
        let envelope = Envelope::new(own, &alarm, e.subject, r);
        if e.in_home {
            envelope.in_home()
        } else {
            envelope
        }
    } else {
        let t = PROFILE_TYPES
            .iter()
            .find(|t| t.name == e.name)
            .ok_or_else(|| format!("type: {} is not a declared event type", e.name))?;
        Envelope::declared(
            t.name,
            t.dataschema,
            &e.data,
            e.subject,
            t.classification,
            t.personal,
            r,
        )
    };
    let event = built.build().map_err(|err| err.to_string())?;
    serde_json::from_slice(&flexpool_events::envelope::to_vec(&event))
        .map_err(|err| err.to_string())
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

    fn alarm_data() -> Value {
        json!({"alarm": "alarm.asset-offline/bess-kiel-1", "priority": 1,
            "title": {"de": "Anlage offline", "en": "Asset offline"},
            "action": {"de": "Verbindung prüfen", "en": "Check the connection"},
            "respond_minutes": 15, "since": "2026-11-29T09:58:00Z", "affected": 1})
    }

    fn event(name: &str) -> Event<'_> {
        Event {
            name,
            id: "a-1",
            source: "https://estate.example/tenants/swm/flexpool",
            subject: "alarm.asset-offline/bess-kiel-1",
            time: "2026-11-29T10:00:00Z",
            data: if flexpool_events::find(name).is_some() {
                alarm_data()
            } else {
                json!({})
            },
            cause: None,
            actor: None,
            trace: None,
            in_home: false,
        }
    }

    #[test]
    fn own_types_have_a_closed_published_schema_with_the_major_in_the_path() {
        let root =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../site/static/schemas/events/v1");
        for t in flexpool_events::ALL {
            // 039/FR-004: the site serves the crate's schema, byte for byte.
            let text = std::fs::read_to_string(root.join(format!("{t}.json"))).unwrap();
            assert_eq!(
                text,
                flexpool_events::schema::schema(t),
                "{t}: the site's copy differs"
            );
            let schema: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(at(&schema, "$id"), Some(t.dataschema()));
            assert!(
                t.dataschema().contains("/v1/"),
                "CE-3: the major is in the path"
            );
            assert_eq!(
                schema["additionalProperties"],
                Value::Bool(false),
                "{t} is closed"
            );
            let e = envelope(event(t.as_str())).unwrap();
            assert_eq!(at(&e, "dataschema"), at(&schema, "$id"));
            assert_eq!(at(&e, "dataclassification"), Some("internal"));
            assert_eq!(e.get("partitionkey"), e.get("subject"));
            // 039 US1: what the daemon sends, a receiver opens with the published crate.
            let bytes = serde_json::to_vec(&e).unwrap();
            assert!(flexpool_events::envelope::open_as::<Alarm>(&bytes).is_ok());
        }
    }

    #[test]
    fn undeclared_types_and_bad_attributes_cannot_leave() {
        assert!(!declared("de.flexpool.alarm.reopened"));
        assert!(
            envelope(event("de.flexpool.alarm.reopened"))
                .unwrap_err()
                .starts_with("type")
        );
        let mut e = event(ALARM_RAISED);
        e.source = "flexpoold";
        assert!(envelope(e).unwrap_err().starts_with("source"));
        let mut e = event(ALARM_RAISED);
        e.time = "29.11.2026 11:00";
        assert!(envelope(e).unwrap_err().starts_with("time"));
        let mut e = event(ALARM_RAISED);
        e.time = "2026-11-29T11:00:00+01:00";
        assert_eq!(
            at(&envelope(e).unwrap(), "time"),
            Some("2026-11-29T10:00:00Z"),
            "CE-12"
        );
        let long = "x".repeat(257);
        let mut e = event(ALARM_RAISED);
        e.id = &long;
        assert!(envelope(e).unwrap_err().starts_with("id"));
        let mut e = event(ALARM_RAISED);
        e.data = json!({"alarm": "alarm.x/y"});
        assert!(envelope(e).unwrap_err().starts_with("data"));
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
            Some("urn:open-utility-stack:erasure:1:confirmation"),
            "D-025: no fragment"
        );
        assert_eq!(at(&c, "dataregulation"), Some("GDPR"));
    }

    #[test]
    fn cause_and_trace_are_carried() {
        let t = Trace::parse("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01").unwrap();
        let mut e = event(FLEX_OFFER_SENT);
        e.actor = Some(Actor::ServiceAccount("https://dso.example/fms"));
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
            (at(&e, "authtype"), at(&e, "authid")),
            (Some("service_account"), Some("https://dso.example/fms"))
        );
        assert_eq!(
            envelope(event(ALARM_RAISED)).unwrap().get("traceparent"),
            None
        );
    }

    /// 039: a person leaves the installation as a pseudonym, a token as its fingerprint.
    /// 039-events-crate/SR-003: no name, address or credential in authid.
    #[test]
    fn a_person_is_a_pseudonym_a_token_its_fingerprint() {
        let token = Principal::of("token:1a2b3c4d");
        assert_eq!(token.actor(), Actor::ApiKey("token:1a2b3c4d"));
        for who in ["alice@example.org", "local@127.0.0.1"] {
            let p = Principal::of(who);
            let Actor::User(id) = p.actor() else {
                panic!("{who} is a user")
            };
            assert!(id.starts_with("user:") && id.len() == 21, "{id}");
            assert!(
                !id.contains('@') && !id.contains("alice") && !id.contains("127."),
                "{id}"
            );
            assert_eq!(Principal::of(who), p, "stable, so the journal resolves it");
        }
        assert_ne!(Principal::of("alice"), Principal::of("bob"));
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
        // A confirmation is not an erasure.
        let confirmation = "urn:open-utility-stack:erasure:1:confirmation";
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
