//! Build and open flexpool's CloudEvents 1.0 envelopes, on cloudevents-kit.
//!
//! [`Envelope::new`] takes what every receiver relies on as arguments, so none can be forgotten:
//! the subject (also the partition key), the chain (`correlationid`, `causationid`) and the actor
//! (`authtype`, `authid`), the last two `None` only for a pass the clock started. The
//! classification is the type's, as a floor that [`Envelope::in_home`] and [`Envelope::raise`] can
//! only raise. [`open`] and [`open_as`] refuse an envelope a receiver cannot rely on.
//!
//! ```
//! use flexpool_events::alarm::{Alarm, Text};
//! use flexpool_events::envelope::{self, Envelope, Required};
//! use flexpool_events::ALARM_RAISED;
//! use time::macros::datetime;
//!
//! let alarm = Alarm {
//!     alarm: "alarm.asset-offline/bess-kiel-1".into(),
//!     priority: 1,
//!     title: Text { de: "Anlage offline".into(), en: "Asset offline".into() },
//!     action: Text { de: "Verbindung prüfen".into(), en: "Check the connection".into() },
//!     respond_minutes: 15,
//!     since: datetime!(2026-12-08 10:00 UTC),
//!     affected: 1,
//!     link: None,
//! };
//! let event = Envelope::new(ALARM_RAISED, &alarm, &alarm.alarm, Required {
//!     source: "https://estate.example/tenants/swm/flexpool",
//!     id: "3f2a9c1d7e4b5a60-42",
//!     time: datetime!(2026-12-08 10:00:05 UTC),
//!     correlation: None,
//!     actor: None,
//!     traceparent: None,
//! })
//! .build()?;
//! let bytes = envelope::to_vec(&event);
//! let read: Alarm = envelope::open_as(&bytes)?;
//! assert_eq!(read, alarm);
//! # Ok::<(), flexpool_events::envelope::Error>(())
//! ```

use std::fmt;

use cloudevents_kit::Data;
pub use cloudevents_kit::{self, Event as CloudEvent, Refusal};
use time::{OffsetDateTime, UtcOffset};

use crate::alarm::Payload;
use crate::{Classification, EventType, GDPR, find};

/// The chain an event belongs to and its direct cause (CE-7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Correlation<'a> {
    /// The chain: the `correlationid` of the event that caused this one, or its `id` when it
    /// started the chain.
    pub correlationid: &'a str,
    /// The direct cause's `id`.
    pub causationid: &'a str,
}

/// Who caused an event (the auth-context extension). A name, never a person's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actor<'a> {
    /// A request under an API token, by the token's name or fingerprint, never the token.
    ApiKey(&'a str),
    /// A person, by a pseudonym the sender can resolve (its journal), never a name, an e-mail
    /// address or a credential: the event may leave the installation.
    User(&'a str),
    /// An inbound delivery or a peer service, by its name.
    ServiceAccount(&'a str),
}

impl Actor<'_> {
    /// The `authtype` value.
    #[must_use]
    pub const fn authtype(&self) -> &'static str {
        match self {
            Self::ApiKey(_) => "api_key",
            Self::User(_) => "user",
            Self::ServiceAccount(_) => "service_account",
        }
    }

    /// The `authid` value.
    #[must_use]
    pub const fn authid(&self) -> &str {
        match self {
            Self::ApiKey(n) | Self::User(n) | Self::ServiceAccount(n) => n,
        }
    }
}

/// What every flexpool envelope states.
#[derive(Debug, Clone, Copy)]
pub struct Required<'a> {
    /// The deployment, a URI naming the tenant (`events.source`); `source` + `id` is unique (CE-1).
    pub source: &'a str,
    /// Unique within `source`, 1 to 256 characters, never from a counter a restore rewinds.
    pub id: &'a str,
    /// When the fact was recorded; written in UTC (CE-12).
    pub time: OffsetDateTime,
    /// The chain and cause; `None` only for a pass the clock started.
    pub correlation: Option<Correlation<'a>>,
    /// Who acted; `None` only for a pass the clock started.
    pub actor: Option<Actor<'a>>,
    /// The W3C `traceparent` of the trace that started the chain (CE-8), never rewritten per hop.
    pub traceparent: Option<&'a str>,
}

/// Why an envelope was not built or not accepted.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Error {
    /// cloudevents-kit refused it (not a CloudEvent, a malformed attribute, data that does not
    /// match the payload).
    Refused(Refusal),
    /// Not one of flexpool's types, or not one this payload is the data of.
    Type(String),
    /// An attribute flexpool requires is missing or wrong; the attribute first.
    Attribute(&'static str, String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(r) => write!(f, "{r}"),
            Self::Type(t) => write!(
                f,
                "type: {t:?} is not a flexpool type this payload is the data of"
            ),
            Self::Attribute(name, why) => write!(f, "{name}: {why}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<Refusal> for Error {
    fn from(r: Refusal) -> Self {
        Self::Refused(r)
    }
}

/// An envelope being built.
#[derive(Debug)]
#[must_use]
pub struct Envelope {
    builder: cloudevents_kit::EventBuilder,
    data: Result<Data, Refusal>,
    wrong_type: Option<String>,
    id: usize,
    subject: bool,
    classification: Classification,
    personal: bool,
    personal_in_home: bool,
}

impl Envelope {
    /// An event of flexpool's own type `t` with `payload` as its data, about `subject` (also the
    /// partition key). A payload of another type is refused by [`build`](Self::build).
    pub fn new<P: Payload>(t: EventType, payload: &P, subject: &str, r: Required<'_>) -> Self {
        let mut e = Self::with(
            t.as_str(),
            t.dataschema(),
            Data::json(payload),
            subject,
            t.classification(),
            false,
            r,
        );
        e.personal_in_home = t.personal_in_home();
        if !P::TYPES.contains(&t) {
            e.wrong_type = Some(t.as_str().to_owned());
        }
        e
    }

    /// A type a service declares outside this catalogue (a shared contract's document under the
    /// service's own type): its `dataschema`, classification floor and whether it always carries
    /// personal data are the service's to state.
    pub fn declared(
        kind: &str,
        dataschema: &str,
        data: &serde_json::Value,
        subject: &str,
        classification: Classification,
        personal: bool,
        r: Required<'_>,
    ) -> Self {
        Self::with(
            kind,
            dataschema,
            Data::json(data),
            subject,
            classification,
            personal,
            r,
        )
    }

    fn with(
        kind: &str,
        dataschema: &str,
        data: Result<Data, Refusal>,
        subject: &str,
        classification: Classification,
        personal: bool,
        r: Required<'_>,
    ) -> Self {
        let mut b = CloudEvent::builder(r.id, r.source, kind)
            .time(r.time.to_offset(UtcOffset::UTC))
            .datacontenttype("application/json")
            .dataschema(dataschema);
        if !subject.trim().is_empty() {
            b = b.subject(subject).partitionkey(subject);
        }
        if let Some(c) = r.correlation {
            b = b.correlationid(c.correlationid).causationid(c.causationid);
        }
        if let Some(a) = r.actor {
            b = b.authtype(a.authtype()).authid(a.authid());
        }
        if let Some(t) = r.traceparent {
            b = b.traceparent(t);
        }
        let floor = if personal {
            classification.max(Classification::Confidential)
        } else {
            classification
        };
        Self {
            builder: b,
            data,
            wrong_type: None,
            id: r.id.chars().count(),
            subject: !subject.trim().is_empty(),
            classification: floor,
            personal,
            personal_in_home: false,
        }
    }

    /// The event is about one unit or meter in a home: for a type that is then personal data, it is
    /// sent as `confidential`, `GDPR`, `standard` (CE-6).
    pub fn in_home(mut self) -> Self {
        if self.personal_in_home {
            self.personal = true;
            self.classification = self.classification.max(Classification::Confidential);
        }
        self
    }

    /// Raises the classification to at least `level`. Nothing lowers it: a level below the
    /// current one (the type's floor, or `confidential` after [`in_home`](Self::in_home)) changes
    /// nothing.
    pub fn raise(mut self, level: Classification) -> Self {
        self.classification = self.classification.max(level);
        self
    }

    /// The event.
    ///
    /// # Errors
    /// An id outside 1 to 256 characters, a blank subject, a payload of another type, or a
    /// refusal by cloudevents-kit (a `source` or `dataschema` that is not a URI).
    pub fn build(self) -> Result<CloudEvent, Error> {
        if self.id == 0 || self.id > 256 {
            return Err(Error::Attribute(
                "id",
                "is not 1 to 256 characters (CE-1)".into(),
            ));
        }
        if !self.subject {
            return Err(Error::Attribute(
                "subject",
                "an event names what it is about (CE-4, CE-5)".into(),
            ));
        }
        if let Some(t) = self.wrong_type {
            return Err(Error::Type(t));
        }
        let mut b = self
            .builder
            .data(self.data?)
            .dataclassification(self.classification.as_str());
        if self.personal {
            b = b.dataregulation(&[GDPR]).datacategory("standard");
        }
        Ok(b.build()?)
    }
}

/// The JSON event format (structured mode).
#[must_use]
pub fn to_vec(event: &CloudEvent) -> Vec<u8> {
    cloudevents_kit::json::to_vec(event)
}

/// Reads a structured-mode event of one of flexpool's types and checks what every receiver relies
/// on: its `dataschema` is the type's, `time`, `subject` and `partitionkey` are present, and its
/// classification is known and not below the type's floor.
///
/// # Errors
/// The first thing that is wrong, attribute first.
pub fn open(bytes: &[u8]) -> Result<(EventType, CloudEvent), Error> {
    let event = cloudevents_kit::json::from_slice(bytes)?;
    let t = find(event.ty()).ok_or_else(|| Error::Type(event.ty().to_owned()))?;
    if event.dataschema() != Some(t.dataschema()) {
        return Err(Error::Attribute(
            "dataschema",
            format!("is not {} (G2)", t.dataschema()),
        ));
    }
    if event.time().is_none() {
        return Err(Error::Attribute("time", "is missing (CE-12)".into()));
    }
    if event.subject().is_none() || event.partitionkey().is_none() {
        return Err(Error::Attribute(
            "partitionkey",
            "the subject and partition key are missing (CE-4, CE-5)".into(),
        ));
    }
    let c = event
        .classification()?
        .ok_or_else(|| Error::Attribute("dataclassification", "is missing (CE-6)".into()))?;
    let level = Classification::parse(c.level).ok_or_else(|| {
        Error::Attribute(
            "dataclassification",
            format!("{:?} is not a level flexpool knows (CE-6)", c.level),
        )
    })?;
    if level < t.classification() {
        return Err(Error::Attribute(
            "dataclassification",
            format!("{level} is below the type's {}", t.classification()),
        ));
    }
    if c.regulation.is_some() && c.category.is_none() {
        return Err(Error::Attribute(
            "datacategory",
            "is required whenever dataregulation is set (CE-6)".into(),
        ));
    }
    Ok((t, event))
}

/// [`open`], then reads the data as `P`, refusing an event of a type `P` is not the data of.
///
/// # Errors
/// As [`open`], [`Error::Type`] for another type, [`Error::Refused`] for data that does not match.
pub fn open_as<P: Payload>(bytes: &[u8]) -> Result<P, Error> {
    let (t, event) = open(bytes)?;
    if !P::TYPES.contains(&t) {
        return Err(Error::Type(t.as_str().to_owned()));
    }
    Ok(event.data_as()?)
}
