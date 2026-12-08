//! `erasure@1` as flexpool consumes it (umbrella N6; G7; Art. 17(2) and 19 GDPR): a role that
//! sends flexpool a household's references (the energy manager, the sales or account system)
//! erased a person, and names them by references flexpool received. flexpool holds units and
//! meters, not people, so it matches `unit` and `metering-point` references only, and answers
//! with an `erasure@1` confirmation (`urn:open-utility-stack:erasure:1:confirmation`) only when the answer is true.
//!
//! | What flexpool holds | Answer |
//! |---|---|
//! | the unit in the portfolio (`assets.csv`) | `pending` at once, `expected_by` a month on; the final answer once a person removed the row |
//! | an offer an order accepted naming the unit, created at most eight years back | `retained` until 31 December eight years after the year the last one was created (accounting vouchers, § 147 Abs. 1 Nr. 4, Abs. 3–4 AO; `common/retention.md`) |
//! | only alarm journal records naming the unit id | `anonymised`: the hash-chained records keep an id nothing maps any more |
//! | nothing | `none-held` |
//!
//! The module reads and returns documents; the event catalogue builds the envelope.

use flexibility::jiff::civil::Date;
use flexibility::jiff::{Timestamp, ToSpan as _};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use utoipa::ToSchema;

pub use crate::profiles::profile::Error;
use crate::profiles::profile::Result;

/// Years an accounting voucher is kept after the end of the year it was created (§ 147 Abs. 1
/// Nr. 4, Abs. 3–4 AO: Buchungsbelege, eight years since 2025).
pub const RETENTION_YEARS: i16 = 8;

/// Days by which a `pending` answer promises the final one (Art. 12(3) GDPR: one month).
pub const PENDING_DAYS: i32 = 30;

const CATEGORY: &str = "accepted flexibility offers, orders and settlements naming the unit";
const NORM: &str = "Art. 17(3)(b) GDPR with § 147 Abs. 1 Nr. 4, Abs. 3–4 AO";

/// What a reference names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
#[allow(missing_docs, reason = "the profile's own enumeration")]
pub enum Kind {
    Party,
    Account,
    Contract,
    Lead,
    Occupancy,
    Job,
    MeteringPoint,
    Unit,
    Device,
    Other,
}

/// A reference consumers know the person by; never a name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Reference {
    /// What it names.
    pub kind: Kind,
    /// The emitter's id.
    pub id: String,
    /// Whose id it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheme: Option<String>,
}

/// Why the person's data was erased.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[allow(missing_docs, reason = "the profile's own enumeration")]
pub enum Basis {
    Request,
    RetentionEnded,
    ConsentWithdrawn,
    Objection,
    Order,
    Other,
}

/// What is kept, under which norm, until when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Retained {
    /// What is kept.
    pub category: String,
    /// The norm that requires keeping it.
    pub basis: String,
    /// The last day it is kept, `YYYY-MM-DD`.
    #[schema(value_type = String)]
    pub until: Date,
}

/// The `erasure@1` document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs, reason = "fields as the profile names them")]
pub struct Erasure {
    pub profile: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_reference: Option<String>,
    pub subject: Reference,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_known_as: Vec<Reference>,
    pub basis: Basis,
    pub erased_at: Timestamp,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retained: Vec<Retained>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm_to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extensions: Option<Map<String, Value>>,
}

impl Erasure {
    /// `subject` and every `also_known_as` reference.
    pub fn references(&self) -> impl Iterator<Item = &Reference> {
        std::iter::once(&self.subject).chain(&self.also_known_as)
    }

    /// The references flexpool can hold: units and metering points.
    pub fn ours(&self) -> impl Iterator<Item = &Reference> {
        self.references()
            .filter(|r| matches!(r.kind, Kind::Unit | Kind::MeteringPoint))
    }
}

/// The consumer's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
#[schema(as = ErasureOutcome)]
#[allow(missing_docs, reason = "the profile's own enumeration")]
pub enum Outcome {
    Erased,
    Anonymised,
    NoneHeld,
    Retained,
    Pending,
}

/// The `erasure@1` confirmation (`urn:open-utility-stack:erasure:1:confirmation`) document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs, reason = "fields as the profile names them")]
pub struct Confirmation {
    pub profile: String,
    pub subject: Reference,
    pub erasure: String,
    pub consumer: String,
    #[schema(value_type = String)]
    pub done_at: Timestamp,
    pub outcome: Outcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retained: Option<Vec<Retained>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    pub expected_by: Option<Date>,
}

fn scheme(s: &str) -> bool {
    let mut chars = s.chars();
    s.len() <= 32
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The `erasure@1` document an event carries.
///
/// # Errors
/// Data `erasure@1` does not allow: an unknown field, a blank or overlong reference id, a
/// scheme that is not a lowercase name.
pub fn read(data: Value) -> Result<Erasure> {
    let erasure: Erasure =
        serde_json::from_value(data).map_err(|e| Error::new("data", e.to_string()))?;
    if erasure.profile != "erasure@1" {
        return Err(Error::new(
            "profile",
            format!("{:?} is not erasure@1", erasure.profile),
        ));
    }
    for (i, r) in erasure.references().enumerate() {
        let field = if i == 0 {
            "subject".to_owned()
        } else {
            format!("also_known_as[{}]", i - 1)
        };
        if r.id.trim().is_empty() || r.id.chars().count() > 160 {
            return Err(Error::new(
                format!("{field}.id"),
                "must hold 1 to 160 characters, not only spaces",
            ));
        }
        if let Some(s) = &r.scheme
            && !scheme(s)
        {
            return Err(Error::new(
                format!("{field}.scheme"),
                format!("{s:?} is not a lowercase scheme name of at most 32 characters"),
            ));
        }
    }
    Ok(erasure)
}

/// One thing flexpool holds about a matched reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Holding {
    /// The unit is in the portfolio.
    Portfolio {
        /// The asset id.
        asset: String,
    },
    /// An offer an order accepted named the unit: an accounting voucher.
    Offer {
        /// The asset id.
        asset: String,
        /// The day the offer was created.
        day: Date,
    },
    /// The alarm journal names the unit id.
    Journal {
        /// The asset id.
        asset: String,
    },
}

/// What a person must do before flexpool can confirm.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(tag = "action", rename_all = "kebab-case")]
pub enum Action {
    /// Remove the asset's row from `assets.csv` (and any slice of it from `portfolio.toml`),
    /// then restart flexpoold.
    RemoveFromPortfolio {
        /// The asset id.
        asset: String,
    },
}

/// flexpool's answer to one erasure.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// A confirmation that is true.
    Confirm(Confirmation),
    /// What a person must do first, and the `pending` confirmation sent meanwhile.
    Act(Vec<Action>, Confirmation),
}

/// The answer to the erasure event `erasure_id`, given what flexpool `holds` for its
/// references, as `consumer` at `done_at`, on the civil day `today`.
///
/// # Errors
/// An event id of more than the 256 characters a confirmation can name (CE-1).
pub fn answer(
    erasure: &Erasure,
    erasure_id: &str,
    holds: &[Holding],
    consumer: &str,
    done_at: Timestamp,
    today: Date,
) -> Result<Answer> {
    if erasure_id.trim().is_empty() || erasure_id.chars().count() > 256 {
        return Err(Error::new(
            "id",
            "a confirmation names the erasure event by an id of 1 to 256 characters",
        ));
    }
    let actions: Vec<Action> = holds
        .iter()
        .filter_map(|h| match h {
            Holding::Portfolio { asset } => Some(Action::RemoveFromPortfolio {
                asset: asset.clone(),
            }),
            _ => None,
        })
        .collect();
    if !actions.is_empty() {
        let expected_by = today.checked_add(PENDING_DAYS.days()).unwrap_or(Date::MAX);
        let pending = Confirmation {
            profile: "erasure@1".into(),
            subject: erasure.subject.clone(),
            erasure: erasure_id.into(),
            consumer: consumer.into(),
            done_at,
            outcome: Outcome::Pending,
            retained: None,
            expected_by: Some(expected_by),
        };
        return Ok(Answer::Act(actions, pending));
    }
    let mut until: Option<Date> = None;
    let mut anonymised = false;
    for h in holds {
        match h {
            Holding::Offer { day, .. } => {
                let kept = day
                    .checked_add((RETENTION_YEARS).years())
                    .ok()
                    .and_then(|d| Date::new(d.year(), 12, 31).ok())
                    .unwrap_or(Date::MAX);
                if kept >= today {
                    until = until.max(Some(kept));
                } else {
                    anonymised = true;
                }
            }
            Holding::Journal { .. } => anonymised = true,
            Holding::Portfolio { .. } => {}
        }
    }
    let retained = until.map(|until| {
        vec![Retained {
            category: CATEGORY.into(),
            basis: NORM.into(),
            until,
        }]
    });
    let outcome = match (&retained, anonymised) {
        (Some(_), _) => Outcome::Retained,
        (None, true) => Outcome::Anonymised,
        (None, false) => Outcome::NoneHeld,
    };
    Ok(Answer::Confirm(Confirmation {
        profile: "erasure@1".into(),
        subject: erasure.subject.clone(),
        erasure: erasure_id.into(),
        consumer: consumer.into(),
        done_at,
        outcome,
        retained,
        expected_by: None,
    }))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests fail loudly")]

    use super::*;
    use crate::profiles::tests::flex::fixture;

    fn erasure() -> Erasure {
        read(serde_json::from_str(&fixture("erasure@1").unwrap()).unwrap()).unwrap()
    }

    fn at() -> (Timestamp, Date) {
        (
            "2026-11-29T10:00:00Z".parse().unwrap(),
            Date::new(2026, 11, 29).unwrap(),
        )
    }

    #[test]
    fn the_example_reads_and_names_no_unit_of_ours() {
        let e = erasure();
        assert_eq!(e.references().count(), 3);
        assert_eq!(
            e.ours().count(),
            0,
            "a party, an account and a contract: not flexpool's mappings"
        );
        let (now, today) = at();
        let Answer::Confirm(c) = answer(&e, "0193a1b2", &[], "flexpool", now, today).unwrap()
        else {
            panic!("no confirmation")
        };
        assert_eq!(c.outcome, Outcome::NoneHeld);
        assert_eq!(c.retained, None);
    }

    #[test]
    fn a_unit_in_the_portfolio_needs_a_person_first() {
        let (now, today) = at();
        let holds = [
            Holding::Portfolio {
                asset: "home-1-bat".into(),
            },
            Holding::Journal {
                asset: "home-1-bat".into(),
            },
        ];
        let a = answer(&erasure(), "e-1", &holds, "flexpool", now, today).unwrap();
        let Answer::Act(actions, pending) = a else {
            panic!("a person acts first")
        };
        assert_eq!(
            actions,
            [Action::RemoveFromPortfolio {
                asset: "home-1-bat".into()
            }]
        );
        // 013-flex-market/SR-017: received, no longer used, the final answer by a month on.
        assert_eq!(pending.outcome, Outcome::Pending);
        assert_eq!(pending.expected_by, Date::new(2026, 12, 29).ok());
        assert!(pending.retained.is_none());
        assert_eq!(pending.erasure, "e-1");
    }

    #[test]
    fn settlement_records_are_retained_and_the_journal_is_anonymised() {
        let (now, today) = at();
        let offer = |y, m, d| Holding::Offer {
            asset: "a".into(),
            day: Date::new(y, m, d).unwrap(),
        };
        let Answer::Confirm(c) = answer(
            &erasure(),
            "e-1",
            &[offer(2026, 12, 1), offer(2025, 3, 1)],
            "flexpool",
            now,
            today,
        )
        .unwrap() else {
            panic!()
        };
        assert_eq!(c.outcome, Outcome::Retained);
        assert_eq!(
            c.retained.unwrap()[0].until,
            Date::new(2034, 12, 31).unwrap()
        );
        let Answer::Confirm(c) = answer(
            &erasure(),
            "e-1",
            &[offer(2017, 6, 1), Holding::Journal { asset: "a".into() }],
            "flexpool",
            now,
            today,
        )
        .unwrap() else {
            panic!()
        };
        assert_eq!((c.outcome, c.retained), (Outcome::Anonymised, None));
        assert!(answer(&erasure(), &"x".repeat(257), &[], "flexpool", now, today).is_err());
    }

    #[test]
    fn a_confirmation_matches_the_profile_example_shape() {
        let example: Value =
            serde_json::from_str(&fixture("erasure@1.confirmation").unwrap()).unwrap();
        let c: Confirmation = serde_json::from_value(example.clone()).unwrap();
        assert_eq!(serde_json::to_value(&c).unwrap(), example);
        let mut bad = erasure();
        bad.subject.scheme = Some("Esales".into());
        assert_eq!(
            read(serde_json::to_value(bad).unwrap()).unwrap_err().field,
            "subject.scheme"
        );
    }
}
