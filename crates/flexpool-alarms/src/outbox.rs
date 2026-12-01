//! What the outbox owes its receivers, folded from the journal's `owed`, `delivered` and `failed`
//! records. The journal holds ids, digests and receiver keys only; the bytes live elsewhere.

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;

use crate::journal::{Body, Kind, Record};

/// Where one receiver stands with one event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case", tag = "state")]
pub enum Outcome {
    /// Owed and not yet answered.
    Pending,
    /// Accepted with this HTTP status.
    Delivered {
        /// The receiver's status.
        status: u16,
    },
    /// Out of retries, or the bytes could not be sent as recorded.
    Failed {
        /// The last HTTP status, if any.
        status: Option<u16>,
        /// Why, in plain language.
        reason: String,
    },
}

/// An event some receiver has not accepted yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Obligation {
    /// The event id.
    pub event: String,
    /// The event type.
    pub event_type: String,
    /// `sha256:<hex>` of the exact bytes.
    pub digest: String,
    /// First recorded, Unix seconds.
    pub at: i64,
    /// Each receiver key and where it stands.
    pub receivers: BTreeMap<String, Outcome>,
}

impl Obligation {
    /// Every receiver accepted it.
    #[must_use]
    pub fn delivered(&self) -> bool {
        self.receivers
            .values()
            .all(|o| matches!(o, Outcome::Delivered { .. }))
    }
}

/// Why an outbox record is refused before it is written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Conflict {
    /// Not an `owed`, `delivered` or `failed` record, or one without its fields.
    #[error("not an outbox record: {0}")]
    Malformed(&'static str),
    /// The id was recorded with other bytes; receivers would discard these as a duplicate.
    #[error("event {event} was recorded with other bytes ({recorded})")]
    OtherBytes {
        /// The event id.
        event: String,
        /// The digest on record.
        recorded: String,
    },
    /// An outcome for an event or receiver nothing is owed to.
    #[error("nothing is owed for event {0} to that receiver")]
    NotOwed(String),
}

/// The open obligations and every id ever recorded.
#[derive(Debug, Clone, Default)]
pub struct Obligations {
    open: BTreeMap<String, Obligation>,
    recorded: HashMap<String, (String, i64)>,
}

impl Obligations {
    /// Checks a record before it is written: the kind's fields are present, an id keeps its
    /// digest, and an outcome answers an open obligation.
    ///
    /// # Errors
    /// The [`Conflict`].
    pub fn check(&self, b: &Body) -> Result<(), Conflict> {
        let event = b.event.as_deref().ok_or(Conflict::Malformed("no event"))?;
        match b.kind {
            Some(Kind::Owed) => {
                let digest = b
                    .digest
                    .as_deref()
                    .ok_or(Conflict::Malformed("no digest"))?;
                if b.receivers.as_ref().is_none_or(Vec::is_empty) {
                    return Err(Conflict::Malformed("no receivers"));
                }
                match self.recorded.get(event) {
                    Some((d, _)) if d != digest => Err(Conflict::OtherBytes {
                        event: event.to_owned(),
                        recorded: d.clone(),
                    }),
                    _ => Ok(()),
                }
            }
            Some(Kind::Delivered | Kind::Failed) => {
                let receiver = b
                    .receiver
                    .as_deref()
                    .ok_or(Conflict::Malformed("no receiver"))?;
                if self
                    .open
                    .get(event)
                    .is_some_and(|o| o.receivers.contains_key(receiver))
                {
                    Ok(())
                } else {
                    Err(Conflict::NotOwed(event.to_owned()))
                }
            }
            _ => Err(Conflict::Malformed("not an outbox kind")),
        }
    }

    /// Folds one record; records of other kinds are ignored.
    pub fn apply(&mut self, r: &Record) {
        let b = &r.body;
        let Some(event) = b.event.clone() else { return };
        match b.kind {
            Some(Kind::Owed) => {
                let digest = b.digest.clone().unwrap_or_default();
                self.recorded
                    .entry(event.clone())
                    .or_insert_with(|| (digest.clone(), b.at));
                let o = self
                    .open
                    .entry(event.clone())
                    .or_insert_with(|| Obligation {
                        event,
                        event_type: b.text.clone().unwrap_or_default(),
                        digest,
                        at: b.at,
                        receivers: BTreeMap::new(),
                    });
                for key in b.receivers.iter().flatten() {
                    o.receivers.insert(key.clone(), Outcome::Pending);
                }
            }
            Some(Kind::Delivered) => {
                if let (Some(o), Some(key)) = (self.open.get_mut(&event), &b.receiver) {
                    o.receivers.insert(
                        key.clone(),
                        Outcome::Delivered {
                            status: b.status.unwrap_or(200),
                        },
                    );
                    if o.delivered() {
                        self.open.remove(&event);
                    }
                }
            }
            Some(Kind::Failed) => {
                if let (Some(o), Some(key)) = (self.open.get_mut(&event), &b.receiver) {
                    o.receivers.insert(
                        key.clone(),
                        Outcome::Failed {
                            status: b.status,
                            reason: b.text.clone().unwrap_or_default(),
                        },
                    );
                }
            }
            _ => {}
        }
    }

    /// Events some receiver has not accepted, oldest first.
    pub fn open(&self) -> impl Iterator<Item = &Obligation> {
        let mut v: Vec<&Obligation> = self.open.values().collect();
        v.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.event.cmp(&b.event)));
        v.into_iter()
    }

    /// One open obligation.
    #[must_use]
    pub fn get(&self, event: &str) -> Option<&Obligation> {
        self.open.get(event)
    }

    /// The digest and first recording time of an id ever recorded.
    #[must_use]
    pub fn recorded(&self, event: &str) -> Option<(&str, i64)> {
        self.recorded.get(event).map(|(d, at)| (d.as_str(), *at))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::Journal;

    fn owed(event: &str, digest: &str, receivers: &[&str]) -> Body {
        Body {
            at: 10,
            kind: Some(Kind::Owed),
            event: Some(event.into()),
            digest: Some(digest.into()),
            receivers: Some(receivers.iter().map(|s| (*s).to_owned()).collect()),
            text: Some("de.flexpool.flex.offer.sent".into()),
            ..Body::default()
        }
    }

    fn outcome(kind: Kind, event: &str, receiver: &str) -> Body {
        Body {
            at: 20,
            kind: Some(kind),
            event: Some(event.into()),
            receiver: Some(receiver.into()),
            status: Some(if kind == Kind::Delivered { 200 } else { 503 }),
            text: (kind == Kind::Failed).then(|| "out of retries".into()),
            ..Body::default()
        }
    }

    fn fold(bodies: Vec<Body>) -> Obligations {
        let mut j = Journal::default();
        let mut o = Obligations::default();
        for b in bodies {
            o.check(&b).expect("valid");
            o.apply(&j.append(b));
        }
        o
    }

    #[test]
    fn delivered_to_all_leaves_the_open_obligations() {
        let o = fold(vec![
            owed("e1", "sha256:a", &["r1", "r2"]),
            outcome(Kind::Delivered, "e1", "r1"),
        ]);
        assert_eq!(o.open().count(), 1);
        let o = fold(vec![
            owed("e1", "sha256:a", &["r1", "r2"]),
            outcome(Kind::Delivered, "e1", "r1"),
            outcome(Kind::Delivered, "e1", "r2"),
        ]);
        assert_eq!(o.open().count(), 0);
        assert_eq!(o.recorded("e1"), Some(("sha256:a", 10)));
    }

    #[test]
    fn a_failure_stays_open_and_a_resend_reopens_one_receiver() {
        let o = fold(vec![
            owed("e1", "sha256:a", &["r1", "r2"]),
            outcome(Kind::Delivered, "e1", "r1"),
            outcome(Kind::Failed, "e1", "r2"),
        ]);
        let ob = o.get("e1").expect("open");
        assert!(matches!(
            ob.receivers["r2"],
            Outcome::Failed {
                status: Some(503),
                ..
            }
        ));
        let o = fold(vec![
            owed("e1", "sha256:a", &["r1", "r2"]),
            outcome(Kind::Delivered, "e1", "r1"),
            outcome(Kind::Failed, "e1", "r2"),
            owed("e1", "sha256:a", &["r2"]),
        ]);
        let ob = o.get("e1").expect("open");
        assert_eq!(ob.receivers["r2"], Outcome::Pending);
        assert_eq!(ob.receivers["r1"], Outcome::Delivered { status: 200 });
    }

    #[test]
    fn an_id_never_takes_other_bytes() {
        let o = fold(vec![owed("e1", "sha256:a", &["r1"])]);
        assert!(matches!(
            o.check(&owed("e1", "sha256:b", &["r1"])),
            Err(Conflict::OtherBytes { .. })
        ));
        assert!(o.check(&owed("e1", "sha256:a", &["r1"])).is_ok());
    }

    #[test]
    fn outcomes_answer_only_what_is_owed() {
        let o = fold(vec![owed("e1", "sha256:a", &["r1"])]);
        assert!(matches!(
            o.check(&outcome(Kind::Delivered, "e1", "r9")),
            Err(Conflict::NotOwed(_))
        ));
        assert!(matches!(
            o.check(&outcome(Kind::Delivered, "e2", "r1")),
            Err(Conflict::NotOwed(_))
        ));
        assert!(o.check(&owed("e3", "sha256:c", &[])).is_err());
    }
}
