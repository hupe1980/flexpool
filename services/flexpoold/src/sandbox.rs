//! Scenario mode: a replayed market day on a test clock (spec 002).
//!
//! The routes here exist only when `sandbox.scenario` names a scenario file (market-replay/SR-001). Files are
//! read here — the replay crates are pure — with containment: a scenario's data file must be a
//! relative path inside the scenario's directory and at most 16 MiB (market-replay/SR-003).

use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use flexpool_rules::RuleBook;
use flexpool_service::problem::{ClientError, ErrorCode};
use flexpool_sim::{Event, Replay, Scenario};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use utoipa::{IntoParams, ToSchema};

/// Largest scenario or data file read.
pub const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// Header set on every response in scenario mode.
pub const SANDBOX_HEADER: &str = "x-flexpool-sandbox";

/// A loaded scenario, shared by the handlers.
#[derive(Debug)]
pub struct Sandbox {
    replay: Mutex<Replay>,
}

impl Sandbox {
    /// Wraps a replay.
    #[must_use]
    pub fn new(replay: Replay) -> Arc<Self> {
        Arc::new(Self {
            replay: Mutex::new(replay),
        })
    }

    /// The test clock, Unix seconds.
    #[must_use]
    pub fn now(&self) -> i64 {
        self.lock().clock().now().unix_timestamp()
    }

    /// Runs `f` with the replay (its bitemporal series, rules and clock), read-only.
    pub fn with_replay<R>(&self, f: impl FnOnce(&Replay) -> R) -> R {
        f(&self.lock())
    }

    /// The replayed scenario.
    #[must_use]
    pub fn scenario(&self) -> flexpool_sim::Scenario {
        self.lock().scenario().clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Replay> {
        // A poisoned lock means a handler panicked mid-move; the replay is still consistent
        // (moves are single assignments), so keep serving.
        self.replay
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

fn read_capped(path: &Path) -> Result<String, String> {
    let meta =
        std::fs::metadata(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if meta.len() > MAX_FILE_BYTES {
        return Err(format!(
            "{} is {} bytes, more than the {MAX_FILE_BYTES}-byte limit",
            path.display(),
            meta.len()
        ));
    }
    // The size check gives the clear message; the bounded read holds even if the file grows.
    crate::read_capped_utf8(path, MAX_FILE_BYTES)
}

/// Resolves a scenario's data file inside the scenario's directory (market-replay/SR-003).
///
/// # Errors
/// A sentence naming the problem.
pub fn contained(scenario_file: &Path, data: &Path) -> Result<PathBuf, String> {
    if data.is_absolute()
        || data
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err(format!(
            "market.file {:?} must be a relative path inside the scenario's directory",
            data.display().to_string()
        ));
    }
    let base = scenario_file.parent().unwrap_or_else(|| Path::new("."));
    let joined = base.join(data);
    // Symlinks could still point outside: compare canonical paths when the file exists.
    if let (Ok(base), Ok(target)) = (base.canonicalize(), joined.canonicalize())
        && !target.starts_with(&base)
    {
        return Err(format!(
            "market.file {:?} resolves outside the scenario's directory",
            data.display().to_string()
        ));
    }
    Ok(joined)
}

/// Loads and validates a scenario file, collecting every problem (parse, data file, data).
///
/// # Errors
/// Every problem as a sentence.
pub fn load(path: &Path) -> Result<Replay, Vec<String>> {
    let text = read_capped(path).map_err(|e| vec![e])?;
    let parsed = Scenario::parse(&text);
    let mut problems: Vec<String> = parsed
        .as_ref()
        .err()
        .map_or_else(Vec::new, |ps| ps.iter().map(ToString::to_string).collect());
    // The data file is checked even when other fields are invalid: every problem in one run.
    let data = flexpool_sim::scenario::data_file(&text).and_then(|data| {
        match contained(path, &data).and_then(|resolved| read_capped(&resolved)) {
            Ok(text) => Some(text),
            Err(e) => {
                problems.push(format!("market.file: {e}"));
                None
            }
        }
    });
    let scenario = match parsed {
        Ok(s) if problems.is_empty() => s,
        _ => return Err(problems),
    };
    let rules =
        RuleBook::bundled().map_err(|ps| ps.iter().map(ToString::to_string).collect::<Vec<_>>())?;
    Replay::new(scenario, rules, data.as_deref()).map_err(|e| vec![e.to_string()])
}

fn rfc3339(t: OffsetDateTime) -> String {
    t.format(&Rfc3339).unwrap_or_default()
}

/// One clock event.
#[derive(Debug, Serialize, ToSchema)]
pub struct EventView {
    /// When (RFC 3339).
    pub at: String,
    /// `gate-closed`, `published`, `day-started` or `day-ended`.
    pub kind: String,
    /// Rule or data id, if any.
    pub id: Option<String>,
}

impl From<&Event> for EventView {
    fn from(e: &Event) -> Self {
        use flexpool_sim::EventKind as K;
        let (kind, id) = match &e.kind {
            K::GateClosed(id) => ("gate-closed", Some(id.clone())),
            K::Published(id) => ("published", Some(id.clone())),
            K::DayStarted => ("day-started", None),
            K::DayEnded => ("day-ended", None),
        };
        Self {
            at: rfc3339(e.at),
            kind: kind.to_owned(),
            id,
        }
    }
}

/// `GET /api/v1/sandbox/clock`.
#[derive(Debug, Serialize, ToSchema)]
pub struct ClockView {
    /// Current instant of the test clock.
    pub now: String,
    /// Scenario name.
    pub scenario: String,
    /// Delivery day replayed.
    pub day: String,
    /// The next event, if any.
    pub next: Option<EventView>,
    /// Where the clock stops.
    pub end: String,
    /// Whether the clock has reached its end.
    pub finished: bool,
    /// Every scheduled event of the replayed day, in time order.
    pub events: Vec<EventView>,
}

/// `POST /api/v1/sandbox/clock/advance`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AdvanceRequest {
    /// `next-gate`, or an RFC 3339 instant.
    #[schema(example = "next-gate")]
    pub to: String,
}

/// The result of an advance.
#[derive(Debug, Serialize, ToSchema)]
pub struct Advanced {
    /// The clock after the move.
    pub now: String,
    /// Events passed, in order.
    pub fired: Vec<EventView>,
    /// Whether the clock has reached its end (a move past it stops there).
    pub finished: bool,
}

/// Query of the day-ahead prices.
#[derive(Debug, Deserialize, IntoParams)]
pub struct DayQuery {
    /// Delivery day, `YYYY-MM-DD`.
    pub day: String,
}

/// One day-ahead price.
#[derive(Debug, Serialize, ToSchema)]
pub struct PriceView {
    /// Interval start (RFC 3339, UTC).
    pub start: String,
    /// Price in EUR/MWh, exact decimal string.
    pub price: String,
}

/// The rule behind a value.
#[derive(Debug, Serialize, ToSchema)]
pub struct RuleRef {
    /// Rule id.
    pub rule: String,
    /// Source id.
    pub source: String,
    /// `checked` or `unverified`.
    pub status: String,
}

/// `GET /api/v1/market/day-ahead/prices`.
#[derive(Debug, Serialize, ToSchema)]
pub struct DayAheadView {
    /// Delivery day.
    pub day: String,
    /// Market time unit in minutes.
    pub mtu_minutes: u16,
    /// Always `EUR/MWh`.
    pub unit: &'static str,
    /// When these prices became known.
    pub known_at: String,
    /// The rule that set the time unit.
    pub mtu_rule: RuleRef,
    /// Prices in time order.
    pub prices: Vec<PriceView>,
}

/// The test clock.
#[utoipa::path(get, path = "/api/v1/sandbox/clock", tag = "sandbox",
    responses((status = 200, description = "The test clock", body = ClockView)))]
async fn clock(State(sandbox): State<Arc<Sandbox>>) -> Json<ClockView> {
    let r = sandbox.lock();
    Json(ClockView {
        now: rfc3339(r.clock().now()),
        scenario: r.scenario().name.clone(),
        day: r.scenario().day.to_string(),
        next: r.clock().next().map(EventView::from),
        end: rfc3339(r.clock().end()),
        finished: r.clock().finished(),
        events: r.clock().events().iter().map(EventView::from).collect(),
    })
}

/// Move the test clock forward.
#[utoipa::path(post, path = "/api/v1/sandbox/clock/advance", tag = "sandbox", request_body = AdvanceRequest,
    responses((status = 200, description = "Moved", body = Advanced),
              (status = 400, description = "Malformed request or a backwards move", body = crate::ProblemSchema)))]
async fn advance(State(sandbox): State<Arc<Sandbox>>, Json(req): Json<AdvanceRequest>) -> Response {
    let mut r = sandbox.lock();
    let fired = if req.to == "next-gate" {
        r.clock_mut().advance_next()
    } else {
        let Ok(to) = OffsetDateTime::parse(&req.to, &Rfc3339) else {
            return ClientError::new(
                ErrorCode::InvalidRequest,
                format!(
                    "`to` must be \"next-gate\" or an RFC 3339 instant, got {:?}",
                    req.to
                ),
            )
            .into_response();
        };
        match r.clock_mut().advance_to(to) {
            Ok(f) => f,
            Err(e) => {
                return ClientError::new(ErrorCode::InvalidRequest, e.to_string()).into_response();
            }
        }
    };
    Json(Advanced {
        now: rfc3339(r.clock().now()),
        fired: fired.iter().map(EventView::from).collect(),
        finished: r.clock().finished(),
    })
    .into_response()
}

/// Day-ahead prices of the scenario day, as known at the test clock.
#[utoipa::path(get, path = "/api/v1/market/day-ahead/prices", tag = "sandbox", params(DayQuery),
    responses((status = 200, description = "Prices as known now", body = DayAheadView),
              (status = 400, description = "Not the scenario day", body = crate::ProblemSchema),
              (status = 425, description = "Not yet published at the test clock", body = crate::ProblemSchema)))]
async fn prices(State(sandbox): State<Arc<Sandbox>>, Query(q): Query<DayQuery>) -> Response {
    let r = sandbox.lock();
    if q.day != r.scenario().day.to_string() {
        return ClientError::new(
            ErrorCode::InvalidRequest,
            format!(
                "this sandbox replays {}; {} is not available",
                r.scenario().day,
                q.day
            ),
        )
        .into_response();
    }
    let Some(da) = r.day_ahead() else {
        return ClientError::not_yet_known(
            format!(
                "day-ahead prices for {} are published at {}; the test clock is at {}",
                q.day,
                rfc3339(r.publication()),
                rfc3339(r.clock().now())
            ),
            rfc3339(r.publication()),
        )
        .into_response();
    };
    let status = r
        .rules()
        .source_of(da.mtu_rule)
        .map_or_else(String::new, |s| s.status.to_string());
    Json(DayAheadView {
        day: da.day.to_string(),
        mtu_minutes: da.mtu_minutes,
        unit: "EUR/MWh",
        known_at: rfc3339(da.known_at),
        mtu_rule: RuleRef {
            rule: da.mtu_rule.id.clone(),
            source: da.mtu_rule.source.clone(),
            status,
        },
        prices: da
            .prices
            .iter()
            .map(|o| PriceView {
                start: rfc3339(o.start),
                price: o.value.value().to_string(),
            })
            .collect(),
    })
    .into_response()
}

/// The scenario-mode routes.
pub fn routes(sandbox: Arc<Sandbox>) -> Router {
    Router::new()
        .route("/api/v1/sandbox/clock", get(clock))
        .route("/api/v1/sandbox/clock/advance", post(advance))
        .route("/api/v1/market/day-ahead/prices", get(prices))
        .with_state(sandbox)
}

#[derive(utoipa::OpenApi)]
#[openapi(paths(clock, advance, prices),
    components(schemas(ClockView, EventView, AdvanceRequest, Advanced, DayAheadView, PriceView, RuleRef)),
    tags((name = "sandbox", description = "Scenario mode only: a replayed market day on a test clock. Every response carries `x-flexpool-sandbox: true`.")))]
pub(crate) struct SandboxDoc;
