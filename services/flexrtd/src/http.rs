//! The core's own listener: the status page, `status.json`, and the manual setpoint. Loopback by
//! default, behind the service shell's authentication. No MCP endpoint, no desk — no agent reaches
//! the control path (033-afrr-loop/SR-002). A manual setpoint is taken only by the node that leads;
//! a standby refuses it and names the leader (034-rt-failover/SR-005).

use std::collections::BTreeMap;
use std::sync::{Arc, MutexGuard, PoisonError};

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use flexpool_service::auth::Identity;
use flexpool_service::problem::{ClientError, ErrorCode};
use serde::{Deserialize, Serialize};

use crate::core::{Core, ManualError};
use crate::node::Node;
use crate::status::{Draft, Lang, encode, manual_page, page};

/// What the routes share: the node.
pub type Shared = Arc<Node>;

fn lock(node: &Shared) -> MutexGuard<'_, Core> {
    node.core().lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, Serialize)]
struct Health {
    status: &'static str,
    version: &'static str,
    service: &'static str,
}

async fn healthz() -> Json<Health> {
    Json(Health {
        status: "ok",
        version: crate::VERSION,
        service: "flexrtd",
    })
}

async fn index(
    State(core): State<Shared>,
    Query(q): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Html<String> {
    let lang = lang_of(&q, &headers);
    let status = lock(&core).status();
    Html(page(&status, lang, q.get("error").map(String::as_str)))
}

fn lang_of(q: &BTreeMap<String, String>, headers: &HeaderMap) -> Lang {
    Lang::pick(
        q.get("lang").map(String::as_str),
        headers
            .get(header::ACCEPT_LANGUAGE)
            .and_then(|v| v.to_str().ok()),
    )
}

async fn manual_form(
    State(core): State<Shared>,
    Query(q): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let lang = lang_of(&q, &headers);
    let status = lock(&core).status();
    let get = |k: &str| q.get(k).map_or("", String::as_str);
    let draft = Draft {
        mw: get("mw"),
        reason: get("reason"),
        error: q.get("error").map(String::as_str),
    };
    manual_page(&status, get("group"), lang, &draft).map_or_else(
        || Redirect::to(&format!("/?lang={}", lang.code())).into_response(),
        |html| Html(html).into_response(),
    )
}

async fn status_json(State(core): State<Shared>) -> Response {
    Json(lock(&core).status()).into_response()
}

/// A manual setpoint.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManualRequest {
    /// The reserve group.
    pub group: String,
    /// Reserve, MW, injection positive. A form sends text, possibly with a decimal comma.
    #[serde(default)]
    pub mw: Option<serde_json::Value>,
    /// The TSO's instruction.
    #[serde(default)]
    pub reason: String,
}

fn parse_form(body: &[u8]) -> BTreeMap<String, String> {
    let decode = |s: &str| {
        let s = s.replace('+', " ");
        let bytes = s.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%'
                && i + 2 < bytes.len()
                && let Some(b) = std::str::from_utf8(&bytes[i + 1..i + 3])
                    .ok()
                    .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(b);
                i += 3;
            } else {
                out.push(bytes[i]);
                i += 1;
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    };
    String::from_utf8_lossy(body)
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (decode(k), decode(v)))
        .collect()
}

fn is_form(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|c| c.starts_with("application/x-www-form-urlencoded"))
}

fn mw_of(v: Option<&serde_json::Value>) -> Option<f64> {
    match v? {
        serde_json::Value::Number(n) => n.as_f64(),
        serde_json::Value::String(s) => s.trim().replace(',', ".").replace('−', "-").parse().ok(),
        _ => None,
    }
}

/// Where a form goes after a refusal: back to what it came from, with what was typed.
enum Back<'a> {
    /// The status page.
    Status,
    /// The manual-setpoint page.
    Manual {
        group: &'a str,
        mw: &'a str,
        reason: &'a str,
    },
}

fn answer(
    form: bool,
    lang: Option<&String>,
    back: &Back<'_>,
    result: Result<(), ManualError>,
) -> Response {
    let lang = encode(lang.map_or("de", String::as_str));
    match (form, result) {
        (true, Ok(())) => Redirect::to(&format!("/?lang={lang}")).into_response(),
        (true, Err(e)) => Redirect::to(&match back {
            Back::Status => format!("/?lang={lang}&error={}", e.code()),
            Back::Manual { group, mw, reason } => format!(
                "/manual?group={}&lang={lang}&mw={}&reason={}&error={}",
                encode(group),
                encode(mw),
                encode(reason),
                e.code()
            ),
        })
        .into_response(),
        (false, Ok(())) => StatusCode::NO_CONTENT.into_response(),
        (false, Err(e)) => ClientError::new(ErrorCode::Conflict, e.to_string()).into_response(),
    }
}

fn who(identity: Option<Extension<Identity>>) -> String {
    identity.map_or_else(|| "unknown".to_owned(), |Extension(i)| i.0)
}

async fn manual(
    State(core): State<Shared>,
    Query(q): Query<BTreeMap<String, String>>,
    identity: Option<Extension<Identity>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let form = is_form(&headers);
    let request = if form {
        let f = parse_form(&body);
        Ok(ManualRequest {
            group: f.get("group").cloned().unwrap_or_default(),
            mw: f.get("mw").cloned().map(serde_json::Value::String),
            reason: f.get("reason").cloned().unwrap_or_default(),
        })
    } else {
        serde_json::from_slice::<ManualRequest>(&body).map_err(|e| e.to_string())
    };
    let request = match request {
        Ok(r) => r,
        Err(e) => {
            return ClientError::new(
                ErrorCode::InvalidRequest,
                format!("not a manual setpoint: {e}"),
            )
            .into_response();
        }
    };
    let typed = match &request.mw {
        Some(serde_json::Value::String(s)) => s.clone(),
        _ => String::new(),
    };
    let back = Back::Manual {
        group: &request.group,
        mw: &typed,
        reason: &request.reason,
    };
    let Some(mw) = mw_of(request.mw.as_ref()) else {
        if form {
            return answer(true, q.get("lang"), &back, Err(ManualError::NotMw));
        }
        return ClientError::new(ErrorCode::InvalidRequest, "mw must be a number of MW")
            .into_response();
    };
    if request.reason.trim().is_empty() && !form {
        return ClientError::new(
            ErrorCode::InvalidRequest,
            "a reason is required: whose instruction, when",
        )
        .into_response();
    }
    let by = who(identity);
    let result = core
        .set_manual(&request.group, mw, &by, &request.reason)
        .await;
    if let Err(e) = &result {
        tracing::warn!(group = request.group, error = %e, "a manual setpoint was refused");
    }
    answer(form, q.get("lang"), &back, result)
}

/// Ends a manual setpoint.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EndRequest {
    /// The reserve group.
    pub group: String,
}

async fn end_manual(
    State(core): State<Shared>,
    Query(q): Query<BTreeMap<String, String>>,
    identity: Option<Extension<Identity>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let form = is_form(&headers);
    let group = if form {
        parse_form(&body).get("group").cloned().unwrap_or_default()
    } else {
        match serde_json::from_slice::<EndRequest>(&body) {
            Ok(r) => r.group,
            Err(e) => {
                return ClientError::new(ErrorCode::InvalidRequest, e.to_string()).into_response();
            }
        }
    };
    let by = who(identity);
    let result = core.end_manual(&group, &by).await;
    answer(form, q.get("lang"), &Back::Status, result)
}

/// The core's routes, unhardened.
pub fn routes(core: Shared) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/livez", get(healthz))
        .route("/readyz", get(healthz))
        .route("/", get(index))
        .route("/status.json", get(status_json))
        .route("/manual", get(manual_form).post(manual))
        .route("/manual/end", post(end_manual))
        .with_state(core)
        .layer(axum::middleware::map_response(secure))
}

/// What every answer carries: the pages run no script, load nothing from elsewhere, post only to
/// themselves and are never framed, so a click on another site cannot be turned into a manual
/// setpoint (033-afrr-loop/SR-009).
async fn secure(mut response: Response) -> Response {
    let h = response.headers_mut();
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'",
        ),
    );
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}
