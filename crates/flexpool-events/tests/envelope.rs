//! 039: the envelope builds what receivers rely on and refuses what they cannot.
#![cfg(all(feature = "envelope", feature = "schema"))]
#![allow(clippy::unwrap_used, reason = "tests fail loudly")]

use flexpool_events::alarm::{Alarm, Text};
use flexpool_events::envelope::{self, Actor, Correlation, Envelope, Error, Required};
use flexpool_events::{ALARM_CLEARED, ALARM_RAISED, ALL, Classification, schema::schema};
use serde_json::{Value, json};
use time::macros::datetime;

fn alarm() -> Alarm {
    Alarm {
        alarm: "alarm.asset-offline/bess-kiel-1".into(),
        priority: 1,
        title: Text {
            de: "Anlage offline".into(),
            en: "Asset offline".into(),
        },
        action: Text {
            de: "Verbindung prüfen".into(),
            en: "Check the connection".into(),
        },
        respond_minutes: 15,
        since: datetime!(2026-12-08 10:00 UTC),
        affected: 1,
        link: Some("https://desk.example/?view=alarms".into()),
    }
}

fn required(id: &str) -> Required<'_> {
    Required {
        source: "https://estate.example/tenants/swm/flexpool",
        id,
        time: datetime!(2026-12-08 11:00:05 +01:00),
        correlation: None,
        actor: None,
        traceparent: None,
    }
}

fn built(e: Envelope) -> Value {
    serde_json::from_slice(&envelope::to_vec(&e.build().unwrap())).unwrap()
}

fn bytes(v: &Value) -> Vec<u8> {
    serde_json::to_vec(v).unwrap()
}

#[test]
fn an_alarm_round_trips_with_every_required_attribute() {
    let a = alarm();
    let v = built(Envelope::new(ALARM_RAISED, &a, &a.alarm, required("abc-1")));
    assert_eq!(v["type"], "de.flexpool.alarm.raised");
    assert_eq!(v["dataschema"], ALARM_RAISED.dataschema());
    assert_eq!(v["subject"], a.alarm);
    assert_eq!(v["partitionkey"], a.alarm);
    assert_eq!(v["time"], "2026-12-08T10:00:05Z", "written in UTC (CE-12)");
    assert_eq!(v["dataclassification"], "internal");
    assert!(v.get("dataregulation").is_none());
    let read: Alarm = envelope::open_as(&bytes(&v)).unwrap();
    assert_eq!(read, a);
}

/// 039-events-crate/SR-001: one unit in a home is confidential, GDPR, standard.
#[test]
fn an_alarm_in_a_home_is_personal_data() {
    let a = alarm();
    let v = built(Envelope::new(ALARM_CLEARED, &a, &a.alarm, required("abc-2")).in_home());
    assert_eq!(v["dataclassification"], "confidential");
    assert_eq!(v["dataregulation"], "GDPR");
    assert_eq!(v["datacategory"], "standard");
    assert!(envelope::open_as::<Alarm>(&bytes(&v)).is_ok());
}

#[test]
fn the_chain_the_actor_and_the_trace_are_carried() {
    let a = alarm();
    let mut r = required("abc-3");
    r.correlation = Some(Correlation {
        correlationid: "chain-1",
        causationid: "ev-9",
    });
    r.actor = Some(Actor::ServiceAccount("fms"));
    r.traceparent = Some("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01");
    let v = built(Envelope::new(ALARM_RAISED, &a, &a.alarm, r));
    assert_eq!(v["correlationid"], "chain-1");
    assert_eq!(v["causationid"], "ev-9");
    assert_eq!(v["authtype"], "service_account");
    assert_eq!(v["authid"], "fms");
    assert!(v["traceparent"].as_str().unwrap().starts_with("00-4bf9"));
}

/// 039-events-crate/SR-001: raised, never lowered, in a home stays confidential.
#[test]
fn a_classification_is_raised_never_lowered() {
    let a = alarm();
    let e = Envelope::new(ALARM_RAISED, &a, &a.alarm, required("abc-4"));
    let v = built(e.raise(Classification::Public));
    assert_eq!(
        v["dataclassification"], "internal",
        "below the floor changes nothing"
    );
    let e = Envelope::new(ALARM_RAISED, &a, &a.alarm, required("abc-5"));
    let v = built(e.in_home().raise(Classification::Internal));
    assert_eq!(
        v["dataclassification"], "confidential",
        "in a home stays confidential"
    );
    let e = Envelope::new(ALARM_RAISED, &a, &a.alarm, required("abc-6"));
    let v = built(e.raise(Classification::Restricted));
    assert_eq!(v["dataclassification"], "restricted");
}

#[test]
fn what_cannot_be_relied_on_is_not_built() {
    let a = alarm();
    let long = "x".repeat(257);
    assert!(matches!(
        Envelope::new(ALARM_RAISED, &a, &a.alarm, required(&long)).build(),
        Err(Error::Attribute("id", _))
    ));
    assert!(matches!(
        Envelope::new(ALARM_RAISED, &a, " ", required("abc-5")).build(),
        Err(Error::Attribute("subject", _))
    ));
    let mut r = required("abc-6");
    r.source = "not a uri";
    assert!(matches!(
        Envelope::new(ALARM_RAISED, &a, &a.alarm, r).build(),
        Err(Error::Refused(_))
    ));
}

/// 039-events-crate/SR-002: a receiver gets only what it can rely on.
#[test]
fn open_refuses_what_a_receiver_cannot_rely_on() {
    let a = alarm();
    let good = built(Envelope::new(ALARM_RAISED, &a, &a.alarm, required("abc-7")));
    let refused = |edit: &dyn Fn(&mut Value)| {
        let mut v = good.clone();
        edit(&mut v);
        envelope::open_as::<Alarm>(&bytes(&v))
            .unwrap_err()
            .to_string()
    };
    assert!(refused(&|v| v["type"] = json!("de.flexpool.alarm.reopened")).starts_with("type"));
    let fragment = refused(&|v| {
        v["dataschema"] = json!(format!("{}#/properties/data", ALARM_RAISED.dataschema()))
    });
    assert!(fragment.contains("dataschema"), "{fragment}");
    assert!(
        refused(&|v| {
            v.as_object_mut().unwrap().remove("partitionkey");
        })
        .starts_with("partitionkey")
    );
    assert!(
        refused(&|v| {
            v.as_object_mut().unwrap().remove("time");
        })
        .starts_with("time")
    );
    assert!(
        refused(&|v| {
            v.as_object_mut().unwrap().remove("dataclassification");
        })
        .starts_with("dataclassification")
    );
    assert!(
        refused(&|v| v["dataclassification"] = json!("public")).starts_with("dataclassification")
    );
    assert!(refused(&|v| v["dataregulation"] = json!("GDPR")).starts_with("datacategory"));
    // Closed like its schema: an unknown field in data is refused.
    assert!(!refused(&|v| v["data"]["mood"] = json!("calm")).is_empty());
}

#[test]
fn a_declared_profile_type_carries_its_own_schema_and_floor() {
    let v = built(Envelope::declared(
        "de.example.erasure.confirmed",
        "urn:example:erasure:1:confirmation",
        &json!({"status": "erased"}),
        "person-1",
        Classification::Confidential,
        true,
        required("abc-8"),
    ));
    assert_eq!(v["dataschema"], "urn:example:erasure:1:confirmation");
    assert_eq!(v["dataclassification"], "confidential");
    assert_eq!(v["dataregulation"], "GDPR");
    assert!(
        envelope::open(&bytes(&v)).is_err(),
        "not one of flexpool's own types"
    );
}

#[test]
fn every_schema_names_its_type_and_is_closed() {
    for t in ALL {
        let s: Value = serde_json::from_str(schema(t)).unwrap();
        assert_eq!(s["$id"], t.dataschema());
        assert_eq!(s["title"], t.as_str());
        assert_eq!(s["additionalProperties"], false);
    }
}
