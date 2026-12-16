//! The conduit to the real-time plane (033): the signed plan `flexrtd` fetches, the signed reports
//! it writes out, what the desk sees of them, and the alarms they raise.
//!
//! flexrtd opens every connection (IT-Mindestanforderungen v2.7 D01): it fetches the plan and
//! posts its reports; nothing here connects into the critical zone. The plan is signed with
//! `rt.signing_key`, a report must verify against `rt.core_public_key` and be newer than the last
//! (033-afrr-loop/SR-006). Fetching a plan is no agent's business: the route has no `x-mcp`; only
//! the view is a read tool (033-afrr-loop/SR-002).

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use factlog::{PublicKey, Signature, SigningKey};
use flexpool_alarms::Condition;
use flexpool_core::calendar::BusinessDay;
use flexpool_core::{Granularity, RoundDirection, quantize};
use flexpool_portfolio::{AssetKind, Portfolio, ReserveProduct};
use flexpool_rt::{
    BatteryPlan, GroupPlan, PLAN_CONTEXT, Plan, QUARTER_S, Quarter, REPORT_CONTEXT, Report,
    SIGNATURE_HEADER, from_hex,
};
use flexpool_service::config::{ConfigProblem, Resolved, Source};
use flexpool_service::problem::{ClientError, ErrorCode};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use serde::{Deserialize, Serialize};
use time::format_description::well_known::Rfc3339;
use time::{Date, OffsetDateTime};
use utoipa::{IntoParams, ToSchema};

use crate::alarms::Alarms;
use crate::book::Book;

/// How long a report is fresh, and how long the core may be silent while aFRR is held, seconds.
pub const SILENT_S: i64 = 30;
/// How much of the core's seconds is kept, seconds.
pub const KEEP_S: i64 = 900;
/// How many of its events are kept.
const KEEP_EVENTS: usize = 50;

/// The keys of the conduit.
#[derive(Clone, Default)]
pub struct Keys {
    /// Signs plans.
    pub signing: Option<SigningKey>,
    /// Verifies the core's reports.
    pub core: Option<PublicKey>,
}

impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never the secret (G8).
        f.debug_struct("Keys")
            .field("signing", &self.signing.as_ref().map(|_| "‹redacted›"))
            .field("core", &self.core.map(|k| k.to_string()))
            .finish()
    }
}

fn source_of(r: &Resolved, key: &str) -> Source {
    r.entries()
        .find(|e| e.key == key)
        .map(|e| e.source.clone())
        .unwrap_or(Source::Default)
}

impl Keys {
    /// The keys from `rt.signing_key` and `rt.core_public_key`, or every problem with them.
    ///
    /// # Errors
    /// A key that is not 64 hex digits.
    pub fn from_resolved(r: &Resolved) -> Result<Self, Vec<ConfigProblem>> {
        let mut problems = Vec::new();
        let secret = r.secret("rt.signing_key");
        let signing = if secret.expose().is_empty() {
            None
        } else {
            match from_hex::<32>(secret.expose()) {
                Ok(b) => Some(SigningKey::from_bytes(&b)),
                Err(e) => {
                    problems.push(ConfigProblem {
                        key: "rt.signing_key".into(),
                        source: Some(source_of(r, "rt.signing_key")),
                        message: format!("{e} (`flexrtd keygen` makes a pair)"),
                    });
                    None
                }
            }
        };
        let public = r.text("rt.core_public_key");
        let core = if public.is_empty() {
            None
        } else {
            match from_hex::<32>(&public) {
                Ok(b) => Some(PublicKey::from_bytes(b)),
                Err(e) => {
                    problems.push(ConfigProblem {
                        key: "rt.core_public_key".into(),
                        source: Some(source_of(r, "rt.core_public_key")),
                        message: e,
                    });
                    None
                }
            }
        };
        if problems.is_empty() {
            Ok(Self { signing, core })
        } else {
            Err(problems)
        }
    }
}

/// What flexpoold keeps of the core's reports.
#[derive(Debug, Default)]
struct State_ {
    /// The last verified report's sequence.
    last_seq: Option<u64>,
    /// When it arrived, wall clock, Unix seconds.
    received: Option<i64>,
    /// The last verified report, without its seconds.
    report: Option<Report>,
    /// Seconds per group, oldest first.
    series: BTreeMap<String, VecDeque<flexpool_rt::Second>>,
    /// The core's events, oldest first.
    events: VecDeque<flexpool_rt::ReportEvent>,
    /// When each condition was first seen, the engine's clock.
    since: BTreeMap<String, i64>,
    /// The reserve held per day, as last read (the tick never waits for it).
    held: BTreeMap<Date, Option<crate::book::HeldBlocks>>,
}

/// The conduit.
#[derive(Debug)]
pub struct Rt {
    book: Arc<Book>,
    alarms: Arc<Alarms>,
    portfolio: Arc<Portfolio>,
    keys: Keys,
    state: Mutex<State_>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn wall_now() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}

fn problem(code: ErrorCode, detail: impl Into<String>) -> Response {
    ClientError::new(code, detail.into()).into_response()
}

/// A refusal, boxed: a response is large.
type Rejection = Box<Response>;

/// Whole kW through the quantisation boundary (`flexpool_core::quantize`), in `direction`.
fn whole_kw(kw: f64, direction: RoundDirection) -> i64 {
    Granularity::new(Decimal::ONE, direction)
        .ok()
        .and_then(|g| quantize(kw, g).ok())
        .and_then(|q| q.value.to_i64())
        .unwrap_or(0)
}

fn rated(a: &flexpool_portfolio::Asset) -> f64 {
    a.rated_kw.value().to_f64().unwrap_or_default()
}

/// The part of a second's measured reserve the TSO accepts, kW (035-afrr-energy/FR-003): in the
/// setpoint's direction, and no more than the corridor when the second was outside the
/// acceptable band. Nothing while aFRR is off or unmeasured.
#[expect(clippy::cast_precision_loss, reason = "kW of one battery group")]
fn accepted_kw(s: &flexpool_rt::Second) -> f64 {
    let (Some(r), Some(band)) = (s.reserve_kw, s.band) else {
        return 0.0;
    };
    let (low, high) = match band {
        flexpool_rt::Band::Outside => (s.low_kw.min(0), s.high_kw.max(0)),
        _ => (i64::MIN, i64::MAX),
    };
    (match s.setpoint_kw.signum() {
        1 => r.clamp(0, high),
        -1 => r.clamp(low, 0),
        _ => 0,
    }) as f64
}

/// The reserve groups with aFRR and their batteries.
fn afrr_groups(
    p: &Portfolio,
) -> Vec<(
    &flexpool_portfolio::ReserveGroup,
    Vec<&flexpool_portfolio::Asset>,
)> {
    p.reserve_groups()
        .filter(|g| g.products.contains(&ReserveProduct::Afrr))
        .map(|g| {
            let batteries = p
                .assets()
                .filter(|a| {
                    a.kind == AssetKind::Battery
                        && p.reserve_group_of(a).is_some_and(|r| r.id == g.id)
                })
                .collect::<Vec<_>>();
            (g, batteries)
        })
        .filter(|(_, b)| !b.is_empty())
        .collect()
}

impl Rt {
    /// The conduit over the book.
    #[must_use]
    pub fn new(
        book: Arc<Book>,
        alarms: Arc<Alarms>,
        portfolio: Arc<Portfolio>,
        keys: Keys,
    ) -> Arc<Self> {
        let rt = Arc::new(Self {
            book,
            alarms: Arc::clone(&alarms),
            portfolio,
            keys,
            state: Mutex::new(State_::default()),
        });
        if rt.keys.core.is_some() {
            let weak = Arc::downgrade(&rt);
            alarms.add_conditions(Arc::new(move |now| {
                weak.upgrade()
                    .map(|r| r.conditions(now))
                    .unwrap_or_default()
            }));
        }
        rt
    }

    /// The plan of `day`: the awarded aFRR per reserve group and quarter, and every battery's
    /// operating point from the released schedule; `None` without a balancing release.
    pub(crate) fn plan(&self, day: Date, issued_at: OffsetDateTime) -> Option<Plan> {
        let (blocks, held, _) = self.book.held_blocks(day)?;
        self.remember(day, Some((blocks.clone(), held.clone(), 0)));
        let schedule = self.book.schedule_kw(day);
        let business = BusinessDay::new(day).ok()?;
        let p = &*self.portfolio;
        let groups = afrr_groups(p);
        let mut out = Vec::new();
        for (g, batteries) in &groups {
            let pool = g.pool.as_str();
            // A pool's award, split over its aFRR groups by rated power.
            let pool_rated: f64 = groups
                .iter()
                .filter(|(o, _)| o.pool == g.pool)
                .flat_map(|(_, b)| b.iter().map(|a| rated(a)))
                .sum();
            let group_rated: f64 = batteries.iter().map(|a| rated(a)).sum();
            let share = if pool_rated > 0.0 {
                group_rated / pool_rated
            } else {
                0.0
            };
            // The schedule spreads a pool's position over its batteries by their shares of the
            // shared battery the plan was made on (048).
            let shares = self.book.pool_shares(pool);
            let pool_kw = schedule.as_ref().and_then(|s| {
                s.pools
                    .iter()
                    .find(|(id, _)| id == pool)
                    .map(|(_, kw)| (s, kw))
            });
            let mut quarters = Vec::new();
            let mut t = business.start().unix_timestamp();
            let end = business.end().unix_timestamp();
            while t < end {
                let block = blocks.iter().position(|(s, e)| *s <= t && t < *e);
                let [_, pos, neg] = block
                    .and_then(|b| held.get(pool).and_then(|v| v.get(b)).copied())
                    .unwrap_or([0.0; 3]);
                let unit_kw = pool_kw.and_then(|(s, kw)| {
                    s.starts
                        .iter()
                        .position(|u| *u <= t && t < u + s.unit_secs)
                        .and_then(|i| kw.get(i).copied())
                });
                let operating_kw = batteries
                    .iter()
                    .map(|a| {
                        let r = rated(a);
                        let s = shares
                            .iter()
                            .find(|(b, _)| b.id == a.id)
                            .map_or(0.0, |(_, s)| *s);
                        let kw = unit_kw.map_or(0.0, |kw| kw * s);
                        #[expect(clippy::cast_possible_truncation, reason = "kW of one battery")]
                        let cap = r as i64;
                        whole_kw(kw, RoundDirection::NearestHalfEven).clamp(-cap, cap)
                    })
                    .collect();
                quarters.push(Quarter {
                    start: OffsetDateTime::from_unix_timestamp(t).ok()?,
                    afrr_pos_kw: whole_kw(pos * 1000.0 * share, RoundDirection::TowardZero),
                    afrr_neg_kw: whole_kw(neg * 1000.0 * share, RoundDirection::TowardZero),
                    operating_kw,
                });
                t += QUARTER_S;
            }
            out.push(GroupPlan {
                id: g.id.as_str().to_owned(),
                batteries: batteries
                    .iter()
                    .map(|a| BatteryPlan {
                        id: a.id.as_str().to_owned(),
                        rated_kw: whole_kw(rated(a), RoundDirection::TowardZero),
                    })
                    .collect(),
                quarters,
            });
        }
        Some(Plan {
            day: day.to_string(),
            issued_at,
            valid_from: business.start(),
            valid_until: business.end(),
            journal_head: self.alarms.journal_head(),
            groups: out,
        })
    }

    fn remember(&self, day: Date, held: Option<crate::book::HeldBlocks>) {
        let mut s = lock(&self.state);
        s.held.insert(day, held);
        while s.held.len() > 4 {
            s.held.pop_first();
        }
    }

    /// Whether aFRR is awarded at `t` (Unix seconds) to `group`, or to any group when `None`,
    /// without waiting on the book.
    fn awarded_at(&self, t: i64, group: Option<&str>) -> bool {
        let Some(day) = OffsetDateTime::from_unix_timestamp(t)
            .ok()
            .and_then(|i| BusinessDay::containing(i).ok())
            .map(|d| d.date())
        else {
            return false;
        };
        let held = match self.book.try_held_blocks(day) {
            Some(h) => {
                self.remember(day, h.clone());
                h
            }
            None => lock(&self.state).held.get(&day).cloned().flatten(),
        };
        let Some((blocks, held, _)) = held else {
            return false;
        };
        let Some(b) = blocks.iter().position(|(s, e)| *s <= t && t < *e) else {
            return false;
        };
        afrr_groups(&self.portfolio).iter().any(|(g, _)| {
            group.is_none_or(|id| g.id.as_str() == id)
                && held
                    .get(g.pool.as_str())
                    .and_then(|v| v.get(b))
                    .is_some_and(|[_, pos, neg]| *pos > 0.0 || *neg > 0.0)
        })
    }

    /// The signature of `body`, hex.
    fn sign(&self, body: &[u8]) -> Option<String> {
        self.keys
            .signing
            .as_ref()
            .map(|k| k.sign(PLAN_CONTEXT, body).to_string())
    }

    /// Takes a report: verified against the core's key, newer than the last (033-afrr-loop/SR-006).
    ///
    /// # Errors
    /// The problem to answer.
    pub fn receive(
        &self,
        signature: Option<&str>,
        body: &[u8],
        wall: i64,
    ) -> Result<(), Rejection> {
        let Some(key) = self.keys.core else {
            return Err(Box::new(problem(
                ErrorCode::Conflict,
                "rt.core_public_key is not set: no report is accepted",
            )));
        };
        let verified = signature
            .and_then(|s| from_hex::<64>(s).ok())
            .map(Signature::from_bytes)
            .is_some_and(|sig| key.verify(REPORT_CONTEXT, body, &sig).is_ok());
        if !verified {
            tracing::warn!("a real-time report was refused: its signature does not verify");
            return Err(Box::new(problem(
                ErrorCode::Unauthorized,
                "the report's signature does not verify against rt.core_public_key",
            )));
        }
        let report: Report = serde_json::from_slice(body).map_err(|e| {
            Box::new(problem(
                ErrorCode::InvalidRequest,
                format!("not a report: {e}"),
            ))
        })?;
        let mut s = lock(&self.state);
        if s.last_seq.is_some_and(|last| report.seq <= last) {
            return Err(Box::new(problem(
                ErrorCode::Conflict,
                format!(
                    "report {} is not newer than {}",
                    report.seq,
                    s.last_seq.unwrap_or(0)
                ),
            )));
        }
        s.last_seq = Some(report.seq);
        s.received = Some(wall);
        // Only now, verified and newer, do its quarters reach the book (035-afrr-energy/SR-001).
        self.book
            .activated(report.groups.iter().flat_map(|g| &g.quarters));
        for g in &report.groups {
            let series = s.series.entry(g.id.clone()).or_default();
            for sec in &g.seconds {
                // A restarted core may repeat seconds: keep one per second, ascending.
                while series.back().is_some_and(|b| b.t >= sec.t) {
                    series.pop_back();
                }
                series.push_back(*sec);
            }
            while series
                .front()
                .is_some_and(|f| series.back().is_some_and(|b| b.t - f.t >= KEEP_S))
            {
                series.pop_front();
            }
            // The running quarter's accepted aFRR to the book (035-afrr-energy/FR-003).
            if let Some(last) = series.back() {
                let quarter = last.t - last.t.rem_euclid(QUARTER_S);
                let kws: f64 = series
                    .iter()
                    .filter(|s| s.t >= quarter)
                    .map(accepted_kw)
                    .sum();
                self.book
                    .running(&g.id, quarter, kws, accepted_kw(last), last.t);
            }
        }
        for e in &report.events {
            s.events.push_back(e.clone());
        }
        while s.events.len() > KEEP_EVENTS {
            s.events.pop_front();
        }
        let mut kept = report;
        for g in &mut kept.groups {
            g.seconds.clear();
        }
        kept.events.clear();
        s.report = Some(kept);
        Ok(())
    }

    /// What the conditions see now (the engine's clock `now`; freshness on the wall clock).
    fn conditions(&self, now: i64) -> Vec<Condition> {
        let wall = wall_now();
        let (fresh, report) = {
            let s = lock(&self.state);
            (
                s.received.is_some_and(|r| wall - r <= SILENT_S),
                s.report.clone(),
            )
        };
        let mut want: Vec<(String, String)> = Vec::new();
        match (&report, fresh) {
            (Some(r), true) => {
                for g in &r.groups {
                    match g.mode {
                        flexpool_rt::Mode::SetpointLost | flexpool_rt::Mode::Manual => {
                            want.push(("alarm.rt-setpoint-lost".into(), g.id.clone()));
                        }
                        flexpool_rt::Mode::NoPlan if self.awarded_at(r.t, Some(&g.id)) => {
                            want.push(("alarm.rt-plan-expired".into(), g.id.clone()));
                        }
                        _ => {}
                    }
                }
            }
            (report, _) => {
                let t = report.as_ref().map_or(now, |r| r.t);
                if self.awarded_at(t, None) || self.awarded_at(now, None) {
                    let core = report.as_ref().map_or("flexrtd", |r| r.core.as_str());
                    want.push(("alarm.rt-silent".into(), core.to_owned()));
                }
            }
        }
        let mut s = lock(&self.state);
        let keys: Vec<String> = want.iter().map(|(r, sub)| format!("{r}/{sub}")).collect();
        s.since.retain(|k, _| keys.contains(k));
        want.into_iter()
            .zip(keys)
            .map(|((rule, subject), key)| Condition {
                since: *s.since.entry(key).or_insert(now),
                rule,
                subject,
                affected: 1,
            })
            .collect()
    }

    /// The view for the desk.
    fn view(&self) -> RtView {
        let wall = wall_now();
        let s = lock(&self.state);
        let mw = |kw: i64| kw as f64 / 1000.0;
        let names: BTreeMap<String, String> = self
            .portfolio
            .reserve_groups()
            .map(|g| (g.id.as_str().to_owned(), g.name.clone()))
            .collect();
        let rfc = |t: i64| {
            OffsetDateTime::from_unix_timestamp(t)
                .ok()
                .and_then(|t| t.format(&Rfc3339).ok())
                .unwrap_or_default()
        };
        let Some(r) = &s.report else {
            return RtView {
                configured: self.keys.core.is_some(),
                core: None,
                groups: Vec::new(),
                events: Vec::new(),
            };
        };
        let groups = r
            .groups
            .iter()
            .map(|g| {
                let empty = VecDeque::new();
                let series = s.series.get(&g.id).unwrap_or(&empty);
                RtGroup {
                    id: g.id.clone(),
                    name: names.get(&g.id).cloned().unwrap_or_else(|| g.id.clone()),
                    mode: g.mode.name(),
                    since: rfc(g.since),
                    manual: g.manual.as_ref().map(|m| RtManual {
                        mw: mw(m.kw),
                        by: m.by.clone(),
                        reason: m.reason.clone(),
                        since: rfc(m.since),
                    }),
                    afrr_pos_mw: mw(g.afrr_pos_kw),
                    afrr_neg_mw: mw(g.afrr_neg_kw),
                    plan_valid_until: r
                        .plans
                        .iter()
                        .filter(|p| p.valid_until > r.t)
                        .map(|p| p.valid_until)
                        .max()
                        .map(rfc),
                    quarter: g.quarters.last().map(|q| RtQuarter {
                        start: rfc(q.start),
                        seconds: q.seconds,
                        allowed: q.allowed,
                        acceptable: q.acceptable,
                        outside: q.outside,
                        passed: q.passed,
                        requested_mwh: mwh(q.requested_pos_wh, q.requested_neg_wh),
                        delivered_mwh: mwh(q.delivered_pos_wh, q.delivered_neg_wh),
                        accepted_mwh: mwh(q.accepted_pos_wh, q.accepted_neg_wh),
                    }),
                    series: RtSeries {
                        start: series.front().map(|f| rfc(f.t)),
                        step_s: 1,
                        target_mw: series.iter().map(|x| x.target_kw.map(mw)).collect(),
                        setpoint_mw: series.iter().map(|x| mw(x.setpoint_kw)).collect(),
                        low_mw: series.iter().map(|x| mw(x.low_kw)).collect(),
                        high_mw: series.iter().map(|x| mw(x.high_kw)).collect(),
                        reserve_mw: series.iter().map(|x| x.reserve_kw.map(mw)).collect(),
                    },
                }
            })
            .collect();
        RtView {
            configured: true,
            core: Some(RtCore {
                id: r.core.clone(),
                node: r.node,
                voters: r.voters,
                reachable: r.reachable,
                seq: r.seq,
                at: rfc(r.t),
                received_s_ago: s.received.map_or(0, |x| (wall - x).max(0)),
                journal_head: r.journal_head.clone(),
                planning_contact: r.planning_contact.map(rfc),
                plans: r
                    .plans
                    .iter()
                    .map(|p| RtPlanRef {
                        day: p.day.clone(),
                        digest: p.digest.clone(),
                        issued_at: rfc(p.issued_at),
                        valid_until: rfc(p.valid_until),
                    })
                    .collect(),
            }),
            groups,
            events: s
                .events
                .iter()
                .rev()
                .map(|e| RtEvent {
                    at: rfc(e.t),
                    kind: e.kind.clone(),
                    group: e.group.clone(),
                    text: e.text.clone(),
                })
                .collect(),
        }
    }
}

// ── views ──────────────────────────────────────────────────────────────────────────────────────

/// The real-time plane as the last reports show it.
#[derive(Debug, Serialize, ToSchema)]
pub struct RtView {
    /// Whether `rt.core_public_key` is set.
    pub configured: bool,
    /// The core, once a report arrived.
    pub core: Option<RtCore>,
    /// The reserve groups.
    pub groups: Vec<RtGroup>,
    /// The core's last events, newest first.
    pub events: Vec<RtEvent>,
}

/// The core.
#[derive(Debug, Serialize, ToSchema)]
pub struct RtCore {
    /// Its name.
    pub id: String,
    /// The node of its group that leads and wrote the last report.
    pub node: u64,
    /// The voters of its group: 1 for a lone core, 3 for the hot-standby group.
    pub voters: u64,
    /// The voters the leader reaches, itself included. At a bare majority the group has no
    /// spare: one more loss stops it.
    pub reachable: u64,
    /// The last report's sequence.
    pub seq: u64,
    /// The core's clock in it (RFC 3339).
    pub at: String,
    /// Seconds since it arrived.
    pub received_s_ago: i64,
    /// The core journal's head.
    pub journal_head: String,
    /// The core's clock at its last plan fetch (RFC 3339).
    pub planning_contact: Option<String>,
    /// The plans it holds.
    pub plans: Vec<RtPlanRef>,
}

/// A plan the core holds.
#[derive(Debug, Serialize, ToSchema)]
pub struct RtPlanRef {
    /// The delivery day.
    pub day: String,
    /// Its digest.
    pub digest: String,
    /// Issued (RFC 3339).
    pub issued_at: String,
    /// Valid until (RFC 3339).
    pub valid_until: String,
}

/// A reserve group in the real-time plane.
#[derive(Debug, Serialize, ToSchema)]
pub struct RtGroup {
    /// The reserve group.
    pub id: String,
    /// Its name.
    pub name: String,
    /// `no-plan`, `off`, `following`, `setpoint-lost` or `manual`.
    pub mode: &'static str,
    /// Since (RFC 3339).
    pub since: String,
    /// The manual setpoint in force.
    pub manual: Option<RtManual>,
    /// Positive aFRR held now, MW.
    pub afrr_pos_mw: f64,
    /// Negative aFRR held now, MW.
    pub afrr_neg_mw: f64,
    /// The end of the plans held (RFC 3339).
    pub plan_valid_until: Option<String>,
    /// The last quarter judged.
    pub quarter: Option<RtQuarter>,
    /// The last fifteen minutes, one value per second.
    pub series: RtSeries,
}

/// A manual setpoint.
#[derive(Debug, Serialize, ToSchema)]
pub struct RtManual {
    /// Reserve, MW.
    pub mw: f64,
    /// Who.
    pub by: String,
    /// Why.
    pub reason: String,
    /// Since (RFC 3339).
    pub since: String,
}

/// A quarter's verdict.
#[derive(Debug, Serialize, ToSchema)]
pub struct RtQuarter {
    /// Start (RFC 3339).
    pub start: String,
    /// Seconds judged.
    pub seconds: u32,
    /// In the allowed band.
    pub allowed: u32,
    /// In the acceptable, not the allowed band.
    pub acceptable: u32,
    /// Outside.
    pub outside: u32,
    /// Passed.
    pub passed: bool,
    /// aFRR energy the TSO's setpoint asked for, MWh, injection positive.
    pub requested_mwh: f64,
    /// Reserve energy delivered, MWh.
    pub delivered_mwh: f64,
    /// Delivered energy inside the acceptance channel: what the TSO books as aFRR energy, MWh.
    pub accepted_mwh: f64,
}

/// Net energy of a direction pair, Wh to MWh with three decimals.
#[expect(clippy::cast_precision_loss, reason = "Wh of a quarter hour")]
fn mwh(pos_wh: u64, neg_wh: u64) -> f64 {
    ((pos_wh as f64 - neg_wh as f64) / 1000.0).round() / 1000.0 + 0.0
}

/// Seconds of a group.
#[derive(Debug, Serialize, ToSchema)]
pub struct RtSeries {
    /// The first second (RFC 3339).
    pub start: Option<String>,
    /// Always 1.
    pub step_s: u8,
    /// The TSO's target, MW.
    pub target_mw: Vec<Option<f64>>,
    /// The reserve setpoint, MW.
    pub setpoint_mw: Vec<f64>,
    /// The corridor's lower edge, MW.
    pub low_mw: Vec<f64>,
    /// The corridor's upper edge, MW.
    pub high_mw: Vec<f64>,
    /// The measured reserve, MW.
    pub reserve_mw: Vec<Option<f64>>,
}

/// Something the core decided.
#[derive(Debug, Serialize, ToSchema)]
pub struct RtEvent {
    /// When, the core's clock (RFC 3339).
    pub at: String,
    /// Its kind.
    pub kind: String,
    /// The reserve group.
    pub group: Option<String>,
    /// In words.
    pub text: String,
}

/// `?day=`.
#[derive(Debug, Deserialize, IntoParams)]
pub struct DayParams {
    /// The delivery day, `YYYY-MM-DD`.
    pub day: String,
}

// ── routes ─────────────────────────────────────────────────────────────────────────────────────

/// The signed plan of a delivery day for the real-time plane: the awarded aFRR per reserve group
/// and quarter and every battery's operating point. Fetched by flexrtd; no MCP tool.
#[utoipa::path(get, path = "/api/v1/rt/plan", tag = "rt", params(DayParams),
    responses(
        (status = 200, description = "The plan; `x-flexpool-signature` is its Ed25519 signature under the context `flexpool.rt.plan.v1` (factlog), hex", content_type = "application/json", body = String),
        (status = 404, description = "No balancing release for the day", body = crate::ProblemSchema),
        (status = 409, description = "rt.signing_key is not set", body = crate::ProblemSchema)))]
async fn plan(State(rt): State<Arc<Rt>>, Query(q): Query<DayParams>) -> Response {
    let Ok(day) = Date::parse(
        &q.day,
        time::macros::format_description!("[year]-[month]-[day]"),
    ) else {
        return problem(ErrorCode::InvalidRequest, "day must be YYYY-MM-DD");
    };
    if rt.keys.signing.is_none() {
        return problem(
            ErrorCode::Conflict,
            "rt.signing_key is not set: no plan is served",
        );
    }
    rt.book.ready().await;
    let Some(plan) = rt.plan(day, OffsetDateTime::now_utc()) else {
        return problem(
            ErrorCode::NotFound,
            format!("no balancing release for {day}"),
        );
    };
    let Ok(body) = serde_json::to_vec(&plan) else {
        return problem(ErrorCode::Internal, "the plan cannot be written");
    };
    let signature = rt.sign(&body).unwrap_or_default();
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/json".to_owned()),
            (header::HeaderName::from_static(SIGNATURE_HEADER), signature),
        ],
        body,
    )
        .into_response()
}

/// A signed report of the real-time core, every five seconds. Verified against
/// `rt.core_public_key`; its sequence must be newer than the last. No MCP tool.
#[utoipa::path(post, path = "/api/v1/rt/reports", tag = "rt",
    request_body(content = String, description = "The report (JSON); `x-flexpool-signature` its Ed25519 signature under the context `flexpool.rt.report.v1` (factlog), hex", content_type = "application/json"),
    responses(
        (status = 204, description = "Taken"),
        (status = 401, description = "The signature does not verify", body = crate::ProblemSchema),
        (status = 409, description = "rt.core_public_key is not set, or not newer than the last", body = crate::ProblemSchema)))]
async fn reports(State(rt): State<Arc<Rt>>, headers: HeaderMap, body: Bytes) -> Response {
    let signature = headers.get(SIGNATURE_HEADER).and_then(|v| v.to_str().ok());
    match rt.receive(signature, &body, wall_now()) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(r) => *r,
    }
}

/// The real-time plane as its last reports show it: each reserve group's mode, the last fifteen
/// minutes of target, corridor and reserve, the plans the core holds and its events.
#[utoipa::path(get, path = "/api/v1/rt", tag = "rt",
    responses((status = 200, description = "The real-time plane", body = RtView)),
    extensions(("x-mcp" = json!({"tool": "get_realtime", "level": "read"}))))]
async fn view(State(rt): State<Arc<Rt>>) -> Json<RtView> {
    Json(rt.view())
}

/// The conduit's routes.
pub fn routes(rt: Arc<Rt>) -> Router {
    Router::new()
        .route("/api/v1/rt", get(view))
        .route("/api/v1/rt/plan", get(plan))
        .route("/api/v1/rt/reports", post(reports))
        .with_state(rt)
}

/// The conduit's description.
#[derive(utoipa::OpenApi)]
#[openapi(
    paths(plan, reports, view),
    components(schemas(RtView, RtCore, RtPlanRef, RtGroup, RtManual, RtQuarter, RtSeries, RtEvent)),
    tags((name = "rt", description = "The conduit to the real-time plane, flexrtd: the signed plan it fetches, the signed reports it writes out"))
)]
pub struct RtDoc;

#[cfg(test)]
mod tests {
    use flexpool_rt::{Band, Second};

    use super::accepted_kw;

    fn second(setpoint_kw: i64, reserve_kw: Option<i64>, band: Option<Band>) -> Second {
        Second {
            t: 0,
            target_kw: Some(setpoint_kw),
            setpoint_kw,
            low_kw: setpoint_kw,
            high_kw: setpoint_kw,
            reserve_kw,
            band,
        }
    }

    /// 035-afrr-energy/SR-002 in the running quarter: only the reserve in the setpoint's
    /// direction is expected, and no more than the corridor when outside the acceptable band.
    #[test]
    fn a_second_is_accepted_only_toward_the_setpoint_and_within_the_channel() {
        assert!(
            (accepted_kw(&second(-4_000, Some(-4_100), Some(Band::Acceptable))) + 4_100.0).abs()
                < f64::EPSILON
        );
        assert!(
            (accepted_kw(&second(-4_000, Some(-6_000), Some(Band::Outside))) + 4_000.0).abs()
                < f64::EPSILON
        );
        assert!(
            (accepted_kw(&second(4_000, Some(-500), Some(Band::Outside)))).abs() < f64::EPSILON
        );
        assert!(
            (accepted_kw(&second(4_000, Some(4_000), None))).abs() < f64::EPSILON,
            "aFRR off"
        );
        assert!(
            (accepted_kw(&second(4_000, None, Some(Band::Allowed)))).abs() < f64::EPSILON,
            "unmeasured"
        );
        assert!(
            (accepted_kw(&second(0, Some(300), Some(Band::Allowed)))).abs() < f64::EPSILON,
            "nothing asked"
        );
    }
}
