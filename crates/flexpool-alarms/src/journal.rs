//! The journal: append-only records, each chained to its predecessor (SR-002).

use std::collections::VecDeque;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The `prev` of the first record.
pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";
/// Records kept in memory; older ones stay in the file (SR-007).
pub const MAX_RECORDS: usize = 50_000;

/// What happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// An alarm was raised.
    Raised,
    /// Its condition cleared.
    Cleared,
    /// An operator acknowledged it.
    Acknowledged,
    /// An operator shelved it.
    Shelved,
    /// An operator took it off the shelf.
    Unshelved,
    /// Its shelving time ended.
    Returned,
    /// An operator wrote a note.
    Note,
    /// An operator accepted the shift handover.
    HandoverAccepted,
    /// A trader released the day-ahead orders of a plan; `text` names the plan and digest.
    Released,
    /// A trader released the IDA1 change of a day's position; `text` names the digests
    /// of the position it starts from and its own (030).
    ReleasedIda1,
    /// The same for IDA2 (045).
    ReleasedIda2,
    /// The same for IDA3 (045).
    ReleasedIda3,
    /// A trader released the balancing capacity bids of a day; `text` names the families, the
    /// inputs and the digest (031).
    ReleasedBalancing,
    /// Released orders were withdrawn before their gate.
    Withdrawn,
    /// A person rehearsed the PQ operating test of a reserve group in the sandbox; `text` names
    /// the inputs, the fingerprints, the result and the digest of its seconds (032).
    PqRehearsal,
    /// A trader halted trading — the kill switch; `text` is the reason.
    Halted,
    /// A trader resumed trading; `text` is the reason.
    Resumed,
    /// An event is owed to `receivers` with exactly the bytes whose SHA-256 is `digest`; `text`
    /// is its type. Again for one receiver when a person resends it.
    Owed,
    /// `receiver` accepted `event` with HTTP `status`.
    Delivered,
    /// The day-ahead nomination of a revision was handed over for the first time; `text` is what
    /// was handed over per Bilanzkreis, as JSON (050).
    Nominated,
    /// An answer to a submitted Fahrplan was accepted; `text` is the answer as received, as JSON
    /// (050).
    Answered,
    /// `event` did not reach `receiver`: out of retries, or the spooled bytes were missing or
    /// altered; `status` is the last HTTP status, if any, `text` the reason.
    Failed,
}

impl Kind {
    /// A trading event of the book, not an alarm's.
    #[must_use]
    pub const fn is_trading(self) -> bool {
        matches!(
            self,
            Self::Released
                | Self::ReleasedIda1
                | Self::ReleasedIda2
                | Self::ReleasedIda3
                | Self::ReleasedBalancing
                | Self::Withdrawn
                | Self::Halted
                | Self::Resumed
        )
    }

    /// A fact of the Fahrplan acceptance: what was handed over and what came back (050).
    #[must_use]
    pub const fn is_fahrplan(self) -> bool {
        matches!(self, Self::Nominated | Self::Answered)
    }

    /// A fact of the outbox: what is owed to a receiver and what came of it.
    #[must_use]
    pub const fn is_delivery(self) -> bool {
        matches!(self, Self::Owed | Self::Delivered | Self::Failed)
    }
}

/// A record before it is chained.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Body {
    /// When, Unix seconds.
    pub at: i64,
    /// What happened.
    pub kind: Option<Kind>,
    /// The alarm, `<rule>/<subject>`.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub alarm: Option<String>,
    /// Its priority (raised).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub priority: Option<u8>,
    /// Who acted (operator actions).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub who: Option<String>,
    /// A note or a shelving reason.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub text: Option<String>,
    /// Shelved until, Unix seconds.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub until: Option<i64>,
    /// Affected assets (raised).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub affected: Option<u32>,
    /// The event's id (outbox records). Never its bytes: they may name a person (Art. 17 GDPR).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub event: Option<String>,
    /// `sha256:<hex>` of the event's exact bytes (owed).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub digest: Option<String>,
    /// The receivers it is owed to, by key — never a URL, which may carry a credential (owed).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub receivers: Option<Vec<String>>,
    /// One receiver, by key (delivered, failed).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub receiver: Option<String>,
    /// The receiver's HTTP status (delivered, failed).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub status: Option<u16>,
}

/// A chained record, one JSON line in the journal file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// 1, 2, 3 … without gaps.
    pub seq: u64,
    /// The record's content.
    #[serde(flatten)]
    pub body: Body,
    /// The predecessor's hash.
    pub prev: String,
    /// SHA-256 over `prev`, `seq` and the body.
    pub hash: String,
}

impl Record {
    /// What happened (every chained record has a kind).
    #[must_use]
    pub fn kind(&self) -> Option<Kind> {
        self.body.kind
    }

    /// The record as one JSON line (no newline inside: text is escaped).
    #[must_use]
    pub fn to_line(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

fn digest(prev: &str, seq: u64, body: &Body) -> String {
    let mut h = Sha256::new();
    h.update(prev.as_bytes());
    h.update(b"\n");
    h.update(seq.to_string().as_bytes());
    h.update(b"\n");
    h.update(serde_json::to_vec(body).unwrap_or_default());
    h.finalize()
        .iter()
        .fold(String::with_capacity(64), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

/// The records in memory and the chain's head.
#[derive(Debug, Clone)]
pub struct Journal {
    records: VecDeque<Record>,
    head: String,
    next: u64,
}

impl Default for Journal {
    fn default() -> Self {
        Self {
            records: VecDeque::new(),
            head: GENESIS.to_owned(),
            next: 1,
        }
    }
}

impl Journal {
    /// The record `body` would become, chained onto the head — nothing changes yet.
    #[must_use]
    pub fn next(&self, body: Body) -> Record {
        let hash = digest(&self.head, self.next, &body);
        Record {
            seq: self.next,
            body,
            prev: self.head.clone(),
            hash,
        }
    }

    /// Chains `body` onto the journal and returns the record.
    pub fn append(&mut self, body: Body) -> Record {
        let record = self.next(body);
        self.push(record.clone());
        record
    }

    /// Takes a verified record (replay).
    /// Takes a record that was persisted (or verified on replay).
    pub fn push(&mut self, record: Record) {
        self.head.clone_from(&record.hash);
        self.next = record.seq + 1;
        if self.records.len() >= MAX_RECORDS {
            self.records.pop_front();
        }
        self.records.push_back(record);
    }

    /// The records in memory, oldest first.
    pub fn records(&self) -> impl DoubleEndedIterator<Item = &Record> {
        self.records.iter()
    }

    /// How many records are in memory.
    #[must_use]
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether no record is in memory.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }
}

/// A broken journal: the first line that does not fit the chain.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("line {line}: {message}")]
pub struct VerifyError {
    /// 1-based line.
    pub line: usize,
    /// What is wrong.
    pub message: String,
}

/// Parses and checks a journal file's text, returning its records.
///
/// # Errors
/// The first line that is not a record, out of sequence, not chained to its predecessor, or
/// altered (its hash does not match its content).
pub fn verify(text: &str) -> Result<Vec<Record>, VerifyError> {
    let mut out: Vec<Record> = Vec::new();
    let mut head = GENESIS.to_owned();
    for (i, line) in text.lines().enumerate() {
        let n = i + 1;
        if line.trim().is_empty() {
            return Err(VerifyError {
                line: n,
                message: "empty line".into(),
            });
        }
        let r: Record = serde_json::from_str(line).map_err(|e| VerifyError {
            line: n,
            message: format!("not a journal record: {e}"),
        })?;
        let expected = out.last().map_or(1, |p| p.seq + 1);
        if r.seq != expected {
            return Err(VerifyError {
                line: n,
                message: format!(
                    "sequence {} where {expected} was due — a record was removed, inserted or moved",
                    r.seq
                ),
            });
        }
        if r.prev != head {
            return Err(VerifyError {
                line: n,
                message: "not chained to the record before it".into(),
            });
        }
        if r.body.kind.is_none() {
            return Err(VerifyError {
                line: n,
                message: "record without a kind".into(),
            });
        }
        if digest(&r.prev, r.seq, &r.body) != r.hash {
            return Err(VerifyError {
                line: n,
                message: "content does not match its hash — the line was altered".into(),
            });
        }
        head.clone_from(&r.hash);
        out.push(r);
    }
    Ok(out)
}
