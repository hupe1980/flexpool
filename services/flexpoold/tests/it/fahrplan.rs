//! 050: Fahrplan acceptance over the signed intake, in the real daemon, and the synthetic case
//! for mako in `examples/fahrplan-acceptance/`.
//!
//! Every case runs on a fresh sandbox daemon: the day-ahead released, the results out, the
//! nomination read. Each step posts one answer (signed, as mako would) and reads the acceptance.
//! The expected outcome and state of each step are written here; the committed case files must
//! equal what this test produces. `FLEXPOOL_BLESS=1` rewrites them.

use super::*;
use serde_json::{Value, json};
use std::sync::Arc;

const SECRET: &str = "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw";
const OTHER_SECRET: &str = "whsec_C2VjcmV0LW5vdC1rbm93bi10by1mbGV4cG9vbA==";
const MAKO: &str = "https://estate.example/tenants/swm/mako";
const SCHEMA: &str = "urn:open-utility-stack:fahrplan-acceptance:1";
const DAY: &str = "2025-10-02";
const NORD: &str = "11XFLEXPOOLNORDQ";
const SUED: &str = "11XFLEXPOOLSUEDG";
const SUED_SUBMITTER: &str = "9900000000029";
const TRADER: &str = "11XFLEXPOOL-TRDF";
const IDA_OPEN: &str = "2025-10-01T13:00:00+02:00";
const IDA_PUBLISHED: &str = "2025-10-01T15:30:00+02:00";
const PORTFOLIO: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../examples/portfolios/demo"
);
const SCENARIO: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../examples/scenarios/demo.toml"
);
const CASES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../examples/fahrplan-acceptance"
);

/// A sandbox daemon over the demo, its market taking events signed with [`SECRET`]. On the
/// sandbox's clock every record and case file is the same on every run, and the journal stays in
/// memory; with `journal` it is that file on the wall clock, so a restart can read it.
async fn start(journal: Option<&std::path::Path>) -> Daemon {
    let env = [
        (
            "FLEXPOOL_EVENTS_SOURCE",
            "https://estate.example/tenants/swm/flexpool",
        ),
        ("FLEXPOOL_EVENTS_INBOUND_SECRETS", SECRET),
    ]
    .map(|(k, v)| (k.to_owned(), v.to_owned()));
    let resolved = flexpool_service::config::resolve(&flexpoold::schema(), None, env).unwrap();
    let dir = std::path::Path::new(PORTFOLIO);
    let portfolio = Arc::new(flexpoold::portfolio::load(dir).unwrap().0);
    let sandbox = flexpoold::sandbox::Sandbox::new(
        flexpoold::sandbox::load(std::path::Path::new(SCENARIO)).unwrap(),
    );
    let telemetry = flexpoold::telemetry::Telemetry::for_parts(
        Arc::clone(&portfolio),
        journal.is_none().then(|| Arc::clone(&sandbox)),
    );
    let alarms = flexpoold::alarms::Alarms::open(Arc::clone(&telemetry), journal, None).unwrap();
    let (market, erasures, _) = flexpoold::market_parts(
        &resolved,
        &portfolio,
        Some(Arc::clone(&telemetry)),
        Some(Arc::clone(&alarms)),
        true,
    )
    .unwrap();
    let mut config = flexpool_service::config::ServiceConfig::from_resolved(&resolved);
    config.auth = Arc::new(flexpool_service::auth::AuthConfig {
        trusted: flexpool_service::auth::parse_networks("127.0.0.1/32").unwrap(),
        proxy_user_header: Some(http::HeaderName::from_static("x-forwarded-user")),
        ..Default::default()
    });

    let app = flexpoold::router(
        &config,
        flexpoold::Parts {
            sandbox: Some(sandbox),
            portfolio: Some(portfolio),
            telemetry: Some(telemetry),
            alarms: Some(alarms),
            market: Some(market),
            erasures: Some(erasures),
            ..Default::default()
        },
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = oneshot::channel();
    let done = tokio::spawn(serve(listener, app, Limits::default(), async {
        let _ = rx.await;
    }));
    Daemon {
        addr,
        stop: Some(tx),
        done,
    }
}

async fn send(addr: SocketAddr, method: &str, path: &str, head: &str, body: &str) -> (u16, String) {
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(
        format!(
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\n{head}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out).await;
    let text = String::from_utf8_lossy(&out).into_owned();
    let status = text
        .split(' ')
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    (status, text)
}

fn body(text: &str) -> Value {
    json_body(text)
}

async fn get(addr: SocketAddr, path: &str) -> Value {
    let (s, text) = send(addr, "GET", path, "X-Forwarded-User: mako\r\n", "").await;
    assert_eq!(s, 200, "{path}: {text}");
    body(&text)
}

async fn post_json(addr: SocketAddr, path: &str, json: &str) -> (u16, String) {
    send(
        addr,
        "POST",
        path,
        "Content-Type: application/json\r\nX-Forwarded-User: alice\r\n",
        json,
    )
    .await
}

async fn advance_to(addr: SocketAddr, to: &str) {
    let (s, text) = post_json(
        addr,
        "/api/v1/sandbox/clock/advance",
        &format!(r#"{{"to":"{to}"}}"#),
    )
    .await;
    assert_eq!(s, 200, "{text}");
}

/// Posts `event` signed with `secret`.
async fn post_event(addr: SocketAddr, event: &Value, secret: &str) -> (u16, Value) {
    let text = event.to_string();
    let ts = time::OffsetDateTime::now_utc().unix_timestamp();
    let id = format!("msg_{}", event["id"].as_str().unwrap_or("x"));
    let sig = standardwebhooks::Webhook::new(secret)
        .unwrap()
        .sign(&id, ts, text.as_bytes())
        .unwrap();
    let head = format!(
        "Content-Type: application/cloudevents+json\r\nwebhook-id: {id}\r\nwebhook-timestamp: {ts}\r\nwebhook-signature: {sig}\r\n"
    );
    let (s, out) = send(addr, "POST", "/api/v1/events", &head, &text).await;
    (s, body(&out))
}

async fn nomination(addr: SocketAddr) -> Value {
    get(addr, "/api/v1/book/day-ahead/nomination").await
}

async fn acceptance(addr: SocketAddr) -> Value {
    get(addr, "/api/v1/book/day-ahead/acceptance").await
}

/// Releases the day-ahead plan and moves past the results: the nomination exists.
async fn released(addr: SocketAddr) {
    let (s, text) = post_json(addr, "/api/v1/book/day-ahead/release", "{}").await;
    assert_eq!(s, 200, "{text}");
    advance_to(addr, IDA_OPEN).await;
}

/// The summed series of `bg` towards the trader in nomination `n`.
fn nominated(n: &Value, bg: &str) -> (Vec<i64>, Vec<i64>) {
    let quarters = usize::try_from(n["quarters"].as_u64().unwrap()).unwrap();
    let (mut sell, mut buy) = (vec![0; quarters], vec![0; quarters]);
    for p in n["pools"].as_array().unwrap() {
        if p["route"]["balance_group"] != bg {
            continue;
        }
        for (s, kw) in sell.iter_mut().zip(p["sell_kw"].as_array().unwrap()) {
            *s += kw.as_i64().unwrap();
        }
        for (b, kw) in buy.iter_mut().zip(p["buy_kw"].as_array().unwrap()) {
            *b += kw.as_i64().unwrap();
        }
    }
    (sell, buy)
}

/// An answer to nomination `n` for `bg`, as mako sends it.
fn answer(
    n: &Value,
    id: &str,
    bg: &str,
    version: u32,
    kind: &str,
    evidence: &str,
    at: &str,
) -> Value {
    let stage = match kind {
        "as4-receipt" => "delivered",
        "A17" | "A16" => "rejected",
        _ => "accepted",
    };
    let short = if bg == NORD { "NORD" } else { "SUED" };
    let mut data = json!({
        "day": n["day"],
        "balance_group": bg,
        "revision": n["revision"],
        "release_digest": n["release"]["digest"],
        "submission": {"document_id": format!("FP-20251002-{short}"), "version": version},
        "stage": stage,
        "at": at,
        "evidence": {"kind": kind, "document_id": evidence},
    });
    if bg == SUED {
        data["submission"]["submitter"] = json!(SUED_SUBMITTER);
    }
    if stage == "rejected" {
        data["reasons"] =
            json!([{"code": "A02", "text": "Zeitreihe nicht ausgeglichen: Gegenfahrplan fehlt"}]);
    }
    if stage == "accepted" {
        let (sell, buy) = nominated(n, bg);
        data["summary"] = json!([{"counterparty": TRADER, "sell_kw": sell, "buy_kw": buy}]);
    }
    json!({
        "specversion": "1.0",
        "id": id,
        "source": MAKO,
        "type": "de.mako.fahrplan.answered",
        "dataschema": SCHEMA,
        "time": at,
        "datacontenttype": "application/json",
        "dataclassification": "confidential",
        "data": data,
    })
}

/// What a step must come to.
#[derive(Debug, Clone)]
struct Expect {
    /// `accepted`, `duplicate`, `unchanged`, or the field a refusal names.
    outcome: &'static str,
    /// The Bilanzkreis's state after it.
    state: &'static str,
    /// Its answer is final.
    is_final: bool,
}

const fn expect(outcome: &'static str, state: &'static str, is_final: bool) -> Expect {
    Expect {
        outcome,
        state,
        is_final,
    }
}

/// Runs `event` and checks it against `e`; returns the step for the case file.
async fn step(addr: SocketAddr, note: &str, event: Value, bg: &str, e: Expect) -> Value {
    let (status, out) = post_event(addr, &event, SECRET).await;
    let outcome = if status == 200 {
        out["events"][0]["outcome"].as_str().unwrap().to_owned()
    } else {
        assert_eq!(status, 400, "{note}: {out}");
        let detail = out["detail"].as_str().unwrap();
        detail.split(':').next().unwrap().to_owned()
    };
    assert_eq!(outcome, e.outcome, "{note}: {out}");
    let a = acceptance(addr).await;
    let g = group(&a, bg);
    assert_eq!(g["state"], e.state, "{note}: {g}");
    assert_eq!(g["final"], e.is_final, "{note}: {g}");
    json!({
        "note": note,
        "event": event,
        "expect": {
            "status": status,
            "outcome": e.outcome,
            "balance_group": bg,
            "state": e.state,
            "final": e.is_final,
        },
    })
}

fn group<'a>(a: &'a Value, bg: &str) -> &'a Value {
    a["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["balance_group"] == bg)
        .unwrap_or_else(|| panic!("no group {bg}: {a}"))
}

/// Compares `value` with the committed file `name`, or writes it under `FLEXPOOL_BLESS=1`.
fn committed(name: &str, value: &Value) {
    let path = std::path::Path::new(CASES).join(name);
    let text = serde_json::to_string_pretty(value).unwrap() + "\n";
    if std::env::var_os("FLEXPOOL_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        return;
    }
    let on_disk = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        on_disk == text,
        "{} differs from what the daemon does now; review and run `FLEXPOOL_BLESS=1 cargo test -p flexpoold --test it fahrplan` to rewrite it",
        path.display()
    );
}

fn case(name: &str, title: &str, nomination: &str, steps: Vec<Value>) {
    committed(
        &format!("cases/{name}.json"),
        &json!({
            "case": name,
            "title": title,
            "day": DAY,
            "nomination": nomination,
            "steps": steps,
        }),
    );
}

const AT: &str = "2025-10-01T13:05:00Z";

/// 050-train-0-13/SR-003: AS4 receipts alone leave the business answer open, however many.
#[tokio::test]
async fn case_delivery_only() {
    let d = start(None).await;
    released(d.addr).await;
    let n = nomination(d.addr).await;
    committed("nomination.json", &n);
    let open = acceptance(d.addr).await;
    assert_eq!(open["handed_over"], true);
    assert_eq!(group(&open, NORD)["state"], "open");
    let mut steps = Vec::new();
    for (i, id) in ["as4-0001@tso.example", "as4-0002@tso.example"]
        .iter()
        .enumerate()
    {
        steps.push(
            step(
                d.addr,
                "an AS4 receipt: the TSO's gateway has the document",
                answer(
                    &n,
                    &format!("delivery-{}", i + 1),
                    NORD,
                    1,
                    "as4-receipt",
                    id,
                    AT,
                ),
                NORD,
                expect("accepted", "delivered", false),
            )
            .await,
        );
    }
    case(
        "delivery-only",
        "Only AS4 receipts: delivered, never accepted or rejected",
        "nomination.json",
        steps,
    );
}

/// 050-train-0-13/SR-003, SR-004: a negative acknowledgement is final for its version; a receipt
/// after it changes nothing; the answer is retried as a new version.
#[tokio::test]
async fn case_rejection() {
    let d = start(None).await;
    released(d.addr).await;
    let n = nomination(d.addr).await;
    let mut steps = Vec::new();
    steps.push(
        step(
            d.addr,
            "version 1 delivered",
            answer(
                &n,
                "rejection-1",
                NORD,
                1,
                "as4-receipt",
                "as4-0101@tso.example",
                AT,
            ),
            NORD,
            expect("accepted", "delivered", false),
        )
        .await,
    );
    let rejected = answer(
        &n,
        "rejection-2",
        NORD,
        1,
        "A17",
        "ACK-NORD-0001",
        "2025-10-01T13:07:00Z",
    );
    steps.push(
        step(
            d.addr,
            "the TSO's negative acknowledgement (A17) with its reason",
            rejected.clone(),
            NORD,
            expect("accepted", "rejected", true),
        )
        .await,
    );
    let reasons = group(&acceptance(d.addr).await, NORD)["reasons"].clone();
    assert_eq!(reasons[0]["code"], "A02", "{reasons}");
    steps.push(
        step(
            d.addr,
            "a late receipt for version 1 changes nothing",
            answer(
                &n,
                "rejection-3",
                NORD,
                1,
                "as4-receipt",
                "as4-0102@tso.example",
                AT,
            ),
            NORD,
            expect("unchanged", "rejected", true),
        )
        .await,
    );
    steps.push(
        step(
            d.addr,
            "the same rejection again (same source and id)",
            rejected,
            NORD,
            expect("duplicate", "rejected", true),
        )
        .await,
    );
    steps.push(
        step(
            d.addr,
            "a confirmation for the rejected version 1 is refused: A17 is final",
            answer(
                &n,
                "rejection-4",
                NORD,
                1,
                "A08",
                "CNF-NORD-0001",
                "2025-10-01T13:20:00Z",
            ),
            NORD,
            expect("submission.version", "rejected", true),
        )
        .await,
    );
    steps.push(
        step(
            d.addr,
            "version 2 of the same revision delivered",
            answer(
                &n,
                "rejection-5",
                NORD,
                2,
                "as4-receipt",
                "as4-0103@tso.example",
                "2025-10-01T13:25:00Z",
            ),
            NORD,
            expect("accepted", "delivered", false),
        )
        .await,
    );
    steps.push(
        step(
            d.addr,
            "version 2 confirmed as nominated (A08)",
            answer(
                &n,
                "rejection-6",
                NORD,
                2,
                "A08",
                "CNF-NORD-0002",
                "2025-10-01T13:40:00Z",
            ),
            NORD,
            expect("accepted", "accepted", true),
        )
        .await,
    );
    case(
        "rejection",
        "A negative acknowledgement rejects version 1; version 2 is accepted",
        "nomination.json",
        steps,
    );
}

/// 050-train-0-13/SR-011: an intermediate confirmation with other quantities has its own state
/// and names each quarter; the final one as nominated is accepted; a receipt after it changes
/// nothing.
#[tokio::test]
async fn case_acceptance() {
    let d = start(None).await;
    released(d.addr).await;
    let n = nomination(d.addr).await;
    let mut steps = Vec::new();
    steps.push(
        step(
            d.addr,
            "delivered, transmitted by the route's submitter",
            answer(
                &n,
                "acceptance-1",
                SUED,
                1,
                "as4-receipt",
                "as4-0201@tso.example",
                AT,
            ),
            SUED,
            expect("accepted", "delivered", false),
        )
        .await,
    );
    // The TSO confirms 100 kW less selling in the first two quarters the pool sells.
    let mut modified = answer(
        &n,
        "acceptance-2",
        SUED,
        1,
        "A07",
        "CNF-SUED-0001",
        "2025-10-01T13:30:00Z",
    );
    let sell = modified["data"]["summary"][0]["sell_kw"]
        .as_array_mut()
        .unwrap();
    let quarters: Vec<usize> = sell
        .iter()
        .enumerate()
        .filter(|(_, k)| k.as_i64().unwrap() >= 100)
        .map(|(q, _)| q)
        .take(2)
        .collect();
    assert_eq!(quarters.len(), 2, "Süd sells in two quarters");
    for q in quarters {
        sell[q] = json!(sell[q].as_i64().unwrap() - 100);
    }
    steps.push(
        step(
            d.addr,
            "an intermediate confirmation (A07) with 100 kW less in two quarters",
            modified,
            SUED,
            expect("accepted", "accepted-with-differences", false),
        )
        .await,
    );
    let diff = group(&acceptance(d.addr).await, SUED)["differences"].clone();
    assert_eq!(diff.as_array().unwrap().len(), 2, "{diff}");
    for d in diff.as_array().unwrap() {
        assert_eq!(d["direction"], "sell");
        assert_eq!(
            d["nominated_kw"].as_i64().unwrap() - d["confirmed_kw"].as_i64().unwrap(),
            100
        );
    }
    let fin = answer(
        &n,
        "acceptance-3",
        SUED,
        1,
        "A08",
        "CNF-SUED-0002",
        "2025-10-01T14:30:00Z",
    );
    steps.push(
        step(
            d.addr,
            "the final confirmation (A08) as nominated",
            fin.clone(),
            SUED,
            expect("accepted", "accepted", true),
        )
        .await,
    );
    steps.push(
        step(
            d.addr,
            "a receipt after the confirmation changes nothing",
            answer(
                &n,
                "acceptance-4",
                SUED,
                1,
                "as4-receipt",
                "as4-0202@tso.example",
                AT,
            ),
            SUED,
            expect("unchanged", "accepted", true),
        )
        .await,
    );
    let mut other = fin;
    other["id"] = json!("acceptance-5");
    other["data"]["summary"][0]["buy_kw"][0] = json!(1);
    steps.push(
        step(
            d.addr,
            "the same CNF document with other values is refused",
            other,
            SUED,
            expect("evidence.document_id", "accepted", true),
        )
        .await,
    );
    case(
        "acceptance",
        "An intermediate confirmation with differences, then the final one as nominated",
        "nomination.json",
        steps,
    );
}

/// 050-train-0-13/SR-004, SR-005, SR-010: an intraday release supersedes the nomination; the
/// old revision's answer is kept and a late one changes nothing current; the new revision needs
/// a higher version.
#[tokio::test]
async fn case_superseding_release() {
    let d = start(None).await;
    released(d.addr).await;
    let n1 = nomination(d.addr).await;
    let mut steps = Vec::new();
    steps.push(
        step(
            d.addr,
            "revision 1, version 1 delivered",
            answer(
                &n1,
                "superseding-1",
                NORD,
                1,
                "as4-receipt",
                "as4-0301@tso.example",
                AT,
            ),
            NORD,
            expect("accepted", "delivered", false),
        )
        .await,
    );
    steps.push(
        step(
            d.addr,
            "revision 1, version 1 confirmed (A08)",
            answer(
                &n1,
                "superseding-2",
                NORD,
                1,
                "A08",
                "CNF-NORD-0101",
                "2025-10-01T13:40:00Z",
            ),
            NORD,
            expect("accepted", "accepted", true),
        )
        .await,
    );
    // The trader releases IDA1; its results change the position, so the nomination too.
    let (s, text) = post_json(
        d.addr,
        "/api/v1/book/intraday/release",
        r#"{"auction":"ida1"}"#,
    )
    .await;
    assert_eq!(s, 200, "{text}");
    advance_to(d.addr, IDA_PUBLISHED).await;
    let before = acceptance(d.addr).await;
    assert_eq!(before["handed_over"], false, "{before}");
    assert_eq!(
        group(&before, NORD)["state"],
        "open",
        "SR-010: not the old answer"
    );
    assert_eq!(group(&before, NORD)["superseded"][0]["state"], "accepted");
    let n2 = nomination(d.addr).await;
    assert_ne!(n2["revision"], n1["revision"]);
    assert_eq!(
        n2["release"]["digest"], n1["release"]["digest"],
        "the day-ahead release is the same"
    );
    committed("nomination-superseding.json", &n2);
    let after = acceptance(d.addr).await;
    assert_eq!(after["handed_over"], true);
    steps.push(json!({
        "note": "flexpool released IDA1 and its results changed the position: read nomination-superseding.json (a new revision, the same release digest). Revision 1's answer is listed under superseded.",
        "nomination": "nomination-superseding.json",
        "expect": {"balance_group": NORD, "state": "open", "final": false},
    }));
    steps.push(
        step(
            d.addr,
            "a late receipt for revision 1 changes nothing current",
            answer(
                &n1,
                "superseding-3",
                NORD,
                1,
                "as4-receipt",
                "as4-0302@tso.example",
                AT,
            ),
            NORD,
            expect("unchanged", "open", false),
        )
        .await,
    );
    steps.push(
        step(
            d.addr,
            "revision 2 cannot reuse version 1",
            answer(
                &n2,
                "superseding-4",
                NORD,
                1,
                "as4-receipt",
                "as4-0303@tso.example",
                "2025-10-01T15:35:00Z",
            ),
            NORD,
            expect("submission.version", "open", false),
        )
        .await,
    );
    steps.push(
        step(
            d.addr,
            "revision 2, version 2 delivered",
            answer(
                &n2,
                "superseding-5",
                NORD,
                2,
                "as4-receipt",
                "as4-0304@tso.example",
                "2025-10-01T15:35:00Z",
            ),
            NORD,
            expect("accepted", "delivered", false),
        )
        .await,
    );
    steps.push(
        step(
            d.addr,
            "revision 2, version 2 confirmed (A08)",
            answer(
                &n2,
                "superseding-6",
                NORD,
                2,
                "A08",
                "CNF-NORD-0102",
                "2025-10-01T15:50:00Z",
            ),
            NORD,
            expect("accepted", "accepted", true),
        )
        .await,
    );
    let g = group(&acceptance(d.addr).await, NORD).clone();
    assert_eq!(g["submission"]["version"], 2);
    assert_eq!(g["superseded"][0]["revision"], n1["revision"], "{g}");
    case(
        "superseding-release",
        "An intraday release supersedes an accepted revision",
        "nomination.json",
        steps,
    );
}

/// 050-train-0-13/SR-002, SR-005, SR-007, SR-008: answers that do not fit what was handed over
/// are refused, naming the field, and change nothing.
#[tokio::test]
async fn case_refusals() {
    let d = start(None).await;
    released(d.addr).await;
    let n = nomination(d.addr).await;
    let base = |id: &str| answer(&n, id, NORD, 1, "as4-receipt", "as4-0401@tso.example", AT);
    let with = |id: &str, f: &dyn Fn(&mut Value)| {
        let mut e = base(id);
        f(&mut e["data"]);
        e
    };
    let zeros = format!("sha256:{}", "0".repeat(64));
    let cases: Vec<(&str, Value, &str)> = vec![
        (
            "a revision flexpool never handed over",
            with("refusal-1", &|a| a["revision"] = json!(zeros)),
            "revision",
        ),
        (
            "another release digest",
            with("refusal-2", &|a| {
                a["release_digest"] = json!("0".repeat(64))
            }),
            "release_digest",
        ),
        (
            "a Bilanzkreis not in the nomination",
            with("refusal-3", &|a| {
                a["balance_group"] = json!("11XFLEXPOOL-OTHR")
            }),
            "balance_group",
        ),
        (
            "a submitter the route does not name",
            with("refusal-4", &|a| {
                a["submission"]["submitter"] = json!("9900000000037")
            }),
            "submission.submitter",
        ),
        (
            "an acceptance resting on a receipt",
            with("refusal-5", &|a| a["stage"] = json!("accepted")),
            "evidence.kind",
        ),
        (
            "a rejection without a reason",
            with("refusal-6", &|a| {
                a["stage"] = json!("rejected");
                a["evidence"] = json!({"kind": "A17", "document_id": "ACK-1"});
            }),
            "reasons",
        ),
        (
            "a reason text with a control character",
            with("refusal-7", &|a| {
                a["stage"] = json!("rejected");
                a["evidence"] = json!({"kind": "A17", "document_id": "ACK-1"});
                a["reasons"] = json!([{"code": "A02", "text": "line\u{1b}[2Jforged"}]);
            }),
            "reasons",
        ),
        (
            "a field the profile does not know",
            with("refusal-8", &|a| a["accepted_by"] = json!("someone")),
            "fahrplan-acceptance@1",
        ),
        (
            "a summary of 95 quarters on a 96-quarter day",
            {
                let mut e = answer(&n, "refusal-9", NORD, 1, "A08", "CNF-1", AT);
                e["data"]["summary"][0]["sell_kw"]
                    .as_array_mut()
                    .unwrap()
                    .pop();
                e
            },
            "summary",
        ),
    ];
    let mut steps = Vec::new();
    for (note, event, field) in cases {
        steps.push(step(d.addr, note, event, NORD, expect(field, "open", false)).await);
    }
    // One document per day and Bilanzkreis: after version 1 under one id, another id is refused.
    steps.push(
        step(
            d.addr,
            "version 1 delivered",
            base("refusal-10"),
            NORD,
            expect("accepted", "delivered", false),
        )
        .await,
    );
    steps.push(
        step(
            d.addr,
            "another ESS document id for the same day and Bilanzkreis",
            with("refusal-11", &|a| {
                a["submission"]["document_id"] = json!("FP-OTHER");
                a["submission"]["version"] = json!(2);
            }),
            NORD,
            expect("submission.document_id", "delivered", false),
        )
        .await,
    );
    // SR-001: an unknown secret is refused before anything is read.
    let (s, out) = post_event(d.addr, &base("refusal-12"), OTHER_SECRET).await;
    assert_eq!(s, 401, "{out}");
    // …and so is a body with one byte inserted after it was signed.
    let event = base("refusal-13");
    let text = event.to_string();
    let ts = time::OffsetDateTime::now_utc().unix_timestamp();
    let sig = standardwebhooks::Webhook::new(SECRET)
        .unwrap()
        .sign("msg_refusal-13", ts, text.as_bytes())
        .unwrap();
    let head = format!(
        "Content-Type: application/cloudevents+json\r\nwebhook-id: msg_refusal-13\r\nwebhook-timestamp: {ts}\r\nwebhook-signature: {sig}\r\n"
    );
    let tampered = text.replacen('{', "{ ", 1);
    let (s, out) = send(d.addr, "POST", "/api/v1/events", &head, &tampered).await;
    assert_eq!(s, 401, "{out}");
    assert_eq!(group(&acceptance(d.addr).await, NORD)["state"], "delivered");
    case(
        "refusals",
        "Answers that do not fit what was handed over: refused, naming the field",
        "nomination.json",
        steps,
    );
}

/// 050-train-0-13/SR-006, SR-007: the served revision is journaled once however often it is read,
/// and a restart on the same journal restores every answer: the same state, the same answer a
/// duplicate, a contradicting one still refused.
#[tokio::test]
async fn answers_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let journal = dir.path().join("journal.jsonl");
    let mut d = start(Some(&journal)).await;
    released(d.addr).await;
    let n = nomination(d.addr).await;
    for _ in 0..9 {
        nomination(d.addr).await;
    }
    let accepted = answer(&n, "restart-1", NORD, 1, "A08", "CNF-NORD-9", AT);
    let (s, out) = post_event(d.addr, &accepted, SECRET).await;
    assert_eq!(s, 200, "{out}");
    let before = acceptance(d.addr).await;
    let text = std::fs::read_to_string(&journal).unwrap();
    assert_eq!(
        text.matches(r#""kind":"nominated""#).count(),
        1,
        "one record per revision"
    );
    assert_eq!(text.matches(r#""kind":"answered""#).count(), 1);
    d.stop.take().unwrap().send(()).unwrap();
    d.done.await.unwrap();

    let d = start(Some(&journal)).await;
    advance_to(d.addr, IDA_OPEN).await;
    assert_eq!(
        acceptance(d.addr).await,
        before,
        "the same acceptance after the restart"
    );
    let (s, out) = post_event(d.addr, &accepted, SECRET).await;
    assert_eq!(s, 200);
    assert_eq!(out["events"][0]["outcome"], "duplicate", "{out}");
    let rejected = answer(&n, "restart-2", NORD, 1, "A17", "ACK-NORD-9", AT);
    let (s, out) = post_event(d.addr, &rejected, SECRET).await;
    assert_eq!(s, 400, "A08 is still final: {out}");
    let mut stranger = answer(&n, "restart-3", NORD, 2, "A08", "CNF-NORD-10", AT);
    stranger["data"]["revision"] = json!(format!("sha256:{}", "0".repeat(64)));
    let (s, out) = post_event(d.addr, &stranger, SECRET).await;
    assert_eq!(s, 400, "a revision never handed over: {out}");
    let text = std::fs::read_to_string(&journal).unwrap();
    assert_eq!(
        text.matches(r#""kind":"answered""#).count(),
        1,
        "a refused answer is not journaled"
    );
}

/// The draft profile's example in `examples/fahrplan-acceptance/` is an answer flexpool reads.
#[test]
fn the_schema_example_is_an_answer() {
    let text = std::fs::read_to_string(
        std::path::Path::new(CASES).join("fahrplan-acceptance@1.example.json"),
    )
    .unwrap();
    let value: Value = serde_json::from_str(&text).unwrap();
    flexpoold::fahrplan::Answer::read(value).unwrap();
}
