//! Fahrplan acceptance (050): what came of each Bilanzkreis's Fahrplan after mako submitted it.
//!
//! mako reports every answer as a `fahrplan-acceptance@1` event on the signed intake. An answer
//! lands only on what flexpool handed over: the first read of a nomination revision is journaled
//! ([`Kind::Nominated`]), and an answer must name a served day and revision, its release digest, a
//! Bilanzkreis of that revision and the route's submitter. Per day and Bilanzkreis there is one ESS
//! document id; a version belongs to one revision and versions grow with revisions.
//!
//! An AS4 receipt is transport: it makes a submission `delivered` and never moves it further or
//! back. A negative acknowledgement (A17) or an anomaly report (A16) rejects it; a confirmation
//! report (A07 intermediate, A08 final) accepts it with the confirmed Bilanzkreis summary, which
//! is compared quarter by quarter with what was nominated. A17 and A08 are final for their
//! version. Accepted answers are journaled ([`Kind::Answered`]) before they count, and replayed
//! through the same checks at start.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, Once, PoisonError};

use flexpool_alarms::{Action, Kind};
use flexpool_core::calendar::BusinessDay;
use serde::{Deserialize, Serialize};
use time::Date;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use utoipa::ToSchema;

use crate::alarms::Alarms;
use crate::book::NominationView;
use crate::events::Inbound;

/// Reasons a rejection may carry.
pub const MAX_REASONS: usize = 20;
/// Characters in one reason's text.
pub const MAX_REASON_TEXT: usize = 500;
/// Counterparties in one Bilanzkreis summary.
pub const MAX_COUNTERPARTIES: usize = 16;
/// The highest ESS document version.
pub const MAX_VERSION: u32 = 999_999;
/// Characters in an ESS identification (EIC, MP-ID, document id).
const MAX_ID: usize = 35;
/// Characters in an evidence document id (an AS4 message id may be long).
const MAX_EVIDENCE_ID: usize = 255;

/// Where a submission stands, as mako reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    /// The AS4 receipt: the TSO's gateway has the document. Not a business answer.
    Delivered,
    /// The TSO refused it (A17 negative acknowledgement, A16 anomaly report).
    Rejected,
    /// The TSO confirmed it (A07 intermediate, A08 final confirmation report).
    Accepted,
}

/// What the stage rests on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub enum AnswerEvidenceKind {
    /// The AS4 receipt.
    #[serde(rename = "as4-receipt")]
    As4Receipt,
    /// ESS acknowledgement document, negative.
    A17,
    /// ESS anomaly report.
    A16,
    /// ESS intermediate confirmation report.
    A07,
    /// ESS final confirmation report.
    A08,
}

impl AnswerEvidenceKind {
    /// The one stage this evidence can carry.
    const fn stage(self) -> Stage {
        match self {
            Self::As4Receipt => Stage::Delivered,
            Self::A17 | Self::A16 => Stage::Rejected,
            Self::A07 | Self::A08 => Stage::Accepted,
        }
    }

    /// Final for its version: nothing after it changes the answer.
    const fn is_final(self) -> bool {
        matches!(self, Self::A17 | Self::A08)
    }
}

/// The document a stage rests on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AnswerEvidence {
    /// `as4-receipt`, `A17`, `A16`, `A07` or `A08`.
    pub kind: AnswerEvidenceKind,
    /// The receipt's AS4 message id, or the ESS document's identification.
    pub document_id: String,
}

/// One reason the TSO gave.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AnswerReason {
    /// The ENTSO-E reason code, such as `A02`.
    pub code: String,
    /// The TSO's text.
    pub text: String,
}

/// One counterparty's series: whole kW per quarter, both directions ≥ 0.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Flow {
    /// The other Bilanzkreis (EIC).
    pub counterparty: String,
    /// Out of the Bilanzkreis, kW per quarter.
    pub sell_kw: Vec<i64>,
    /// Into the Bilanzkreis, kW per quarter.
    pub buy_kw: Vec<i64>,
}

/// Which ESS document a submission is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Submission {
    /// ESS `DocumentIdentification`: one per day and Bilanzkreis.
    pub document_id: String,
    /// ESS `DocumentVersion`, 1 to 999 999.
    pub version: u32,
    /// Who transmitted it over AS4 (MP-ID), when the route names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submitter: Option<String>,
}

/// A `fahrplan-acceptance@1` document: one answer to one submission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    /// Delivery day (Berlin), `YYYY-MM-DD`.
    pub day: String,
    /// The Bilanzkreis (EIC), the ESS sender.
    pub balance_group: String,
    /// The nomination revision submitted.
    pub revision: String,
    /// The nomination's `release.digest` (64 hex digits).
    pub release_digest: String,
    /// The ESS document.
    pub submission: Submission,
    /// `delivered`, `rejected` or `accepted`.
    pub stage: Stage,
    /// When the receipt or the TSO's document was issued (RFC 3339).
    pub at: String,
    /// What the stage rests on.
    pub evidence: AnswerEvidence,
    /// Why it was rejected; only with `rejected`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<AnswerReason>,
    /// The confirmed Bilanzkreis summary per counterparty; only with `accepted`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub summary: Vec<Flow>,
}

/// An identification: 1 to `max` printable ASCII characters.
fn ident(field: &str, value: &str, max: usize) -> Result<(), String> {
    if value.is_empty() || value.len() > max || !value.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(format!(
            "{field}: {value:?} is not 1 to {max} printable ASCII characters"
        ));
    }
    Ok(())
}

/// A SHA-256 as the nomination prints it: `revision` with the `sha256:` prefix, the release
/// digest as bare hex.
fn digest(field: &str, value: &str, prefixed: bool) -> Result<(), String> {
    let hex = if prefixed {
        value.strip_prefix("sha256:").unwrap_or_default()
    } else {
        value
    };
    if hex.len() != 64 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        let form = if prefixed { "sha256: and 64" } else { "64" };
        return Err(format!(
            "{field}: {value:?} is not {form} lowercase hex digits"
        ));
    }
    Ok(())
}

impl Answer {
    /// Reads `data` as an answer and checks everything it can say about itself.
    ///
    /// # Errors
    /// A sentence starting with the field that is wrong.
    pub fn read(data: serde_json::Value) -> Result<(Self, Date), String> {
        let a: Self =
            serde_json::from_value(data).map_err(|e| format!("fahrplan-acceptance@1: {e}"))?;
        let day = Date::parse(
            &a.day,
            time::macros::format_description!("[year]-[month]-[day]"),
        )
        .map_err(|_| format!("day: {:?} is not YYYY-MM-DD", a.day))?;
        ident("balance_group", &a.balance_group, MAX_ID)?;
        digest("revision", &a.revision, true)?;
        digest("release_digest", &a.release_digest, false)?;
        ident("submission.document_id", &a.submission.document_id, MAX_ID)?;
        if !(1..=MAX_VERSION).contains(&a.submission.version) {
            return Err(format!(
                "submission.version: {} is not 1 to {MAX_VERSION}",
                a.submission.version
            ));
        }
        if let Some(s) = &a.submission.submitter {
            ident("submission.submitter", s, MAX_ID)?;
        }
        OffsetDateTime::parse(&a.at, &Rfc3339)
            .map_err(|_| format!("at: {:?} is not an RFC 3339 instant", a.at))?;
        ident(
            "evidence.document_id",
            &a.evidence.document_id,
            MAX_EVIDENCE_ID,
        )?;
        if a.evidence.kind.stage() != a.stage {
            return Err(format!(
                "evidence.kind: {:?} cannot carry the stage {:?} (as4-receipt: delivered; A17, A16: rejected; A07, A08: accepted)",
                a.evidence.kind, a.stage
            ));
        }
        match a.stage {
            Stage::Rejected if a.reasons.is_empty() || a.reasons.len() > MAX_REASONS => {
                return Err(format!("reasons: a rejection gives 1 to {MAX_REASONS}"));
            }
            Stage::Delivered | Stage::Accepted if !a.reasons.is_empty() => {
                return Err("reasons: only a rejection gives reasons".into());
            }
            _ => {}
        }
        for r in &a.reasons {
            if r.code.is_empty()
                || r.code.len() > 8
                || !r.code.bytes().all(|b| b.is_ascii_alphanumeric())
            {
                return Err(format!(
                    "reasons: code {:?} is not 1 to 8 letters and digits",
                    r.code
                ));
            }
            if r.text.chars().count() > MAX_REASON_TEXT || r.text.chars().any(char::is_control) {
                return Err(format!(
                    "reasons: the text of {} is longer than {MAX_REASON_TEXT} characters or has control characters",
                    r.code
                ));
            }
        }
        match a.stage {
            Stage::Accepted if a.summary.is_empty() || a.summary.len() > MAX_COUNTERPARTIES => {
                return Err(format!(
                    "summary: a confirmation carries 1 to {MAX_COUNTERPARTIES} counterparties"
                ));
            }
            Stage::Delivered | Stage::Rejected if !a.summary.is_empty() => {
                return Err("summary: only a confirmation carries the Bilanzkreis summary".into());
            }
            _ => {}
        }
        let mut seen = BTreeSet::new();
        for f in &a.summary {
            ident("summary.counterparty", &f.counterparty, MAX_ID)?;
            if !seen.insert(&f.counterparty) {
                return Err(format!("summary: counterparty {} twice", f.counterparty));
            }
            if f.sell_kw.iter().chain(&f.buy_kw).any(|k| *k < 0) {
                return Err(format!("summary: {} has a negative kW", f.counterparty));
            }
        }
        Ok((a, day))
    }
}

/// One Bilanzkreis as handed over in one revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ServedGroup {
    balance_group: String,
    /// The route's submitter, when every pool of the group names the same one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    submitter: Option<String>,
    /// The pools disagree on the submitter: no answer can be matched.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    mixed_submitters: bool,
    pools: Vec<String>,
    /// The nominated sums per counterparty.
    flows: Vec<Flow>,
}

/// A nomination revision as handed over: the text of a [`Kind::Nominated`] record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Served {
    day: String,
    revision: String,
    release_digest: String,
    quarters: u16,
    groups: Vec<ServedGroup>,
}

impl Served {
    fn of(n: &NominationView) -> Self {
        let mut groups: BTreeMap<String, ServedGroup> = BTreeMap::new();
        for p in &n.pools {
            let Some(route) = &p.route else { continue };
            let g = groups
                .entry(route.balance_group.clone())
                .or_insert_with(|| ServedGroup {
                    balance_group: route.balance_group.clone(),
                    submitter: route.submitter.clone(),
                    mixed_submitters: false,
                    pools: Vec::new(),
                    flows: Vec::new(),
                });
            if g.submitter != route.submitter {
                g.mixed_submitters = true;
                g.submitter = None;
            }
            g.pools.push(p.pool.clone());
            let quarters = usize::from(n.quarters);
            let f = match g
                .flows
                .iter()
                .position(|f| f.counterparty == route.counterparty)
            {
                Some(i) => &mut g.flows[i],
                None => {
                    g.flows.push(Flow {
                        counterparty: route.counterparty.clone(),
                        sell_kw: vec![0; quarters],
                        buy_kw: vec![0; quarters],
                    });
                    g.flows.last_mut().unwrap_or_else(|| unreachable!())
                }
            };
            for (sum, kw) in f.sell_kw.iter_mut().zip(&p.sell_kw) {
                *sum += kw;
            }
            for (sum, kw) in f.buy_kw.iter_mut().zip(&p.buy_kw) {
                *sum += kw;
            }
        }
        let mut groups: Vec<ServedGroup> = groups.into_values().collect();
        for g in &mut groups {
            g.pools.sort();
            g.flows.sort_by(|a, b| a.counterparty.cmp(&b.counterparty));
        }
        Self {
            day: n.day.clone(),
            revision: n.revision.clone(),
            release_digest: n.release.digest.clone(),
            quarters: n.quarters,
            groups,
        }
    }

    fn group(&self, balance_group: &str) -> Option<&ServedGroup> {
        self.groups
            .iter()
            .find(|g| g.balance_group == balance_group)
    }
}

/// FlowDirection of a flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum FlowDirection {
    /// Out of the Bilanzkreis.
    Sell,
    /// Into the Bilanzkreis.
    Buy,
}

/// A quarter the TSO confirmed differently from the nomination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ConfirmedDifference {
    /// The other Bilanzkreis.
    pub counterparty: String,
    /// Sell or buy.
    pub direction: FlowDirection,
    /// Its start (RFC 3339, UTC).
    pub start: String,
    /// What flexpool nominated, kW.
    pub nominated_kw: i64,
    /// What the TSO confirmed, kW.
    pub confirmed_kw: i64,
}

/// One answer as it counts.
#[derive(Debug, Clone)]
struct Entry {
    answer: Answer,
    differences: Vec<ConfirmedDifference>,
    source: String,
    id: String,
}

#[derive(Debug, Clone, Default)]
struct Version {
    revision: String,
    entries: Vec<Entry>,
}

impl Version {
    /// The latest business answer, if any.
    fn business(&self) -> Option<&Entry> {
        self.entries
            .iter()
            .rev()
            .find(|e| e.answer.stage != Stage::Delivered)
    }

    fn state(&self) -> (AcceptanceState, Option<&Entry>) {
        match self.business() {
            Some(e) if e.answer.stage == Stage::Rejected => (AcceptanceState::Rejected, Some(e)),
            Some(e) if e.differences.is_empty() => (AcceptanceState::Accepted, Some(e)),
            Some(e) => (AcceptanceState::AcceptedWithDifferences, Some(e)),
            None => (AcceptanceState::Delivered, self.entries.last()),
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Group {
    document_id: Option<String>,
    versions: BTreeMap<u32, Version>,
}

/// What an answer does.
#[derive(Debug)]
enum Verdict {
    /// It counts: journal, then apply.
    Apply(Box<Entry>),
    /// Already counted.
    Duplicate(String),
    /// Received, changes nothing.
    Unchanged(String),
}

#[derive(Debug, Default)]
struct Ledger {
    /// In journal order.
    served: Vec<Served>,
    groups: BTreeMap<(String, String), Group>,
    events: BTreeSet<(String, String)>,
}

impl Ledger {
    fn served(&self, day: &str, revision: &str) -> Option<(usize, &Served)> {
        self.served
            .iter()
            .enumerate()
            .find(|(_, s)| s.day == day && s.revision == revision)
    }

    fn rank(&self, day: &str, revision: &str) -> usize {
        self.served(day, revision).map_or(usize::MAX, |(i, _)| i)
    }

    /// Checks `a` from `source` + `id` against what was handed over and answered before.
    fn check(&self, a: Answer, day: Date, source: &str, id: &str) -> Result<Verdict, String> {
        if self.events.contains(&(source.to_owned(), id.to_owned())) {
            return Ok(Verdict::Duplicate(
                "already received from this source (CE-1)".into(),
            ));
        }
        let Some((rank, served)) = self.served(&a.day, &a.revision) else {
            return Err(format!(
                "revision: {} was never handed over for {}; an answer names a revision mako read from the nomination",
                a.revision, a.day
            ));
        };
        if served.release_digest != a.release_digest {
            return Err(format!(
                "release_digest: revision {} was handed over with release {}, not {}",
                a.revision, served.release_digest, a.release_digest
            ));
        }
        let Some(group) = served.group(&a.balance_group) else {
            return Err(format!(
                "balance_group: {} is not nominated in revision {}",
                a.balance_group, a.revision
            ));
        };
        if group.mixed_submitters {
            return Err(format!(
                "submission.submitter: the pools of {} name different submitters; fix the routes and release again",
                a.balance_group
            ));
        }
        if group.submitter != a.submission.submitter {
            return Err(format!(
                "submission.submitter: the route of {} names {}, the answer {}",
                a.balance_group,
                group.submitter.as_deref().unwrap_or("none"),
                a.submission.submitter.as_deref().unwrap_or("none")
            ));
        }
        let quarters = usize::from(served.quarters);
        for f in &a.summary {
            if f.sell_kw.len() != quarters || f.buy_kw.len() != quarters {
                return Err(format!(
                    "summary: {} must have {quarters} quarters in each direction",
                    f.counterparty
                ));
            }
            if !group.flows.iter().any(|g| g.counterparty == f.counterparty) {
                return Err(format!(
                    "summary: {} is not a counterparty nominated for {}",
                    f.counterparty, a.balance_group
                ));
            }
        }
        let key = (a.day.clone(), a.balance_group.clone());
        let empty = Group::default();
        let known = self.groups.get(&key).unwrap_or(&empty);
        if let Some(doc) = &known.document_id
            && *doc != a.submission.document_id
        {
            return Err(format!(
                "submission.document_id: {} is the ESS document of {} and {}; every version keeps it",
                doc, a.day, a.balance_group
            ));
        }
        let v = a.submission.version;
        match known.versions.get(&v) {
            Some(version) if version.revision != a.revision => {
                return Err(format!(
                    "submission.version: {v} is the version of revision {}, not of {}",
                    version.revision, a.revision
                ));
            }
            Some(_) => {}
            None => {
                for (other, version) in &known.versions {
                    let r = self.rank(&a.day, &version.revision);
                    if (r < rank && v <= *other) || (r > rank && v >= *other) {
                        return Err(format!(
                            "submission.version: {v} does not follow revision order: version {other} belongs to {} revision {}",
                            if r < rank { "the earlier" } else { "the later" },
                            version.revision
                        ));
                    }
                }
            }
        }
        let entries = known
            .versions
            .get(&v)
            .map(|x| x.entries.as_slice())
            .unwrap_or_default();
        let same_document = entries.iter().find(|e| e.answer.evidence == a.evidence);
        if let Some(e) = same_document {
            return if e.answer.stage == a.stage
                && e.answer.reasons == a.reasons
                && e.answer.summary == a.summary
            {
                Ok(Verdict::Duplicate(format!(
                    "{:?} {} is already recorded",
                    a.evidence.kind, a.evidence.document_id
                )))
            } else {
                Err(format!(
                    "evidence.document_id: {} was answered differently before",
                    a.evidence.document_id
                ))
            };
        }
        let business = entries
            .iter()
            .rev()
            .find(|e| e.answer.stage != Stage::Delivered);
        if a.stage == Stage::Delivered {
            if let Some(b) = business {
                return Ok(Verdict::Unchanged(format!(
                    "a receipt never changes a business answer: version {v} has {:?} {}",
                    b.answer.evidence.kind, b.answer.evidence.document_id
                )));
            }
        } else if let Some(b) = business.filter(|b| b.answer.evidence.kind.is_final()) {
            return Err(format!(
                "submission.version: version {v} has the final answer {:?} {}; a new answer needs a new version",
                b.answer.evidence.kind, b.answer.evidence.document_id
            ));
        }
        let differences = differences(group, &a.summary, day);
        Ok(Verdict::Apply(Box::new(Entry {
            answer: a,
            differences,
            source: source.to_owned(),
            id: id.to_owned(),
        })))
    }

    fn apply(&mut self, e: Entry) {
        self.events.insert((e.source.clone(), e.id.clone()));
        let g = self
            .groups
            .entry((e.answer.day.clone(), e.answer.balance_group.clone()))
            .or_default();
        g.document_id
            .get_or_insert_with(|| e.answer.submission.document_id.clone());
        let v = g.versions.entry(e.answer.submission.version).or_default();
        v.revision.clone_from(&e.answer.revision);
        v.entries.push(e);
    }
}

/// Every quarter where `summary` differs from `group`'s nominated flows; a nominated
/// counterparty the summary leaves out is confirmed at zero.
fn differences(group: &ServedGroup, summary: &[Flow], day: Date) -> Vec<ConfirmedDifference> {
    if summary.is_empty() {
        return Vec::new();
    }
    let starts: Vec<String> = BusinessDay::new(day)
        .map(|d| {
            d.quarters()
                .map(|q| q.start().format(&Rfc3339).unwrap_or_default())
                .collect()
        })
        .unwrap_or_default();
    let mut out = Vec::new();
    for n in &group.flows {
        let confirmed = summary.iter().find(|f| f.counterparty == n.counterparty);
        for (direction, nominated, got) in [
            (
                FlowDirection::Sell,
                &n.sell_kw,
                confirmed.map(|f| &f.sell_kw),
            ),
            (FlowDirection::Buy, &n.buy_kw, confirmed.map(|f| &f.buy_kw)),
        ] {
            for (q, kw) in nominated.iter().enumerate() {
                let c = got.and_then(|g| g.get(q)).copied().unwrap_or(0);
                if c != *kw {
                    out.push(ConfirmedDifference {
                        counterparty: n.counterparty.clone(),
                        direction,
                        start: starts.get(q).cloned().unwrap_or_default(),
                        nominated_kw: *kw,
                        confirmed_kw: c,
                    });
                }
            }
        }
    }
    out
}

/// What an answer's journal record holds.
#[derive(Debug, Serialize, Deserialize)]
struct Recorded {
    source: String,
    id: String,
    answer: Answer,
}

/// The state of a Bilanzkreis's submission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum AcceptanceState {
    /// Nothing came back for the current revision, or it was not handed over yet.
    Open,
    /// Only the AS4 receipt: the TSO has the document, its answer is open.
    Delivered,
    /// The TSO refused it.
    Rejected,
    /// The TSO confirmed what was nominated.
    Accepted,
    /// The TSO confirmed other quantities than nominated: deliver what it confirmed.
    AcceptedWithDifferences,
}

/// The ESS document of a submission.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AcceptanceSubmissionView {
    /// ESS document id.
    pub document_id: String,
    /// ESS version.
    pub version: u32,
    /// The AS4 submitter, if the route names one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub submitter: Option<String>,
}

/// An answer to an earlier revision.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SupersededAnswerView {
    /// The revision it answers.
    pub revision: String,
    /// Its ESS version.
    pub version: u32,
    /// What it came to.
    pub state: AcceptanceState,
    /// What it rests on.
    pub evidence: Option<AnswerEvidence>,
    /// When the TSO's document or the receipt was issued.
    pub at: Option<String>,
}

/// One Bilanzkreis of the day.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AcceptanceGroupView {
    /// The Bilanzkreis (EIC).
    pub balance_group: String,
    /// The pools nominated in it.
    pub pools: Vec<String>,
    /// Where the current revision stands.
    pub state: AcceptanceState,
    /// The answer is final for its version (A17, A08).
    #[serde(rename = "final")]
    pub is_final: bool,
    /// The latest ESS document of the current revision.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub submission: Option<AcceptanceSubmissionView>,
    /// What the state rests on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence: Option<AnswerEvidence>,
    /// When it was issued (RFC 3339).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// The TSO's reasons (rejected).
    pub reasons: Vec<AnswerReason>,
    /// Quarters confirmed other than nominated.
    pub differences: Vec<ConfirmedDifference>,
    /// Answers to earlier revisions, newest first.
    pub superseded: Vec<SupersededAnswerView>,
}

/// `GET /api/v1/book/day-ahead/acceptance`: what came of the day's Fahrplan per Bilanzkreis.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AcceptanceView {
    /// Delivery day (Berlin).
    pub day: String,
    /// The book's current nomination revision.
    pub revision: String,
    /// It was handed over (the nomination was read); if not, every Bilanzkreis is open.
    pub handed_over: bool,
    /// Per Bilanzkreis of the current nomination.
    pub groups: Vec<AcceptanceGroupView>,
}

/// What an accepted event did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answered {
    /// Journaled; the state follows it.
    Recorded(String),
    /// The same answer was recorded before.
    Duplicate(String),
    /// Received; it changes nothing (a receipt after a business answer).
    Unchanged(String),
}

/// The acceptance: the ledger and the journal it is folded from.
#[derive(Debug)]
pub struct Acceptance {
    alarms: Arc<Alarms>,
    ledger: Mutex<Ledger>,
    restored: Once,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Acceptance {
    /// Over `alarms`' journal; restored from it on first use.
    #[must_use]
    pub fn new(alarms: Arc<Alarms>) -> Arc<Self> {
        Arc::new(Self {
            alarms,
            ledger: Mutex::new(Ledger::default()),
            restored: Once::new(),
        })
    }

    /// Replays the journal's served revisions and answers through the same checks, in order.
    fn restore(&self) {
        self.restored.call_once(|| {
            let mut records = self.alarms.records_of(Kind::Nominated);
            records.extend(self.alarms.records_of(Kind::Answered));
            records.sort_by_key(|r| r.seq);
            let mut ledger = lock(&self.ledger);
            for r in records {
                let text = r.body.text.unwrap_or_default();
                if r.body.kind == Some(Kind::Nominated) {
                    match serde_json::from_str::<Served>(&text) {
                        Ok(s) => ledger.served.push(s),
                        Err(e) => tracing::error!(seq = r.seq, error = %e, "a handed-over nomination in the journal cannot be read"),
                    }
                    continue;
                }
                let replayed = serde_json::from_str::<Recorded>(&text)
                    .map_err(|e| e.to_string())
                    .and_then(|rec| {
                        let value = serde_json::to_value(&rec.answer).map_err(|e| e.to_string())?;
                        let (a, day) = Answer::read(value)?;
                        ledger.check(a, day, &rec.source, &rec.id)
                    });
                match replayed {
                    Ok(Verdict::Apply(e)) => ledger.apply(*e),
                    Ok(_) => {}
                    Err(e) => tracing::error!(seq = r.seq, error = %e, "a Fahrplan answer in the journal no longer passes its checks"),
                }
            }
        });
    }

    /// Records that `n` was handed over, once per day and revision, before it is returned.
    ///
    /// # Errors
    /// The journal cannot be written: nothing may be handed over.
    pub fn serve(&self, n: &NominationView, who: &str) -> Result<(), String> {
        self.restore();
        let mut ledger = lock(&self.ledger);
        if ledger.served(&n.day, &n.revision).is_some() {
            return Ok(());
        }
        let served = Served::of(n);
        let text = serde_json::to_string(&served).map_err(|e| e.to_string())?;
        self.alarms
            .act(
                who,
                Action::Trading {
                    kind: Kind::Nominated,
                    text,
                },
            )
            .map_err(|e| e.to_string())?;
        ledger.served.push(served);
        Ok(())
    }

    /// Takes one `fahrplan-acceptance@1` event from `sender`.
    ///
    /// # Errors
    /// A sentence naming the field that does not fit what was handed over or answered before.
    pub fn answer(&self, sender: &str, inbound: &Inbound) -> Result<Answered, String> {
        self.restore();
        let (a, day) = Answer::read(inbound.data.clone())?;
        let mut ledger = lock(&self.ledger);
        match ledger.check(a, day, &inbound.source, &inbound.id)? {
            Verdict::Duplicate(why) => Ok(Answered::Duplicate(why)),
            Verdict::Unchanged(why) => Ok(Answered::Unchanged(why)),
            Verdict::Apply(e) => {
                let detail = format!(
                    "{} version {}: {:?} ({:?} {})",
                    e.answer.balance_group,
                    e.answer.submission.version,
                    e.answer.stage,
                    e.answer.evidence.kind,
                    e.answer.evidence.document_id
                );
                let text = serde_json::to_string(&Recorded {
                    source: e.source.clone(),
                    id: e.id.clone(),
                    answer: e.answer.clone(),
                })
                .map_err(|e| e.to_string())?;
                // Journal before effect: an answer that is not recorded does not count.
                self.alarms
                    .act(
                        sender,
                        Action::Trading {
                            kind: Kind::Answered,
                            text,
                        },
                    )
                    .map_err(|e| {
                        format!("the answer could not be journaled, nothing changed: {e}")
                    })?;
                ledger.apply(*e);
                Ok(Answered::Recorded(detail))
            }
        }
    }

    /// Where the day of `current`, the book's nomination now, stands per Bilanzkreis.
    #[must_use]
    pub fn view(&self, current: &NominationView) -> AcceptanceView {
        self.restore();
        let ledger = lock(&self.ledger);
        let handed_over = ledger.served(&current.day, &current.revision).is_some();
        let now = Served::of(current);
        let groups = now
            .groups
            .iter()
            .map(|g| {
                let known = ledger
                    .groups
                    .get(&(current.day.clone(), g.balance_group.clone()));
                let mut view = AcceptanceGroupView {
                    balance_group: g.balance_group.clone(),
                    pools: g.pools.clone(),
                    state: AcceptanceState::Open,
                    is_final: false,
                    submission: None,
                    evidence: None,
                    at: None,
                    reasons: Vec::new(),
                    differences: Vec::new(),
                    superseded: Vec::new(),
                };
                let Some(known) = known else { return view };
                let mut by_revision: BTreeMap<&str, (u32, &Version)> = BTreeMap::new();
                for (v, version) in &known.versions {
                    by_revision.insert(&version.revision, (*v, version));
                }
                for (revision, (v, version)) in &by_revision {
                    let (state, entry) = version.state();
                    if *revision == current.revision {
                        view.state = state;
                        view.is_final = version
                            .business()
                            .is_some_and(|e| e.answer.evidence.kind.is_final());
                        view.submission = entry.map(|e| AcceptanceSubmissionView {
                            document_id: e.answer.submission.document_id.clone(),
                            version: *v,
                            submitter: e.answer.submission.submitter.clone(),
                        });
                        view.evidence = entry.map(|e| e.answer.evidence.clone());
                        view.at = entry.map(|e| e.answer.at.clone());
                        view.reasons = entry.map(|e| e.answer.reasons.clone()).unwrap_or_default();
                        view.differences = entry.map(|e| e.differences.clone()).unwrap_or_default();
                    } else {
                        view.superseded.push(SupersededAnswerView {
                            revision: (*revision).to_owned(),
                            version: *v,
                            state,
                            evidence: entry.map(|e| e.answer.evidence.clone()),
                            at: entry.map(|e| e.answer.at.clone()),
                        });
                    }
                }
                view.superseded
                    .sort_by_key(|s| std::cmp::Reverse(s.version));
                view
            })
            .collect();
        AcceptanceView {
            day: current.day.clone(),
            revision: current.revision.clone(),
            handed_over,
            groups,
        }
    }
}

/// One line for the journal view of a [`Kind::Nominated`] or [`Kind::Answered`] record.
#[must_use]
pub fn summary(kind: Kind, text: &str) -> String {
    if kind == Kind::Nominated {
        return serde_json::from_str::<Served>(text).map_or_else(
            |_| "a nomination was handed over".into(),
            |s| {
                let groups: Vec<&str> = s.groups.iter().map(|g| g.balance_group.as_str()).collect();
                format!(
                    "nomination {} of {} handed over: {}",
                    s.revision,
                    s.day,
                    groups.join(", ")
                )
            },
        );
    }
    serde_json::from_str::<Recorded>(text).map_or_else(
        |_| "a Fahrplan answer".into(),
        |r| {
            let a = r.answer;
            let stage = match a.stage {
                Stage::Delivered => "delivered",
                Stage::Rejected => "rejected",
                Stage::Accepted => "accepted",
            };
            format!(
                "Fahrplan {} {} version {}: {stage} ({:?} {})",
                a.day,
                a.balance_group,
                a.submission.version,
                a.evidence.kind,
                a.evidence.document_id
            )
        },
    )
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests fail loudly")]
mod tests {
    use super::*;

    fn group() -> ServedGroup {
        ServedGroup {
            balance_group: "11XFLEXPOOLNORDQ".into(),
            submitter: None,
            mixed_submitters: false,
            pools: vec!["nord".into()],
            flows: vec![
                Flow {
                    counterparty: "11XFLEXPOOL-TRDF".into(),
                    sell_kw: vec![0, 500, 0, 0],
                    buy_kw: vec![0; 4],
                },
                Flow {
                    counterparty: "11XFLEXPOOL-OTHR".into(),
                    sell_kw: vec![0, 0, 0, 200],
                    buy_kw: vec![0; 4],
                },
            ],
        }
    }

    /// 050-train-0-13/SR-011: a nominated counterparty the summary leaves out is confirmed at
    /// zero, so its nominated quarters differ; equal quarters are no difference.
    #[test]
    fn a_counterparty_left_out_is_confirmed_at_zero() {
        let day = time::macros::date!(2025 - 10 - 02);
        let summary = [Flow {
            counterparty: "11XFLEXPOOL-TRDF".into(),
            sell_kw: vec![0, 500, 0, 0],
            buy_kw: vec![0; 4],
        }];
        let d = differences(&group(), &summary, day);
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].counterparty, "11XFLEXPOOL-OTHR");
        assert_eq!((d[0].nominated_kw, d[0].confirmed_kw), (200, 0));
        assert_eq!(d[0].start, "2025-10-01T22:45:00Z");
    }

    /// A rejection as the profile's example has it.
    fn rejection() -> serde_json::Value {
        serde_json::from_str(include_str!(
            "../../../examples/fahrplan-acceptance/fahrplan-acceptance@1.example.json"
        ))
        .unwrap()
    }

    /// 050-train-0-13/SR-007: more than 20 reasons, or a reason over 500 characters, is refused.
    #[test]
    fn too_many_or_too_long_reasons_are_refused() {
        assert!(Answer::read(rejection()).is_ok());
        let mut many = rejection();
        many["reasons"] = serde_json::Value::Array(vec![many["reasons"][0].clone(); 21]);
        assert!(Answer::read(many).unwrap_err().starts_with("reasons"));
        let mut long = rejection();
        long["reasons"][0]["text"] = "x".repeat(501).into();
        assert!(Answer::read(long).unwrap_err().starts_with("reasons"));
    }

    /// 050-train-0-13/SR-008: a reason text or an identifier with a control character is refused.
    #[test]
    fn control_characters_are_refused() {
        let mut newline = rejection();
        newline["reasons"][0]["text"] = "Gegenfahrplan\nfehlt".into();
        assert!(Answer::read(newline).unwrap_err().starts_with("reasons"));
        let mut id = rejection();
        id["evidence"]["document_id"] = "ACK\u{1b}[2J".into();
        assert!(Answer::read(id).unwrap_err().starts_with("evidence"));
    }

    /// 050-train-0-13/SR-008: the journal view of an answer is one line, whatever it holds.
    #[test]
    fn the_journal_line_names_the_answer() {
        assert_eq!(summary(Kind::Answered, "{"), "a Fahrplan answer");
        assert_eq!(
            summary(Kind::Nominated, "x"),
            "a nomination was handed over"
        );
    }
}
