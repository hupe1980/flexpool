//! Alarms: conditions from telemetry and connections, the engine, the journal file,
//! paging, and the routes for Meldungen, Übergabe and Integrationen.
//!
//! Every state-changing route takes a JSON body (anything else is 415, alarms/SR-001) and records
//! the caller's identity from the authentication layer (alarms/SR-003). The journal file is checked
//! at start and every record is appended and synced before it counts (alarms/SR-002).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use flexpool_adapters::State as LinkState;
use flexpool_alarms::{
    Action, Alarm, Condition, Definitions, Engine, Record, Refusal, handover, kpis, verify,
};
use flexpool_core::BusinessDay;
use flexpool_rules::{AlarmDef, RuleBook, Texts};
use flexpool_service::auth::Identity;
use flexpool_service::problem::{ClientError, ErrorCode};
use flexpool_telemetry::Quality;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use utoipa::{IntoParams, ToSchema};

use crate::pager::{Delivery, Pager};
use crate::telemetry::Telemetry;

/// A pool's rated power (kW) and its non-good assets: (since when, rated kW).
type PoolLoss = (f64, Vec<(i64, f64)>);

/// The alarm service.
#[derive(Debug)]
pub struct Alarms {
    telemetry: Arc<Telemetry>,
    book: RuleBook,
    engine: Mutex<Engine>,
    file: Option<Mutex<std::fs::File>>,
    path: Option<PathBuf>,
    pager: Option<Arc<Pager>>,
    /// When a condition without an intrinsic begin was first seen (implausible values).
    first_seen: Mutex<HashMap<String, i64>>,
    /// Conditions from other parts of the daemon (the book's delivery deviation, 010). A source
    /// runs while the engine is locked: it must not take a lock that is held while calling `act`.
    sources: Sources,
}

/// A source of alarm conditions at an instant.
pub type ConditionSource = Arc<dyn Fn(i64) -> Vec<Condition> + Send + Sync>;

#[derive(Default)]
struct Sources(std::sync::RwLock<Vec<ConditionSource>>);

impl std::fmt::Debug for Sources {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Sources")
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn rfc3339(t: i64) -> String {
    OffsetDateTime::from_unix_timestamp(t)
        .ok()
        .and_then(|t| t.format(&Rfc3339).ok())
        .unwrap_or_default()
}

/// Largest journal read at start.
pub const MAX_JOURNAL_BYTES: u64 = flexpool_files::MAX_JOURNAL_BYTES;

/// Reads a journal; a torn last line (a crash in the middle of a write: no newline) is moved to
/// `<file>.torn` with a warning, so one interrupted write never stops the daemon.
fn read_journal(path: &Path) -> Result<Option<String>, String> {
    let text = match crate::read_capped_utf8(path, MAX_JOURNAL_BYTES) {
        Ok(t) => t,
        Err(_) if !path.exists() => return Ok(None),
        Err(e) => return Err(format!("journal: {e}")),
    };
    if text.is_empty() || text.ends_with('\n') {
        return Ok(Some(text));
    }
    let cut = text.rfind('\n').map_or(0, |i| i + 1);
    let torn = path.with_extension("torn");
    std::fs::write(&torn, &text[cut..])
        .and_then(|()| {
            std::fs::OpenOptions::new()
                .write(true)
                .open(path)?
                .set_len(cut as u64)
        })
        .map_err(|e| {
            format!(
                "journal {}: cannot set aside a torn last line: {e}",
                path.display()
            )
        })?;
    tracing::warn!(journal = %path.display(), torn = %torn.display(), "the journal's last line was torn by an interrupted write; it was moved aside");
    Ok(Some(text[..cut].to_owned()))
}

/// Checks a journal file without starting anything.
pub use flexpool_files::verify_journal as verify_file;

impl Alarms {
    /// The alarm service over `telemetry`; with a journal file, its records are verified and
    /// replayed first (scenario mode keeps the journal in memory).
    ///
    /// # Errors
    /// A broken or unreadable journal, or a rule pack without the alarm rules.
    pub fn open(
        telemetry: Arc<Telemetry>,
        journal: Option<&Path>,
        pager: Option<Arc<Pager>>,
    ) -> Result<Arc<Self>, String> {
        let book = RuleBook::bundled().map_err(|ps| {
            ps.iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        })?;
        let journal = journal.filter(|_| !telemetry.sandbox());
        let (mut engine, file) = match journal {
            None => (Engine::default(), None),
            Some(path) => {
                let records = match read_journal(path)? {
                    Some(text) => verify(&text).map_err(|e| {
                        format!(
                            "journal {} {e} — check it with `flexpool alarms verify`",
                            path.display()
                        )
                    })?,
                    None => Vec::new(),
                };
                let file = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
                    .map_err(|e| format!("cannot open journal {}: {e}", path.display()))?;
                (Engine::replay(records), Some(Mutex::new(file)))
            }
        };
        // What happened before now is not known exactly: no raise is dated earlier (the scenario's
        // start in the sandbox, the start-up otherwise).
        engine.observe_from(telemetry.now());
        let me = Arc::new(Self {
            telemetry,
            book,
            engine: Mutex::new(engine),
            file,
            path: journal.map(Path::to_path_buf),
            pager,
            first_seen: Mutex::new(HashMap::new()),
            sources: Sources::default(),
        });
        let gauge = Arc::downgrade(&me);
        flexpool_service::metrics::gauge(
            "alarms",
            "Alarms in the list (active, or cleared and not yet acknowledged) by priority; 1 is the most urgent.",
            Box::new(move || {
                let Some(a) = gauge.upgrade() else {
                    return Vec::new();
                };
                let mut by = std::collections::BTreeMap::<u8, f64>::new();
                for p in 1..=3 {
                    by.insert(p, 0.0);
                }
                for alarm in lock(&a.engine).alarms() {
                    *by.entry(alarm.priority).or_default() += 1.0;
                }
                by.into_iter()
                    .map(|(p, n)| (vec![("priority", p.to_string())], n))
                    .collect()
            }),
        );
        Ok(me)
    }

    fn definitions(&self, now: i64) -> Definitions {
        let day = OffsetDateTime::from_unix_timestamp(now)
            .ok()
            .and_then(|t| BusinessDay::containing(t).ok())
            .map_or_else(|| time::macros::date!(2025 - 01 - 01), |d| d.date());
        Definitions::from_book(&self.book, day).unwrap_or_else(|_| {
            // Before the rules' validity: the first day they hold.
            Definitions::from_book(&self.book, time::macros::date!(2025 - 01 - 01)).unwrap_or(
                Definitions {
                    alarms: BTreeMap::new(),
                    shelve_max: 3600,
                    target: (1, 600),
                    flood: (10, 600),
                    chattering: (3, 60),
                    standing: 86_400,
                },
            )
        })
    }

    /// The conditions holding at `now`, grouped by cause (alarms FR-002, FR-004) — what the engine
    /// is fed; public for inspection and tests.
    #[must_use]
    pub fn conditions_at(&self, now: i64) -> Vec<Condition> {
        self.conditions(now)
    }

    fn conditions(&self, now: i64) -> Vec<Condition> {
        let t = &self.telemetry;
        let portfolio = t.portfolio();
        let mut out = Vec::new();
        let mut suppressed: HashSet<flexpool_core::AssetId> = HashSet::new();
        for c in t.connections(now) {
            if c.state == LinkState::Down {
                suppressed.extend(c.assets.iter().cloned());
                out.push(Condition {
                    rule: "alarm.connection-down".into(),
                    subject: c.id.clone(),
                    since: c.since,
                    affected: u32::try_from(c.assets.len()).unwrap_or(u32::MAX),
                });
            }
        }
        let monitored = t.monitored();
        let mut first_seen = lock(&self.first_seen);
        let mut seen_now = HashSet::new();
        // Per pool: rated power and the non-good assets with the instant they stopped being good.
        let mut pools: BTreeMap<&flexpool_core::PoolId, PoolLoss> = BTreeMap::new();
        for asset in portfolio.assets() {
            if monitored.as_ref().is_some_and(|m| !m.contains(&asset.id)) {
                continue;
            }
            let rated = flexpool_telemetry::rated_kw(asset);
            let state = t.asset_now(asset, now);
            let since = match state.quality {
                Quality::Good => None,
                Quality::Offline => Some(state.offline_since.unwrap_or_else(|| {
                    let key = format!("offline/{}", asset.id);
                    seen_now.insert(key.clone());
                    *first_seen.entry(key).or_insert(now)
                })),
                Quality::Stale => Some(
                    state
                        .power
                        .map_or(now, |p| p.at + t.stale_limit(asset) + 1)
                        .min(now),
                ),
                Quality::Invalid => {
                    let key = format!("invalid/{}", asset.id);
                    seen_now.insert(key.clone());
                    Some(*first_seen.entry(key).or_insert(now))
                }
            };
            if let Some(pool) = portfolio.pool_of(asset) {
                let entry = pools.entry(pool).or_default();
                entry.0 += rated;
                if let Some(s) = since {
                    entry.1.push((s, rated));
                }
            }
            let (Some(since), false) = (since, suppressed.contains(&asset.id)) else {
                continue;
            };
            let rule = match state.quality {
                Quality::Offline => "alarm.asset-offline",
                Quality::Stale => "alarm.asset-stale",
                Quality::Invalid => "alarm.asset-implausible",
                Quality::Good => continue,
            };
            out.push(Condition {
                rule: rule.into(),
                subject: asset.id.to_string(),
                since,
                affected: 1,
            });
        }
        first_seen.retain(|k, _| seen_now.contains(k));
        drop(first_seen);
        let threshold = self
            .definitions(now)
            .alarms
            .get("alarm.pool-availability")
            .and_then(|d| d.threshold)
            .and_then(|d| d.to_string().parse::<f64>().ok())
            .unwrap_or(0.9);
        for (pool, (rated, mut lost)) in pools {
            // The pool dropped below the threshold when the lost rated power first crossed it.
            lost.sort_by_key(|(s, _)| *s);
            let mut sum = 0.0;
            let crossed = lost.iter().find_map(|(s, r)| {
                sum += r;
                (rated > 0.0 && (rated - sum) / rated < threshold).then_some(*s)
            });
            if let Some(since) = crossed {
                out.push(Condition {
                    rule: "alarm.pool-availability".into(),
                    subject: pool.to_string(),
                    since,
                    affected: u32::try_from(lost.len()).unwrap_or(u32::MAX),
                });
            }
        }
        for source in self
            .sources
            .0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
        {
            out.extend(source(now));
        }
        out
    }

    /// Writes one record as one line, before it counts (alarms/SR-002): a failed write refuses it.
    fn write(&self, r: &Record) -> Result<(), String> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        let mut line = r.to_line();
        line.push('\n');
        lock(file).write_all(line.as_bytes()).map_err(|e| {
            tracing::error!(error = %e, path = ?self.path, "cannot append to the alarm journal");
            e.to_string()
        })
    }

    /// Makes the written records durable — once per evaluation or action, not per record.
    fn sync(&self) {
        if let Some(file) = &self.file
            && let Err(e) = lock(file).sync_data()
        {
            tracing::error!(error = %e, path = ?self.path, "cannot sync the alarm journal");
        }
    }

    fn page(&self, engine: &Engine, defs: &Definitions, records: &[Record]) {
        let Some(pager) = &self.pager else { return };
        for r in records {
            let Some(id) = r.body.alarm.as_deref() else {
                continue;
            };
            let (rule, subject) = id.split_once('/').unwrap_or((id, ""));
            let Some(def) = defs.alarms.get(rule) else {
                continue;
            };
            let alarm = engine.alarm(id);
            let priority = r
                .body
                .priority
                .or(alarm.map(|a| a.priority))
                .unwrap_or(def.priority);
            let raised_at = alarm.map_or(r.body.at, |a| a.raised_at);
            let affected = r.body.affected.or(alarm.map(|a| a.affected)).unwrap_or(1);
            let portfolio = self.telemetry.portfolio();
            let in_home = flexpool_core::AssetId::parse(subject)
                .ok()
                .and_then(|id| portfolio.asset(&id))
                .is_some_and(|a| portfolio.in_home(a));
            pager.page(
                r,
                def,
                &self.subject_name(subject, rule),
                priority,
                raised_at,
                affected,
                in_home,
            );
        }
    }

    /// Evaluates the conditions now; returns the new records. Time and conditions are read under the
    /// engine's lock, so concurrent evaluations never feed it time going backwards.
    pub fn tick(&self) -> Vec<Record> {
        let mut engine = lock(&self.engine);
        let now = self.telemetry.now();
        let conditions = self.conditions(now);
        let defs = self.definitions(now);
        let records = match engine.evaluate_into(&defs, now, &conditions, &mut |r| self.write(r)) {
            Ok(r) => r,
            Err(e) => {
                tracing::error!(error = %e, "alarm evaluation stopped: the journal is not writable");
                Vec::new()
            }
        };
        if !records.is_empty() {
            self.sync();
        }
        self.page(&engine, &defs, &records);
        records
    }

    /// The journal's head: the last record's hash, empty before the first record (033: what a
    /// real-time plan was built from).
    #[must_use]
    pub fn journal_head(&self) -> String {
        lock(&self.engine)
            .journal()
            .records()
            .next_back()
            .map(|r| r.hash.clone())
            .unwrap_or_default()
    }

    /// The journal records of `kind` still in memory, oldest first (011: decision records).
    pub fn records_of(&self, kind: flexpool_alarms::Kind) -> Vec<Record> {
        lock(&self.engine)
            .journal()
            .records()
            .filter(|r| r.kind() == Some(kind))
            .cloned()
            .collect()
    }

    /// Records an outbox fact (027): through the one writer, synced before it counts.
    ///
    /// # Errors
    /// The engine's refusal, or [`flexpool_alarms::DeliveryError::Storage`].
    pub fn record_delivery(
        &self,
        mut body: flexpool_alarms::Body,
    ) -> Result<Record, flexpool_alarms::DeliveryError> {
        let mut engine = lock(&self.engine);
        body.at = self.telemetry.now();
        let r = engine.record_delivery(body, &mut |r| self.write(r))?;
        self.sync();
        Ok(r)
    }

    /// What the outbox owes its receivers, folded from the journal.
    pub fn obligations(&self) -> flexpool_alarms::Obligations {
        lock(&self.engine).obligations().clone()
    }

    /// The journal file, when it is kept on disk.
    #[must_use]
    pub fn journal_path(&self) -> Option<&Path> {
        self.path.as_deref().filter(|_| self.file.is_some())
    }

    /// Adds a source of conditions evaluated on every tick.
    pub fn add_conditions(&self, source: ConditionSource) {
        self.sources
            .0
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .push(source);
    }

    /// Whether trading is halted (the kill switch, 009), folded from the journal.
    pub fn halt(&self) -> Option<flexpool_alarms::Halt> {
        lock(&self.engine).halt().cloned()
    }

    /// Carries out an operator action.
    ///
    /// # Errors
    /// The engine's refusal; [`Refusal::Storage`] when the journal cannot be written.
    pub fn act(&self, who: &str, action: Action) -> Result<Option<Record>, Refusal> {
        self.tick();
        let mut engine = lock(&self.engine);
        let now = self.telemetry.now();
        let defs = self.definitions(now);
        let r = engine.act_into(&defs, who, now, action, &mut |r| self.write(r))?;
        if r.is_some() {
            self.sync();
        }
        Ok(r)
    }

    fn subject_name(&self, subject: &str, rule: &str) -> String {
        if rule == "alarm.rt-setpoint-lost" || rule == "alarm.rt-plan-expired" {
            let p = self.telemetry.portfolio();
            return p
                .reserve_groups()
                .find(|g| g.id.as_str() == subject)
                .map_or_else(|| subject.to_owned(), |g| g.name.clone());
        }
        if rule == "alarm.pool-availability" || rule == "alarm.delivery-deviation" {
            let p = self.telemetry.portfolio();
            return p
                .pools()
                .find(|x| x.id.as_str() == subject)
                .map_or_else(|| subject.to_owned(), |x| x.name.clone());
        }
        subject.to_owned()
    }

    /// The pager, if configured.
    #[must_use]
    pub fn pager(&self) -> Option<&Arc<Pager>> {
        self.pager.as_ref()
    }
}

// ── views ──────────────────────────────────────────────────────────────────────────────────────

/// A text in German and English.
#[derive(Debug, Serialize, ToSchema)]
pub struct TextView {
    /// German.
    pub de: String,
    /// English.
    pub en: String,
}

fn text(t: &Texts, subject: &str) -> TextView {
    TextView {
        de: t.de.replace("{subject}", subject),
        en: t.en.replace("{subject}", subject),
    }
}

/// A shelving.
#[derive(Debug, Serialize, ToSchema)]
pub struct ShelvedView {
    /// Since (RFC 3339).
    pub since: String,
    /// Returns at (RFC 3339).
    pub until: String,
    /// Who shelved it.
    pub by: String,
    /// Why.
    pub reason: String,
}

/// One alarm with its rationalisation.
#[derive(Debug, Serialize, ToSchema)]
pub struct AlarmView {
    /// `<rule>/<subject>`.
    pub id: String,
    /// The alarm type.
    pub rule: String,
    /// The connection, asset or pool id.
    pub subject: String,
    /// 1 high, 2 medium, 3 low.
    pub priority: u8,
    /// `active-unacknowledged`, `active-acknowledged` or `returned-unacknowledged`.
    pub state: String,
    /// Raised (RFC 3339).
    pub raised_at: String,
    /// Cleared (RFC 3339), when returned unacknowledged.
    pub cleared_at: Option<String>,
    /// Acknowledged by.
    pub acknowledged_by: Option<String>,
    /// Acknowledged (RFC 3339).
    pub acknowledged_at: Option<String>,
    /// Shelving, if shelved.
    pub shelved: Option<ShelvedView>,
    /// Assets affected.
    pub affected: u32,
    /// Respond within, minutes.
    pub respond_minutes: u16,
    /// Title.
    pub title: TextView,
    /// Likely cause.
    pub cause: TextView,
    /// Consequence if nobody acts.
    pub consequence: TextView,
    /// What to do.
    pub action: TextView,
}

/// One journal record.
#[derive(Debug, Serialize, ToSchema)]
pub struct RecordView {
    /// Sequence number.
    pub seq: u64,
    /// When (RFC 3339).
    pub at: String,
    /// `raised`, `cleared`, `acknowledged`, `shelved`, `unshelved`, `returned`, `note` or `handover-accepted`.
    pub kind: String,
    /// The alarm.
    pub alarm: Option<String>,
    /// Its priority (raised).
    pub priority: Option<u8>,
    /// Who acted.
    pub who: Option<String>,
    /// Note or reason.
    pub text: Option<String>,
    /// Shelved until (RFC 3339).
    pub until: Option<String>,
    /// The alarm's title, for records about an alarm.
    pub title: Option<TextView>,
    /// The record's hash.
    pub hash: String,
}

impl RecordView {
    fn from(r: &Record) -> Self {
        Self {
            seq: r.seq,
            at: rfc3339(r.body.at),
            kind: r
                .kind()
                .and_then(|k| serde_json::to_value(k).ok())
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default(),
            alarm: r.body.alarm.clone(),
            priority: r.body.priority,
            who: r.body.who.clone(),
            // A Fahrplan record's text is a JSON document; the journal view says what it was.
            text: match r.kind() {
                Some(k) if k.is_fahrplan() => r
                    .body
                    .text
                    .as_deref()
                    .map(|t| crate::fahrplan::summary(k, t)),
                _ => r.body.text.clone(),
            },
            until: r.body.until.map(rfc3339),
            title: None,
            hash: r.hash.clone(),
        }
    }
}

/// One frequent alarm.
#[derive(Debug, Serialize, ToSchema)]
pub struct TopAlarmView {
    /// Alarm id.
    pub alarm: String,
    /// Raises in 24 h.
    pub count: usize,
    /// Whether it chatters.
    pub chattering: bool,
}

/// The alarm system against its philosophy, last 24 h.
#[derive(Debug, Serialize, ToSchema)]
pub struct KpisView {
    /// Raises per 10 minutes, averaged.
    pub rate_per_10min: f64,
    /// Target per 10 minutes.
    pub target_per_10min: f64,
    /// The busiest 10 minutes.
    pub peak_10min: usize,
    /// Whether that was a flood.
    pub flood: bool,
    /// Flood threshold per 10 minutes.
    pub flood_threshold: u32,
    /// Alarms active longer than 24 h.
    pub standing: usize,
    /// The most frequent alarms.
    pub top: Vec<TopAlarmView>,
}

/// Unacknowledged alarms per priority.
#[derive(Debug, Serialize, ToSchema)]
pub struct CountsView {
    /// P1.
    pub p1: usize,
    /// P2.
    pub p2: usize,
    /// P3.
    pub p3: usize,
}

/// `GET /api/v1/alarms`.
#[derive(Debug, Serialize, ToSchema)]
pub struct AlarmsView {
    /// As of (RFC 3339).
    pub at: String,
    /// Active and returned alarms, not shelved: priority first, then oldest first.
    pub alarms: Vec<AlarmView>,
    /// Shelved alarms, by return time.
    pub shelved: Vec<AlarmView>,
    /// Unacknowledged alarms (not shelved) per priority.
    pub unacknowledged: CountsView,
    /// The latest 50 journal records, newest first.
    pub recent: Vec<RecordView>,
    /// KPIs.
    pub kpis: KpisView,
}

impl Alarms {
    /// A record with its alarm's title, in the reader's words.
    fn record_view(&self, r: &Record, defs: &Definitions) -> RecordView {
        let mut v = RecordView::from(r);
        if let Some((rule, subject)) = r.body.alarm.as_deref().and_then(|a| a.split_once('/'))
            && let Some(def) = defs.alarms.get(rule)
        {
            v.title = Some(text(&def.title, &self.subject_name(subject, rule)));
        }
        v
    }

    fn view(&self, a: &Alarm, defs: &Definitions) -> AlarmView {
        let def: Option<&AlarmDef> = defs.alarms.get(&a.rule);
        let name = self.subject_name(&a.subject, &a.rule);
        let empty = Texts {
            de: String::new(),
            en: String::new(),
        };
        let t = |f: fn(&AlarmDef) -> &Texts| text(def.map_or(&empty, f), &name);
        AlarmView {
            id: a.id.clone(),
            rule: a.rule.clone(),
            subject: a.subject.clone(),
            priority: a.priority,
            state: serde_json::to_value(a.state)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default(),
            raised_at: rfc3339(a.raised_at),
            cleared_at: a.cleared_at.map(rfc3339),
            acknowledged_by: a.acknowledged_by.clone(),
            acknowledged_at: a.acknowledged_at.map(rfc3339),
            shelved: a.shelved.as_ref().map(|s| ShelvedView {
                since: rfc3339(s.since),
                until: rfc3339(s.until),
                by: s.by.clone(),
                reason: s.reason.clone(),
            }),
            affected: a.affected,
            respond_minutes: def.map_or(0, |d| d.respond_minutes),
            title: t(|d| &d.title),
            cause: t(|d| &d.cause),
            consequence: t(|d| &d.consequence),
            action: t(|d| &d.action),
        }
    }

    /// The alarms now.
    #[must_use]
    pub fn snapshot(&self) -> AlarmsView {
        self.tick();
        let now = self.telemetry.now();
        let defs = self.definitions(now);
        let engine = lock(&self.engine);
        let mut active: Vec<&Alarm> = engine.alarms().filter(|a| a.shelved.is_none()).collect();
        active.sort_by_key(|a| (a.priority, a.raised_at));
        let mut shelved: Vec<&Alarm> = engine.alarms().filter(|a| a.shelved.is_some()).collect();
        shelved.sort_by_key(|a| a.shelved.as_ref().map(|s| s.until));
        let unack = |p: u8| {
            active
                .iter()
                .filter(|a| {
                    a.priority == p && a.state != flexpool_alarms::AlarmState::ActiveAcknowledged
                })
                .count()
        };
        let k = kpis(&engine, &defs, now);
        AlarmsView {
            at: rfc3339(now),
            unacknowledged: CountsView {
                p1: unack(1),
                p2: unack(2),
                p3: unack(3),
            },
            alarms: active.iter().map(|a| self.view(a, &defs)).collect(),
            shelved: shelved.iter().map(|a| self.view(a, &defs)).collect(),
            recent: engine
                .journal()
                .records()
                .rev()
                .take(50)
                .map(RecordView::from)
                .collect(),
            kpis: KpisView {
                rate_per_10min: (k.rate_per_10min * 100.0).round() / 100.0,
                target_per_10min: k.target_per_10min,
                peak_10min: k.peak_10min,
                flood: k.flood,
                flood_threshold: k.flood_threshold,
                standing: k.standing,
                top: k
                    .top
                    .into_iter()
                    .map(|t| TopAlarmView {
                        alarm: t.alarm,
                        count: t.count,
                        chattering: t.chattering,
                    })
                    .collect(),
            },
        }
    }
}

// ── routes ─────────────────────────────────────────────────────────────────────────────────────

pub(crate) fn who(identity: Option<Extension<Identity>>) -> String {
    identity.map_or_else(|| "unknown".to_owned(), |Extension(Identity(i))| i)
}

pub(crate) fn refused(r: &Refusal) -> Response {
    let code = match r {
        Refusal::NotFound(_) => ErrorCode::NotFound,
        Refusal::Storage(_) => ErrorCode::Overloaded,
        _ => ErrorCode::InvalidRequest,
    };
    ClientError::new(code, r.to_string()).into_response()
}

fn done(a: &Alarms, r: Result<Option<Record>, Refusal>) -> Response {
    match r {
        Ok(_) => Json(a.snapshot()).into_response(),
        Err(e) => refused(&e),
    }
}

/// Alarms, shelved alarms, the latest records and the KPIs; evaluates first.
#[utoipa::path(get, path = "/api/v1/alarms", tag = "alarms",
    responses((status = 200, description = "Alarms now", body = AlarmsView)),
    extensions(("x-mcp" = json!({"tool": "list_alarms", "level": "read"}))))]
async fn list(State(a): State<Arc<Alarms>>) -> Response {
    blocking(move || Json(a.snapshot()).into_response()).await
}

/// Runs the engine's work (its lock, the journal's writes and syncs) off the async workers.
pub(crate) async fn blocking(f: impl FnOnce() -> Response + Send + 'static) -> Response {
    tokio::task::spawn_blocking(f).await.unwrap_or_else(|_| {
        ClientError::new(ErrorCode::Internal, "the alarm service failed").into_response()
    })
}

/// Names an alarm.
#[derive(Debug, Deserialize, ToSchema)]
pub struct AlarmRef {
    /// `<rule>/<subject>`.
    pub alarm: String,
}

/// Acknowledges an alarm (idempotent).
#[utoipa::path(post, path = "/api/v1/alarms/acknowledge", tag = "alarms", request_body = AlarmRef,
    responses((status = 200, description = "Alarms after the action", body = AlarmsView),
              (status = 404, description = "No such alarm", body = crate::ProblemSchema),
              (status = 415, description = "Body is not JSON", body = crate::ProblemSchema)))]
async fn acknowledge(
    State(a): State<Arc<Alarms>>,
    identity: Option<Extension<Identity>>,
    Json(r): Json<AlarmRef>,
) -> Response {
    let w = who(identity);
    blocking(move || done(&a, a.act(&w, Action::Acknowledge(r.alarm)))).await
}

/// A shelving request.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ShelveRequest {
    /// `<rule>/<subject>`.
    pub alarm: String,
    /// Minutes, at most the rule pack's limit (480).
    pub minutes: u32,
    /// Why, 1–500 characters.
    pub reason: String,
}

/// Shelves an alarm for a limited time with a reason.
#[utoipa::path(post, path = "/api/v1/alarms/shelve", tag = "alarms", request_body = ShelveRequest,
    responses((status = 200, description = "Alarms after the action", body = AlarmsView),
              (status = 400, description = "No reason, too long, or not active", body = crate::ProblemSchema)))]
async fn shelve(
    State(a): State<Arc<Alarms>>,
    identity: Option<Extension<Identity>>,
    Json(r): Json<ShelveRequest>,
) -> Response {
    let w = who(identity);
    let action = Action::Shelve {
        alarm: r.alarm,
        minutes: r.minutes,
        reason: r.reason,
    };
    blocking(move || done(&a, a.act(&w, action))).await
}

/// Takes an alarm off the shelf.
#[utoipa::path(post, path = "/api/v1/alarms/unshelve", tag = "alarms", request_body = AlarmRef,
    responses((status = 200, description = "Alarms after the action", body = AlarmsView)))]
async fn unshelve(
    State(a): State<Arc<Alarms>>,
    identity: Option<Extension<Identity>>,
    Json(r): Json<AlarmRef>,
) -> Response {
    let w = who(identity);
    blocking(move || done(&a, a.act(&w, Action::Unshelve(r.alarm)))).await
}

/// The period of a handover.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct HandoverParams {
    /// Hours back from now, 1–24 (default 8).
    pub hours: Option<i64>,
}

/// The shift handover.
#[derive(Debug, Serialize, ToSchema)]
pub struct HandoverView {
    /// From (RFC 3339).
    pub from: String,
    /// To (RFC 3339).
    pub to: String,
    /// Active alarms.
    pub active: Vec<AlarmView>,
    /// Shelved alarms.
    pub shelved: Vec<AlarmView>,
    /// Raised in the period.
    pub raised: Vec<RecordView>,
    /// Cleared in the period.
    pub cleared: Vec<RecordView>,
    /// Notes in the period.
    pub notes: Vec<RecordView>,
    /// Trading events: releases, withdrawals, halts and resumes.
    pub trading: Vec<RecordView>,
    /// The last acceptance in the period.
    pub accepted: Option<RecordView>,
    /// Raised per priority 1, 2, 3.
    pub raised_by_priority: [usize; 3],
}

/// The shift handover for the last hours, generated from the journal.
#[utoipa::path(get, path = "/api/v1/handover", tag = "alarms", params(HandoverParams),
    responses((status = 200, description = "The handover", body = HandoverView),
              (status = 400, description = "Hours outside 1–24", body = crate::ProblemSchema)),
    extensions(("x-mcp" = json!({"tool": "get_handover", "level": "read"}))))]
async fn get_handover(State(a): State<Arc<Alarms>>, Query(q): Query<HandoverParams>) -> Response {
    let hours = q.hours.unwrap_or(8);
    if !(1..=24).contains(&hours) {
        return ClientError::new(ErrorCode::InvalidRequest, "hours must be 1–24").into_response();
    }
    blocking(move || Json(a.handover_view(hours)).into_response()).await
}

impl Alarms {
    /// The handover for the last `hours`.
    #[must_use]
    pub fn handover_view(&self, hours: i64) -> HandoverView {
        self.tick();
        let engine = lock(&self.engine);
        let now = self.telemetry.now();
        let defs = self.definitions(now);
        let h = handover(&engine, now - hours * 3600, now);
        // Newest first by time: a jumping sandbox clock writes backdated records in one evaluation.
        let records = |rs: &[Record]| {
            let mut rs: Vec<&Record> = rs.iter().collect();
            rs.sort_by_key(|r| std::cmp::Reverse((r.body.at, r.seq)));
            rs.into_iter().map(|r| self.record_view(r, &defs)).collect()
        };
        HandoverView {
            from: rfc3339(h.from),
            to: rfc3339(h.to),
            active: h.active.iter().map(|x| self.view(x, &defs)).collect(),
            shelved: h.shelved.iter().map(|x| self.view(x, &defs)).collect(),
            raised: records(&h.raised),
            cleared: records(&h.cleared),
            notes: records(&h.notes),
            trading: records(&h.trading),
            accepted: h.accepted.as_ref().map(RecordView::from),
            raised_by_priority: h.raised_by_priority,
        }
    }
}

/// A shift note for the handover.
#[derive(Debug, Deserialize, ToSchema)]
pub struct NoteRequest {
    /// 1–2,000 characters, no control characters but newline.
    pub text: String,
}

/// Writes a note to the journal.
#[utoipa::path(post, path = "/api/v1/handover/notes", tag = "alarms", request_body = NoteRequest,
    responses((status = 200, description = "The note's record", body = RecordView),
              (status = 400, description = "Empty, too long or with control characters", body = crate::ProblemSchema)))]
async fn note(
    State(a): State<Arc<Alarms>>,
    identity: Option<Extension<Identity>>,
    Json(r): Json<NoteRequest>,
) -> Response {
    let w = who(identity);
    blocking(move || match a.act(&w, Action::Note(r.text)) {
        Ok(Some(r)) => Json(RecordView::from(&r)).into_response(),
        Ok(None) => ClientError::new(ErrorCode::InvalidRequest, "nothing recorded").into_response(),
        Err(e) => refused(&e),
    })
    .await
}

/// An empty JSON body (`{}`), for actions without parameters.
#[derive(Debug, Deserialize, ToSchema)]
pub struct Empty {}

/// Accepts the handover.
#[utoipa::path(post, path = "/api/v1/handover/accept", tag = "alarms", request_body = Empty,
    responses((status = 200, description = "The acceptance record", body = RecordView)))]
async fn accept(
    State(a): State<Arc<Alarms>>,
    identity: Option<Extension<Identity>>,
    Json(_): Json<Empty>,
) -> Response {
    let w = who(identity);
    blocking(move || match a.act(&w, Action::AcceptHandover) {
        Ok(Some(r)) => Json(RecordView::from(&r)).into_response(),
        Ok(None) => ClientError::new(ErrorCode::InvalidRequest, "nothing recorded").into_response(),
        Err(e) => refused(&e),
    })
    .await
}

/// A page of the journal.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct JournalParams {
    /// Records after this sequence number.
    pub after: Option<u64>,
    /// 1–500 (default 100).
    pub limit: Option<usize>,
}

/// Journal records.
#[derive(Debug, Serialize, ToSchema)]
pub struct JournalView {
    /// Records, oldest first.
    pub records: Vec<RecordView>,
    /// The last sequence number returned, for the next page.
    pub next: Option<u64>,
}

/// The journal in memory (the last 50,000 records), oldest first.
#[utoipa::path(get, path = "/api/v1/journal", tag = "alarms", params(JournalParams),
    responses((status = 200, description = "Records", body = JournalView),
              (status = 400, description = "Limit outside 1–500", body = crate::ProblemSchema)))]
async fn journal(State(a): State<Arc<Alarms>>, Query(q): Query<JournalParams>) -> Response {
    let limit = q.limit.unwrap_or(100);
    if !(1..=500).contains(&limit) {
        return ClientError::new(ErrorCode::InvalidRequest, "limit must be 1–500").into_response();
    }
    let engine = lock(&a.engine);
    let after = q.after.unwrap_or(0);
    let records: Vec<RecordView> = engine
        .journal()
        .records()
        .filter(|r| r.seq > after)
        .take(limit)
        .map(RecordView::from)
        .collect();
    let next = (records.len() == limit)
        .then(|| records.last().map(|r| r.seq))
        .flatten();
    Json(JournalView { records, next }).into_response()
}

/// Webhooks and deliveries.
#[derive(Debug, Serialize, ToSchema)]
pub struct DeliveriesView {
    /// Configured webhooks.
    pub webhooks: Vec<String>,
    /// Whether scenario mode keeps them from being sent.
    pub sandbox: bool,
    /// Pending, then finished, newest first.
    pub deliveries: Vec<Delivery>,
}

/// Webhooks and the delivery log.
#[utoipa::path(get, path = "/api/v1/deliveries", tag = "alarms",
    responses((status = 200, description = "Webhooks and deliveries", body = DeliveriesView)))]
async fn deliveries(State(a): State<Arc<Alarms>>) -> Json<DeliveriesView> {
    Json(match a.pager() {
        Some(p) => DeliveriesView {
            webhooks: p.urls(),
            sandbox: p.sandbox(),
            deliveries: p.deliveries(),
        },
        None => DeliveriesView {
            webhooks: Vec::new(),
            sandbox: a.telemetry.sandbox(),
            deliveries: Vec::new(),
        },
    })
}

/// Names a delivery.
#[derive(Debug, Deserialize, ToSchema)]
pub struct DeliveryRef {
    /// Delivery id.
    pub id: u64,
}

/// Sends a logged delivery again (same event id).
#[utoipa::path(post, path = "/api/v1/deliveries/resend", tag = "alarms", request_body = DeliveryRef,
    responses((status = 200, description = "The new delivery", body = Delivery),
              (status = 404, description = "No such delivery", body = crate::ProblemSchema)))]
async fn resend(State(a): State<Arc<Alarms>>, Json(r): Json<DeliveryRef>) -> Response {
    match a.pager().and_then(|p| p.resend(r.id)) {
        Some(d) => Json(d).into_response(),
        None => {
            ClientError::new(ErrorCode::NotFound, format!("no delivery {}", r.id)).into_response()
        }
    }
}

/// The routes; without a portfolio they answer how to configure one.
pub fn routes(alarms: Option<Arc<Alarms>>) -> Router {
    let paths = [
        "/api/v1/alarms",
        "/api/v1/alarms/acknowledge",
        "/api/v1/alarms/shelve",
        "/api/v1/alarms/unshelve",
        "/api/v1/handover",
        "/api/v1/handover/notes",
        "/api/v1/handover/accept",
        "/api/v1/journal",
        "/api/v1/deliveries",
        "/api/v1/deliveries/resend",
    ];
    match alarms {
        Some(a) => Router::new()
            .route(paths[0], get(list))
            .route(paths[1], post(acknowledge))
            .route(paths[2], post(shelve))
            .route(paths[3], post(unshelve))
            .route(paths[4], get(get_handover))
            .route(paths[5], post(note))
            .route(paths[6], post(accept))
            .route(paths[7], get(journal))
            .route(paths[8], get(deliveries))
            .route(paths[9], post(resend))
            .with_state(a),
        None => paths.iter().fold(Router::new(), |r, p| {
            r.route(
                p,
                get(crate::portfolio::not_configured).post(crate::portfolio::not_configured),
            )
        }),
    }
}

/// Re-evaluates every 2 s, so alarms are raised and pages leave without anyone looking.
pub async fn run(alarms: Arc<Alarms>) {
    let mut every = tokio::time::interval(std::time::Duration::from_secs(2));
    loop {
        every.tick().await;
        let a = Arc::clone(&alarms);
        let _ = tokio::task::spawn_blocking(move || a.tick()).await;
    }
}

#[derive(utoipa::OpenApi)]
#[openapi(paths(list, acknowledge, shelve, unshelve, get_handover, note, accept, journal, deliveries, resend),
    components(schemas(AlarmsView, AlarmView, ShelvedView, TextView, RecordView, KpisView, TopAlarmView, CountsView, AlarmRef, ShelveRequest, NoteRequest, Empty, HandoverView, JournalView, DeliveriesView, Delivery, DeliveryRef, crate::pager::Status, crate::pager::AudienceKind)),
    tags((name = "alarms", description = "Alarms (ISA-18.2 / EEMUA 191), the journal, the shift handover and paging deliveries. Actions take JSON bodies; remote clients need a bearer token.")))]
pub(crate) struct AlarmsDoc;
