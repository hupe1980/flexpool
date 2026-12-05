//! flexrtd end to end: the core configured as the daemon configures it, plans signed as flexpoold
//! signs them, seconds stepped as the clock steps them; a group of one on factlog's in-process
//! network, and the group of three in the drill.

use std::path::{Path, PathBuf};
use std::sync::{Arc, MutexGuard, PoisonError};
use std::time::Duration;

use factlog::raft::LocalNetwork;
use factlog::{Signature, SigningKey};
use flexpool_rt::{
    BatteryPlan, GroupDef, GroupPlan, Mode, PLAN_CONTEXT, Plan, Quarter, REPORT_CONTEXT, Refusal,
    Report, from_hex, to_hex,
};
use flexpool_service::config::{self, Resolved};
use flexrtd::cluster::Cluster;
use flexrtd::core::{Core, Offer};
use flexrtd::node::Node;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

const PLANNING_SECRET: [u8; 32] = [7; 32];
const CORE_SECRET: [u8; 32] = [9; 32];
const DAY: &str = "2025-10-02";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn at(s: &str) -> OffsetDateTime {
    OffsetDateTime::parse(s, &Rfc3339).expect("an instant")
}

fn config_file(dir: &Path, start: &str, extra: &str) -> PathBuf {
    let planning = SigningKey::from_bytes(&PLANNING_SECRET);
    let text = format!(
        r#"[core]
id = "test-core"
signing_key = "{core}"

[planning]
public_key = "{public}"

[portfolio]
dir = "{portfolio}"

[sandbox]
scenario = "{scenario}"
start = "{start}"

[journal]
dir = "{journal}"

[archive]
dir = "{archive}"
{extra}
"#,
        core = to_hex(&CORE_SECRET),
        public = planning.public_key(),
        portfolio = repo().join("examples/portfolios/demo").display(),
        scenario = repo().join("examples/scenarios/demo.toml").display(),
        journal = dir.join("journal").display(),
        archive = dir.join("archive").display(),
    );
    let path = dir.join("flexrtd.toml");
    std::fs::write(&path, text).expect("written");
    path
}

fn resolved(path: &Path) -> Resolved {
    config::resolve(&flexrtd::schema(), Some(path), Vec::new()).expect("resolves")
}

/// A core as a group of one, on factlog's in-process network.
struct Solo {
    node: Arc<Node>,
    _net: LocalNetwork,
}

impl Solo {
    fn core(&self) -> MutexGuard<'_, Core> {
        self.node
            .core()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    async fn offer(&self, p: &Plan) -> Result<Offer, Refusal> {
        let (body, sig) = signed(p);
        self.offer_raw(&body, Some(&sig)).await
    }

    async fn offer_raw(&self, body: &[u8], sig: Option<&str>) -> Result<Offer, Refusal> {
        let r = self.core().offer(body, sig);
        self.node.settle().await;
        r
    }

    async fn run_to(&self, t: i64) {
        self.node.step_to(t).await;
    }

    fn status(&self) -> flexrtd::core::Status {
        self.core().status()
    }

    fn facts(&self, kind: &str) -> Result<Vec<serde_json::Value>, String> {
        self.core().facts(kind)
    }
}

async fn open(dir: &Path, start: &str) -> Solo {
    let r = resolved(&config_file(dir, start, ""));
    let cc = flexrtd::core_config(&r, dir).expect("a core configuration");
    let net = LocalNetwork::new();
    let cluster = Cluster {
        node: 1,
        voters: vec![(1, "1".into())],
        listen: "127.0.0.1:0".parse().expect("addr"),
    };
    let node = Node::open(cc, cluster, net.transport(1))
        .await
        .expect("the node opens");
    net.add(node.journal());
    node.journal()
        .wait_for_leader(Duration::from_secs(10))
        .await
        .expect("a group of one leads itself");
    // Coming to lead journals the takeover, which returns once everything before it is applied.
    node.observe();
    node.settle().await;
    Solo { node, _net: net }
}

fn groups() -> Vec<GroupDef> {
    let (p, _) = flexpool_files::load_portfolio(&repo().join("examples/portfolios/demo"))
        .expect("portfolio");
    flexrtd::groups(&p)
}

/// The whole day for every aFRR group: `kw` each way, operating points 0.
fn plan(issued_at: &str, kw: i64) -> Plan {
    let from = at(&format!("{DAY}T00:00:00+02:00"));
    let until = at("2025-10-03T00:00:00+02:00");
    let groups = groups()
        .into_iter()
        .map(|g| GroupPlan {
            id: g.id.clone(),
            batteries: g
                .batteries
                .iter()
                .map(|b| BatteryPlan {
                    id: b.id.clone(),
                    rated_kw: b.rated_kw,
                })
                .collect(),
            quarters: (0..96)
                .map(|i| Quarter {
                    start: from + time::Duration::minutes(15 * i),
                    afrr_pos_kw: kw,
                    afrr_neg_kw: kw,
                    operating_kw: vec![0; g.batteries.len()],
                })
                .collect(),
        })
        .collect();
    Plan {
        day: DAY.into(),
        issued_at: at(issued_at),
        valid_from: from,
        valid_until: until,
        journal_head: "sha256:test".into(),
        groups,
    }
}

fn signed(p: &Plan) -> (Vec<u8>, String) {
    let body = serde_json::to_vec(p).expect("json");
    let sig = SigningKey::from_bytes(&PLANNING_SECRET)
        .sign(PLAN_CONTEXT, &body)
        .to_string();
    (body, sig)
}

fn group<'a>(s: &'a flexrtd::core::Status, id: &str) -> &'a flexrtd::core::GroupStatus {
    s.groups.iter().find(|g| g.id == id).expect("the group")
}

fn t(s: &str) -> i64 {
    at(s).unix_timestamp()
}

#[tokio::test(flavor = "multi_thread")]
async fn planning_outage_keeps_every_second_on_the_held_plan() {
    // 033-afrr-loop/SR-004: the core delivers from its held plan whatever the planning plane does.
    let dir = tempfile::tempdir().expect("tmp");
    let core = open(dir.path(), "2025-10-02T10:00:00+02:00").await;
    assert_eq!(
        core.offer(&plan("2025-10-01T12:00:00+02:00", 5_000)).await,
        Ok(Offer::Accepted)
    );
    core.core().unreachable("connection refused");
    core.run_to(t("2025-10-02T10:30:00+02:00")).await;
    let s = core.status();
    let g = group(&s, "nord-rg1");
    assert_eq!(g.mode, Mode::Following);
    assert!(s.planning_trouble.is_some(), "the outage is shown");
    let last = g.last.as_ref().expect("a row");
    assert_eq!(last.afrr_pos_kw, 5_000);
    // SC-002: the tolerance still holds.
    let q = g.quarter.as_ref().expect("a quarter judged");
    assert!(q.passed, "{q:?}");
    // Every second of the half hour is in the archive.
    let csv = std::fs::read_to_string(dir.path().join(format!("archive/{DAY}/nord-rg1.csv")))
        .expect("the archive");
    assert_eq!(csv.lines().count(), 1 + 1_801);
    // 035-afrr-energy: the quarter's aFRR energy is the archive's seconds summed, to the Wh.
    let start = q.start;
    let (mut asked, mut delivered) = ([0_i64; 2], [0_i64; 2]);
    let add = |sum: &mut [i64; 2], kw: i64| sum[usize::from(kw < 0)] += kw.abs();
    for line in csv.lines().skip(1) {
        let f: Vec<&str> = line.split(',').collect();
        let at = time::OffsetDateTime::parse(f[0], &Rfc3339)
            .expect("a time")
            .unix_timestamp();
        if !(start..start + 900).contains(&at) || f[9] != "ON" {
            continue;
        }
        let kw = |mw: &str| (mw.parse::<f64>().expect("MW") * 1000.0).round() as i64;
        add(&mut asked, kw(f[3]));
        add(&mut delivered, kw(f[8]));
    }
    let wh = |kws: i64| u64::try_from((kws * 1000 + 1800) / 3600).expect("positive");
    assert_eq!(
        (q.requested_pos_wh, q.requested_neg_wh),
        (wh(asked[0]), wh(asked[1])),
        "{q:?}"
    );
    assert_eq!(
        (q.delivered_pos_wh, q.delivered_neg_wh),
        (wh(delivered[0]), wh(delivered[1])),
        "{q:?}"
    );
    assert!(q.accepted_pos_wh <= q.delivered_pos_wh && q.accepted_neg_wh <= q.delivered_neg_wh);
    assert!(
        q.requested_pos_wh + q.requested_neg_wh > 0,
        "the trace asks for aFRR: {q:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tso_gap_ramps_to_zero_and_is_journaled() {
    // 033-afrr-loop/SR-003: past 30 s without the TSO's setpoint, the reserve ramps to 0.
    let dir = tempfile::tempdir().expect("tmp");
    let core = open(dir.path(), "2025-10-02T20:05:00+02:00").await;
    core.offer(&plan("2025-10-01T12:00:00+02:00", 6_000))
        .await
        .expect("accepted");
    core.run_to(t("2025-10-02T20:10:29+02:00")).await;
    assert_eq!(group(&core.status(), "nord-rg1").mode, Mode::Following);
    core.run_to(t("2025-10-02T20:10:44+02:00")).await;
    let s = core.status();
    let g = group(&s, "nord-rg1");
    assert_eq!(g.mode, Mode::SetpointLost);
    // award / 300 s per second: 6 MW falls by at most 20 kW a second.
    let steps: Vec<i64> = g
        .recent
        .iter()
        .rev()
        .take(10)
        .map(|r| r.setpoint_kw)
        .collect();
    for w in steps.windows(2) {
        assert!(
            (w[0] - w[1]).abs() <= 20 + 1,
            "a ramp, not a jump: {steps:?}"
        );
    }
    core.run_to(t("2025-10-02T20:10:50+02:00")).await;
    assert_eq!(group(&core.status(), "nord-rg1").mode, Mode::Following);
    assert_eq!(core.facts("setpoint-lost").expect("journal").len(), 1);
    assert_eq!(core.facts("setpoint-back").expect("journal").len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_manual_setpoint_needs_a_reason_and_a_lost_setpoint() {
    // 033-afrr-loop/SR-002, SR-003.
    let dir = tempfile::tempdir().expect("tmp");
    let core = open(dir.path(), "2025-10-02T20:09:00+02:00").await;
    core.offer(&plan("2025-10-01T12:00:00+02:00", 6_000))
        .await
        .expect("accepted");
    core.run_to(t("2025-10-02T20:09:30+02:00")).await;
    assert!(
        core.node
            .set_manual("nord-rg1", 2.0, "op", "")
            .await
            .is_err(),
        "a reason is required"
    );
    assert!(
        core.node
            .set_manual("nord-rg1", 2.0, "op", "TSO call 20:09")
            .await
            .is_err(),
        "refused while following the TSO"
    );
    core.run_to(t("2025-10-02T20:10:35+02:00")).await;
    assert!(
        core.node
            .set_manual("nord-rg1", 6.001, "op", "TSO call")
            .await
            .is_err_and(|e| e.to_string().contains("+6 MW")),
        "bounded by the award"
    );
    core.node
        .set_manual("nord-rg1", 2.0, "op", "TSO call 20:10, Herr M.")
        .await
        .expect("set");
    let next = core.core().now() + 1;
    core.run_to(next).await;
    assert_eq!(group(&core.status(), "nord-rg1").mode, Mode::Manual);
    let set = core.facts("manual-set").expect("journal");
    assert_eq!(set.len(), 1);
    assert_eq!(set[0]["by"], "op");
    // The TSO comes back: the manual setpoint ends by itself.
    core.run_to(t("2025-10-02T20:10:50+02:00")).await;
    assert_eq!(group(&core.status(), "nord-rg1").mode, Mode::Following);
    assert_eq!(core.facts("manual-ended").expect("journal").len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn plans_are_refused_for_signature_rollback_and_limits() {
    // 033-afrr-loop/SR-001.
    let dir = tempfile::tempdir().expect("tmp");
    let core = open(dir.path(), "2025-10-02T10:00:00+02:00").await;
    let good = plan("2025-10-01T12:00:00+02:00", 5_000);
    let (body, sig) = signed(&good);
    // Another key.
    let other = SigningKey::from_bytes(&[1; 32])
        .sign(PLAN_CONTEXT, &body)
        .to_string();
    assert_eq!(
        core.offer_raw(&body, Some(&other)).await,
        Err(Refusal::BadSignature)
    );
    // The planner's key, but not a plan's signature: a report's, or one under no context.
    let planner = SigningKey::from_bytes(&PLANNING_SECRET);
    let as_report = planner.sign(REPORT_CONTEXT, &body).to_string();
    assert_eq!(
        core.offer_raw(&body, Some(&as_report)).await,
        Err(Refusal::BadSignature)
    );
    let bare = planner.sign("", &body).to_string();
    assert_eq!(
        core.offer_raw(&body, Some(&bare)).await,
        Err(Refusal::BadSignature)
    );
    assert_eq!(
        core.offer_raw(&body, None).await,
        Err(Refusal::BadSignature)
    );
    // A changed byte.
    let mut tampered = body.clone();
    let i = tampered.len() - 3;
    tampered[i] ^= 1;
    assert_eq!(
        core.offer_raw(&tampered, Some(&sig)).await,
        Err(Refusal::BadSignature)
    );
    assert_eq!(core.offer_raw(&body, Some(&sig)).await, Ok(Offer::Accepted));
    assert_eq!(core.offer_raw(&body, Some(&sig)).await, Ok(Offer::Same));
    // Older than the held plan.
    let older = plan("2025-10-01T11:00:00+02:00", 4_000);
    assert_eq!(core.offer(&older).await, Err(Refusal::Rollback));
    // A battery the core does not know, or beyond its rating.
    let mut unknown = plan("2025-10-01T13:00:00+02:00", 5_000);
    unknown.groups[0].batteries[0].id = "bess-elsewhere".into();
    assert!(matches!(
        core.offer(&unknown).await,
        Err(Refusal::UnknownBattery(_))
    ));
    let mut beyond = plan("2025-10-01T13:00:00+02:00", 5_000);
    beyond.groups[0].batteries[0].rated_kw += 1;
    assert!(matches!(
        core.offer(&beyond).await,
        Err(Refusal::BeyondLimits(_))
    ));
    let huge = plan("2025-10-01T13:00:00+02:00", 10_000_000);
    assert!(matches!(
        core.offer(&huge).await,
        Err(Refusal::BeyondLimits(_))
    ));
    // The held plan stays; each refusal journaled once.
    assert_eq!(
        core.core().held(DAY).map(|p| p.issued_at),
        Some(good.issued_at)
    );
    let refused = core.facts("plan-refused").expect("journal");
    assert!(refused.len() >= 5, "{refused:?}");
    // The fetch loop offers the same refused plan every ten seconds: journaled once.
    let again = core.facts("plan-refused").expect("journal").len();
    let _ = core.offer(&huge).await;
    assert_eq!(core.facts("plan-refused").expect("journal").len(), again);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restarted_core_resumes_from_its_own_journal() {
    // 033-afrr-loop/SR-004: the plans held survive a restart without the planning plane.
    let dir = tempfile::tempdir().expect("tmp");
    let p = plan("2025-10-01T12:00:00+02:00", 5_000);
    {
        let core = open(dir.path(), "2025-10-02T10:00:00+02:00").await;
        core.offer(&p).await.expect("accepted");
        core.run_to(t("2025-10-02T10:00:10+02:00")).await;
        core.node.shutdown().await;
    }
    let core = open(dir.path(), "2025-10-02T10:05:00+02:00").await;
    assert_eq!(core.core().held(DAY), Some(&p));
    core.run_to(t("2025-10-02T10:05:05+02:00")).await;
    assert_eq!(group(&core.status(), "nord-rg1").mode, Mode::Following);
    // A rollback stays refused after the restart.
    assert_eq!(
        core.offer(&plan("2025-10-01T11:00:00+02:00", 4_000)).await,
        Err(Refusal::Rollback)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_closed_day_is_fingerprinted_in_the_journal() {
    // 033-afrr-loop/SR-007.
    let dir = tempfile::tempdir().expect("tmp");
    let core = open(dir.path(), "2025-10-02T23:59:00+02:00").await;
    core.offer(&plan("2025-10-01T12:00:00+02:00", 5_000))
        .await
        .expect("accepted");
    core.run_to(t("2025-10-03T00:00:05+02:00")).await;
    let closed = core.facts("archive-closed").expect("journal");
    assert!(!closed.is_empty(), "the day closed");
    let c = &closed[0];
    let file = dir
        .path()
        .join("archive")
        .join(c["file"].as_str().expect("file"));
    assert_eq!(
        flexrtd::archive::sha256_file(&file).expect("read"),
        c["sha256"].as_str().expect("digest")
    );
    // A changed byte no longer matches.
    let mut bytes = std::fs::read(&file).expect("read");
    let last = bytes.len() - 2;
    bytes[last] = if bytes[last] == b'0' { b'1' } else { b'0' };
    std::fs::write(&file, bytes).expect("write");
    assert_ne!(
        flexrtd::archive::sha256_file(&file).expect("read"),
        c["sha256"].as_str().expect("digest")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn reports_are_signed_ordered_and_name_no_asset() {
    // 033-afrr-loop/SR-006, SR-008.
    let dir = tempfile::tempdir().expect("tmp");
    let core = open(dir.path(), "2025-10-02T10:00:00+02:00").await;
    core.offer(&plan("2025-10-01T12:00:00+02:00", 5_000))
        .await
        .expect("accepted");
    core.run_to(t("2025-10-02T10:00:20+02:00")).await;
    let (body, sig) = core.core().report(1_000);
    let key = SigningKey::from_bytes(&CORE_SECRET).public_key();
    let sig: Signature = sig.parse().expect("hex");
    key.verify(REPORT_CONTEXT, &body, &sig)
        .expect("the report verifies");
    assert!(
        key.verify(PLAN_CONTEXT, &body, &sig).is_err(),
        "never as a plan"
    );
    let report: Report = serde_json::from_slice(&body).expect("a report");
    assert!(report.groups.iter().any(|g| g.seconds.len() == 21));
    let (next, _) = core.core().report(500);
    let next: Report = serde_json::from_slice(&next).expect("a report");
    assert!(next.seq > report.seq, "the sequence only grows");

    let page = flexrtd::status::page(&core.status(), flexrtd::status::Lang::En, None);
    let text = String::from_utf8_lossy(&body);
    for g in groups() {
        let csv = std::fs::read_to_string(dir.path().join(format!("archive/{DAY}/{}.csv", g.id)))
            .expect("the archive");
        let header = csv.lines().next().unwrap_or_default();
        for b in &g.batteries {
            for (what, s) in [
                ("report", text.as_ref()),
                ("page", &page),
                ("archive", &csv),
            ] {
                assert!(!s.contains(&b.id), "{what} names {}", b.id);
            }
        }
        for u in g.units() {
            assert!(
                header.contains(&format!(",{u}_mw")),
                "the archive is per unit: {header}"
            );
        }
    }
}

#[test]
fn flexrtd_refuses_to_run_outside_the_sandbox() {
    // 033-afrr-loop/SR-005.
    let dir = tempfile::tempdir().expect("tmp");
    let path = config_file(dir.path(), "2025-10-02T10:00:00+02:00", "");
    let text = std::fs::read_to_string(&path).expect("read");
    let text = text.replace(
        &format!(
            "scenario = \"{}\"",
            repo().join("examples/scenarios/demo.toml").display()
        ),
        "scenario = \"\"",
    );
    std::fs::write(&path, text).expect("write");
    let problems = flexrtd::cross_check(&resolved(&path));
    assert!(
        problems
            .iter()
            .any(|p| p.to_string().contains("runs only in the sandbox")),
        "{problems:?}"
    );
}

#[test]
fn a_planning_url_crossing_a_zone_in_plain_http_is_refused() {
    let dir = tempfile::tempdir().expect("tmp");
    let path = config_file(dir.path(), "2025-10-02T10:00:00+02:00", "");
    let text = std::fs::read_to_string(&path).expect("read").replace(
        "[planning]\n",
        "[planning]\nurl = \"http://flexpoold.example:8380\"\n",
    );
    std::fs::write(&path, text).expect("write");
    let problems = flexrtd::cross_check(&resolved(&path));
    assert!(
        problems
            .iter()
            .any(|p| p.to_string().contains("planning.url")),
        "{problems:?}"
    );
}

#[test]
fn keygen_makes_a_working_pair() {
    let (secret, public) = flexrtd::keygen().expect("randomness");
    let key = SigningKey::from_bytes(&from_hex::<32>(&secret).expect("hex"));
    assert_eq!(key.public_key().to_string(), public);
}

#[test]
fn pair_writes_both_ends_matched_and_private() {
    let dir = tempfile::tempdir().expect("tmp");
    let out = dir.path().join("demo");
    assert_eq!(
        flexrtd::commands::pair(&out),
        std::process::ExitCode::SUCCESS
    );
    let read = |name: &str| -> toml::Table {
        let path = out.join(name);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).expect("file").permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "{name} is private");
        }
        std::fs::read_to_string(path)
            .expect("file")
            .parse()
            .expect("toml")
    };
    let value = |t: &toml::Table, section: &str, key: &str| -> String {
        t[section][key].as_str().expect("text").to_owned()
    };
    let planner = read("flexpoold.toml");
    let core = read("flexrtd.toml");
    let public = |secret: &str| {
        SigningKey::from_bytes(&from_hex::<32>(secret).expect("hex"))
            .public_key()
            .to_string()
    };
    assert_eq!(
        public(&value(&planner, "rt", "signing_key")),
        value(&core, "planning", "public_key")
    );
    assert_eq!(
        public(&value(&core, "core", "signing_key")),
        value(&planner, "rt", "core_public_key")
    );
    // The core reads its file as its configuration, everything else from defaults.
    let resolved = flexpool_service::config::resolve(
        &flexrtd::schema(),
        Some(&out.join("flexrtd.toml")),
        std::iter::empty(),
    )
    .expect("resolves");
    assert_eq!(
        resolved.secret("core.signing_key").expose(),
        &value(&core, "core", "signing_key")
    );
    // A second run keeps the pair: it never re-keys a running conduit.
    let before = std::fs::read(out.join("flexrtd.toml")).expect("file");
    assert_eq!(
        flexrtd::commands::pair(&out),
        std::process::ExitCode::SUCCESS
    );
    assert_eq!(
        std::fs::read(out.join("flexrtd.toml")).expect("file"),
        before
    );
}

/// The core's listener behind the service shell, one bearer token, no trusted peer.
async fn listen(node: Arc<Node>) -> std::net::SocketAddr {
    use flexpool_service::auth::AuthConfig;
    use sha2::Digest as _;
    let auth = AuthConfig {
        token_hashes: vec![sha2::Sha256::digest(b"op-token").into()],
        ..AuthConfig::default()
    };
    let limits = flexpool_service::http::Limits::default();
    let app = flexpool_service::http::harden(
        flexrtd::http::routes(node),
        limits,
        "https://example.invalid",
        std::sync::Arc::new(auth),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(flexpool_service::http::serve(
        listener,
        app,
        limits,
        std::future::pending(),
    ));
    addr
}

async fn post(
    addr: std::net::SocketAddr,
    path: &str,
    token: Option<&str>,
    body: &str,
) -> (u16, String) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let mut s = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let auth = token
        .map(|t| format!("Authorization: Bearer {t}\r\n"))
        .unwrap_or_default();
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\n{auth}Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    s.write_all(head.as_bytes()).await.expect("write");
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

async fn get(addr: std::net::SocketAddr, path: &str, token: Option<&str>) -> (u16, String) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let mut s = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let auth = token
        .map(|t| format!("Authorization: Bearer {t}\r\n"))
        .unwrap_or_default();
    let head = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n{auth}\r\n");
    s.write_all(head.as_bytes()).await.expect("write");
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

#[tokio::test(flavor = "multi_thread")]
async fn a_manual_setpoint_needs_a_person_with_a_token_and_a_reason() {
    // 033-afrr-loop/SR-002: no anonymous caller, no reasonless setpoint, and no MCP endpoint.
    let dir = tempfile::tempdir().expect("tmp");
    let core = open(dir.path(), "2025-10-02T20:10:00+02:00").await;
    core.offer(&plan("2025-10-01T12:00:00+02:00", 6_000))
        .await
        .expect("accepted");
    core.run_to(t("2025-10-02T20:10:40+02:00")).await;
    let addr = listen(Arc::clone(&core.node)).await;
    let ok = r#"{"group":"nord-rg1","mw":1.5,"reason":"TSO call 20:10"}"#;
    assert_eq!(post(addr, "/manual", None, ok).await.0, 401);
    assert_eq!(post(addr, "/manual", Some("wrong"), ok).await.0, 401);
    let (status, _) = post(
        addr,
        "/manual",
        Some("op-token"),
        r#"{"group":"nord-rg1","mw":1.5,"reason":"  "}"#,
    )
    .await;
    assert_eq!(status, 400);
    // Nothing changed: the group still ramps on its lost setpoint, no manual one is set.
    let (_, text) = get(addr, "/status.json", Some("op-token")).await;
    let status: serde_json::Value =
        serde_json::from_str(text.split_once("\r\n\r\n").expect("a body").1).expect("json");
    let g = &status["groups"][0];
    assert_eq!(g["mode"], "setpoint-lost", "{g}");
    assert!(g["manual"].is_null(), "{g}");
    assert_eq!(post(addr, "/manual", Some("op-token"), ok).await.0, 204);
    assert_eq!(post(addr, "/mcp", Some("op-token"), "{}").await.0, 404);
    assert_eq!(
        post(
            addr,
            "/manual/end",
            Some("op-token"),
            r#"{"group":"nord-rg1"}"#
        )
        .await
        .0,
        204
    );
}

/// The example configuration names every key with its default; what it leaves empty is exactly
/// what a deployment must fill in.
#[test]
fn the_example_configuration_is_complete() {
    let path = repo().join("flexrtd.example.toml");
    let r = config::resolve(&flexrtd::schema(), Some(&path), Vec::new()).expect("resolves");
    for setting in flexrtd::schema() {
        let e = r
            .entries()
            .find(|e| e.key == setting.key)
            .expect("an entry");
        assert!(
            matches!(e.source, config::Source::File(_)),
            "{} is missing",
            setting.key
        );
        if !setting.secret {
            assert_eq!(
                Some(r.text(setting.key).as_str()),
                setting.default,
                "{} differs from its default",
                setting.key
            );
        }
    }
    let mut missing: Vec<String> = flexrtd::cross_check(&r)
        .iter()
        .map(|p| p.key.clone())
        .collect();
    missing.sort();
    assert_eq!(
        missing,
        [
            "core.signing_key",
            "planning.public_key",
            "portfolio.dir",
            "sandbox.scenario"
        ]
    );
}

async fn raw(addr: std::net::SocketAddr, request: &str) -> (u16, String) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let mut s = tokio::net::TcpStream::connect(addr).await.expect("connect");
    s.write_all(request.as_bytes()).await.expect("write");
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

fn form(path: &str, extra: &str, body: &str) -> String {
    format!(
        "POST {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nAuthorization: Bearer op-token\r\nContent-Type: application/x-www-form-urlencoded\r\n{extra}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

fn header<'a>(response: &'a str, name: &str) -> Option<&'a str> {
    let head = response.split_once("\r\n\r\n").map_or(response, |(h, _)| h);
    head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn the_manual_setpoint_has_its_own_page_that_keeps_what_was_typed() {
    // The status page refreshes every five seconds; the form must not lose a half-typed
    // instruction while the TSO is on the phone, and a refusal must give it back.
    let dir = tempfile::tempdir().expect("tmp");
    let core = open(dir.path(), "2025-10-02T20:10:00+02:00").await;
    core.offer(&plan("2025-10-01T12:00:00+02:00", 6_000))
        .await
        .expect("accepted");
    core.run_to(t("2025-10-02T20:10:40+02:00")).await;
    let addr = listen(Arc::clone(&core.node)).await;

    let (status, page) = get(addr, "/?lang=de", Some("op-token")).await;
    assert_eq!(status, 200);
    assert!(page.contains(r#"content="5;url=/?lang=de""#), "{page}");
    assert!(
        page.contains(r#"href="/manual?group=nord-rg1&amp;lang=de""#),
        "{page}"
    );
    assert!(
        !page.contains(r#"name="reason""#),
        "no form on a refreshing page"
    );

    let (status, page) = get(addr, "/manual?group=nord-rg1&lang=de", Some("op-token")).await;
    assert_eq!(status, 200);
    assert!(!page.contains("http-equiv=\"refresh\""), "{page}");
    assert!(page.contains(r#"name="reason""#), "{page}");
    assert!(
        page.contains("−6,000 … +6,000 MW"),
        "the reserve held now: {page}"
    );

    // Beyond the award: refused, and back on the form with both values and the reason why.
    let (status, response) = raw(
        addr,
        &form(
            "/manual?lang=de",
            "",
            "group=nord-rg1&mw=7%2C5&reason=%C3%9CNB+telefonisch%2C+20%3A11",
        ),
    )
    .await;
    assert_eq!(status, 303, "{response}");
    let back = header(&response, "location").expect("a redirect");
    assert!(
        back.starts_with("/manual?group=nord-rg1&lang=de&mw=7%2C5"),
        "{back}"
    );
    let (_, page) = get(addr, back, Some("op-token")).await;
    assert!(page.contains(r#"value="7,5""#), "{page}");
    assert!(page.contains(r#"value="ÜNB telefonisch, 20:11""#), "{page}");
    assert!(
        page.contains("Abgelehnt:</strong> Mehr als die jetzt gehaltene Reserve: höchstens −6,000 … +6,000 MW."),
        "the refusal in the page's language, with the bound: {page}"
    );
    // A code the core never sends is not echoed back.
    let (_, page) = get(
        addr,
        "/manual?group=nord-rg1&lang=en&error=%3Cb%3Eforged%3C%2Fb%3E",
        Some("op-token"),
    )
    .await;
    assert!(!page.contains("forged"), "{page}");
    assert!(page.contains("Refused:</strong> Refused."), "{page}");

    // An unknown group goes back to the status page rather than to an empty form.
    let (status, _) = get(addr, "/manual?group=nope", Some("op-token")).await;
    assert_eq!(status, 303);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_core_pages_cannot_be_framed_or_posted_to_from_another_site() {
    // 033-afrr-loop/SR-009: a click inside a frame on another site, or a form there, must not
    // become a manual setpoint, even for an operator who is signed in.
    let dir = tempfile::tempdir().expect("tmp");
    let core = open(dir.path(), "2025-10-02T20:10:00+02:00").await;
    core.offer(&plan("2025-10-01T12:00:00+02:00", 6_000))
        .await
        .expect("accepted");
    core.run_to(t("2025-10-02T20:10:40+02:00")).await;
    let addr = listen(Arc::clone(&core.node)).await;

    for path in ["/", "/manual?group=nord-rg1", "/status.json"] {
        let (status, response) = get(addr, path, Some("op-token")).await;
        assert_eq!(status, 200, "{path}");
        let csp = header(&response, "content-security-policy").expect("a CSP");
        assert!(csp.contains("frame-ancestors 'none'"), "{path}: {csp}");
        assert!(csp.contains("form-action 'self'"), "{path}: {csp}");
        assert!(csp.contains("default-src 'none'"), "{path}: {csp}");
        assert_eq!(header(&response, "x-frame-options"), Some("DENY"), "{path}");
        assert_eq!(
            header(&response, "x-content-type-options"),
            Some("nosniff"),
            "{path}"
        );
    }

    let body = "group=nord-rg1&mw=1&reason=from+elsewhere";
    let (status, _) = raw(
        addr,
        &form("/manual", "Sec-Fetch-Site: cross-site\r\n", body),
    )
    .await;
    assert_eq!(status, 400, "a cross-site form post is refused");
    let (status, _) = raw(
        addr,
        &form("/manual", "Origin: https://evil.example\r\n", body),
    )
    .await;
    assert_eq!(status, 400, "a foreign origin is refused");

    let (_, text) = get(addr, "/status.json", Some("op-token")).await;
    let status: serde_json::Value =
        serde_json::from_str(text.split_once("\r\n\r\n").expect("a body").1).expect("json");
    assert!(status["groups"][0]["manual"].is_null(), "nothing was set");
}

// ── 034-rt-failover: the group ──────────────────────────────────────────────────────────────────

fn lock_core(node: &Node) -> MutexGuard<'_, Core> {
    node.core().lock().unwrap_or_else(PoisonError::into_inner)
}

/// Three nodes on factlog's in-process network, each with its own directory.
async fn group_of_three(dir: &Path, start: &str) -> (LocalNetwork, Vec<Arc<Node>>) {
    let net = LocalNetwork::new();
    let voters: Vec<(u64, String)> = (1..=3).map(|id| (id, id.to_string())).collect();
    let mut nodes = Vec::new();
    for id in 1..=3u64 {
        nodes.push(member(&net, dir, id, &voters, start).await);
    }
    (net, nodes)
}

/// Node `id` of a group with `voters`, in `dir/id`, reachable on `net`.
async fn member(
    net: &LocalNetwork,
    dir: &Path,
    id: u64,
    voters: &[(u64, String)],
    start: &str,
) -> Arc<Node> {
    let own = dir.join(id.to_string());
    std::fs::create_dir_all(&own).expect("dir");
    let r = resolved(&config_file(&own, start, ""));
    let cc = flexrtd::core_config(&r, &own).expect("a core configuration");
    let cluster = Cluster {
        node: id,
        voters: voters.to_vec(),
        listen: "127.0.0.1:0".parse().expect("addr"),
    };
    let node = Node::open(cc, cluster, net.transport(id))
        .await
        .expect("the node opens");
    net.add(node.journal());
    node
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dead_voter_is_replaced_by_editing_the_peers() {
    // 034-rt-failover/FR-009: node 3's machine dies; a person names node 4 instead on every node
    // and restarts the survivors one by one. The leader changes the voters, node 4 catches up
    // and holds the plan, and every page says so until the group matches.
    let dir = tempfile::tempdir().expect("tmp");
    let start = "2025-10-02T20:09:00+02:00";
    let (net, mut nodes) = group_of_three(dir.path(), start).await;
    let leader = leader_of(&nodes, Duration::from_secs(10))
        .await
        .expect("a leader");
    step_all(&nodes, t(start)).await;
    let p = plan("2025-10-01T12:00:00+02:00", 6_000);
    let (body, sig) = signed(&p);
    lock_core(&leader)
        .offer(&body, Some(&sig))
        .expect("accepted");
    leader.settle().await;
    drop(leader);
    assert!(converge(&nodes, Duration::from_secs(5)).await);

    // Node 3 dies with its disk.
    let dead = nodes.remove(2);
    assert_eq!(dead.cluster().node, 3);
    dead.shutdown().await;
    drop(dead);
    net.isolate(3);
    let new: Vec<(u64, String)> = [1u64, 2, 4]
        .iter()
        .map(|id| (*id, id.to_string()))
        .collect();
    let four = member(&net, dir.path(), 4, &new, start).await;
    let four_status = {
        four.observe();
        lock_core(&four).status()
    };
    assert!(four_status.group.is_empty(), "node 4 is in no group yet");

    // The survivors restart with the new peers, one at a time.
    let mut group = vec![Arc::clone(&four)];
    for id in [1u64, 2] {
        let old = nodes.remove(0);
        assert_eq!(old.cluster().node, id);
        old.shutdown().await;
        drop(old);
        group.push(member(&net, dir.path(), id, &new, start).await);
    }
    let until = tokio::time::Instant::now() + Duration::from_secs(60);
    let mut changed = false;
    while tokio::time::Instant::now() < until {
        for n in &group {
            n.observe();
        }
        if group
            .iter()
            .all(|n| lock_core(n).status().group == vec![1, 2, 4])
        {
            changed = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(changed, "the voters are 1, 2, 4 on every node");
    assert!(converge(&group, Duration::from_secs(10)).await);
    assert_eq!(lock_core(&four).held(DAY), Some(&p), "node 4 caught up");
    let s = lock_core(&four).status();
    let html = flexrtd::status::page(&s, flexrtd::status::Lang::En, None);
    assert!(!html.contains("cluster.peers names"), "{html}");
    for n in &group {
        n.shutdown().await;
    }
}

#[test]
fn a_page_says_when_the_peers_and_the_group_differ() {
    // 034-rt-failover/FR-009: a standby configured for other voters than the group has.
    let dir = tempfile::tempdir().expect("tmp");
    let r = resolved(&config_file(dir.path(), "2025-10-02T10:00:00+02:00", ""));
    let cc = flexrtd::core_config(&r, dir.path()).expect("a core configuration");
    let mut core = Core::open(cc, 2, 3, dir.path().join("journal")).expect("core");
    core.set_role(false, Some(1), None);
    core.set_group(vec![1, 2, 4], vec![1, 2, 3]);
    let html = flexrtd::status::page(&core.status(), flexrtd::status::Lang::En, None);
    assert!(
        html.contains("cluster.peers names 1, 2, 4; the group's voters are 1, 2, 3."),
        "{html}"
    );
}

/// The node that leads, waiting up to `within`.
async fn leader_of(nodes: &[Arc<Node>], within: Duration) -> Option<Arc<Node>> {
    let until = tokio::time::Instant::now() + within;
    while tokio::time::Instant::now() < until {
        for n in nodes {
            if n.leading() {
                return Some(Arc::clone(n));
            }
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    None
}

async fn step_all(nodes: &[Arc<Node>], t: i64) {
    for n in nodes {
        n.step_to(t).await;
    }
}

/// Until every node in `nodes` has the same head as `of`.
async fn converge(nodes: &[Arc<Node>], within: Duration) -> bool {
    let until = tokio::time::Instant::now() + within;
    while tokio::time::Instant::now() < until {
        let heads: Vec<_> = nodes.iter().map(|n| n.journal().head()).collect();
        if heads.windows(2).all(|w| w[0] == w[1]) {
            for n in nodes {
                n.apply();
            }
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    false
}

#[tokio::test(flavor = "multi_thread")]
async fn the_drill_a_standby_takes_over_with_the_plan_and_the_manual_setpoint() {
    // 034-rt-failover/SR-002, SR-003, SR-005: the leader is cut off during a TSO gap with a manual
    // setpoint in force; another node leads within the 20 s of IT-MinAnf A03, holding the same
    // plan and the same manual setpoint, and the cut-off node stops leading.
    let dir = tempfile::tempdir().expect("tmp");
    let (net, nodes) = group_of_three(dir.path(), "2025-10-02T20:09:00+02:00").await;
    let old = leader_of(&nodes, Duration::from_secs(10))
        .await
        .expect("a leader");
    step_all(&nodes, t("2025-10-02T20:09:00+02:00")).await;
    let p = plan("2025-10-01T12:00:00+02:00", 6_000);
    let (body, sig) = signed(&p);
    assert_eq!(
        lock_core(&old).offer(&body, Some(&sig)),
        Ok(Offer::Accepted)
    );
    old.settle().await;
    assert!(converge(&nodes, Duration::from_secs(5)).await, "replicated");
    for n in &nodes {
        assert_eq!(
            lock_core(n).held(DAY),
            Some(&p),
            "node {}",
            n.cluster().node
        );
    }

    // The TSO's setpoint is lost from 20:10:00; the operator holds 2 MW on the TSO's word.
    step_all(&nodes, t("2025-10-02T20:10:35+02:00")).await;
    let standby = nodes
        .iter()
        .find(|n| n.cluster().node != old.cluster().node)
        .expect("a standby");
    let head = standby.journal().head();
    let refused = standby
        .set_manual("nord-rg1", 2.0, "op", "TSO call 20:10")
        .await
        .expect_err("a standby takes no manual setpoint");
    assert_eq!(refused.code(), "standby");
    assert!(
        refused
            .to_string()
            .contains(&format!("node {} leads", old.cluster().node)),
        "{refused}"
    );
    assert_eq!(standby.journal().head(), head, "nothing journaled");
    old.set_manual("nord-rg1", 2.0, "op", "TSO call 20:10, Herr M.")
        .await
        .expect("the leader takes it");
    assert!(converge(&nodes, Duration::from_secs(5)).await, "replicated");
    step_all(&nodes, t("2025-10-02T20:10:37+02:00")).await;
    for n in &nodes {
        let s = lock_core(n).status();
        let g = group(&s, "nord-rg1");
        assert_eq!(g.mode, Mode::Manual, "node {}", n.cluster().node);
        assert_eq!(g.manual.as_ref().map(|m| m.kw), Some(2_000));
    }

    // Cut the leader off.
    let cut = std::time::Instant::now();
    net.isolate(old.cluster().node);
    let survivors: Vec<Arc<Node>> = nodes
        .iter()
        .filter(|n| n.cluster().node != old.cluster().node)
        .cloned()
        .collect();
    let new = leader_of(&survivors, Duration::from_secs(20))
        .await
        .expect("a new leader within A03's 20 s");
    let took = cut.elapsed();
    assert!(took < Duration::from_secs(20), "{took:?}");
    eprintln!("takeover after {took:?}");
    // The followers honour the old leader's lease before they vote: by the time another node
    // leads, the cut-off node no longer believes it does (no two leaders at once).
    assert!(!old.leading(), "the cut-off node no longer leads");

    // The new leader journals its takeover and carries on with the same plan and setpoint.
    step_all(&survivors, t("2025-10-02T20:10:40+02:00")).await;
    let s = lock_core(&new).status();
    assert!(s.leading);
    // One node is out of reach: the group still commits, but has no spare.
    assert_eq!(s.reachable, Some(2));
    let html = flexrtd::status::page(&s, flexrtd::status::Lang::En, None);
    assert!(html.contains("1 out of reach: no spare"), "{html}");
    let g = group(&s, "nord-rg1");
    assert_eq!(g.mode, Mode::Manual);
    let m = g.manual.as_ref().expect("the manual setpoint");
    assert_eq!((m.kw, m.by.as_str()), (2_000, "op"));
    assert_eq!(lock_core(&new).held(DAY), Some(&p));
    let took_over = lock_core(&new).facts("took-over").expect("journal");
    assert_eq!(
        took_over.last().and_then(|f| f["node"].as_u64()),
        Some(new.cluster().node)
    );
    // SC-002: the survivors' journals are the same, record for record.
    assert!(converge(&survivors, Duration::from_secs(5)).await);
    let journal = |n: &Node| std::fs::read(n.journal().journal_dir().join("journal.jsonl"));
    assert_eq!(journal(&survivors[0]).ok(), journal(&survivors[1]).ok());
    for n in &nodes {
        n.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_standby_fetches_journals_and_reports_nothing() {
    // 034-rt-failover/SR-002: every node runs the loop through a TSO gap, but the setpoint loss is
    // journaled once (by the leader), and only the leader reaches flexpoold.
    use std::sync::atomic::{AtomicUsize, Ordering};
    let dir = tempfile::tempdir().expect("tmp");
    let (_net, nodes) = group_of_three(dir.path(), "2025-10-02T20:09:00+02:00").await;
    let leader = leader_of(&nodes, Duration::from_secs(10))
        .await
        .expect("a leader");
    step_all(&nodes, t("2025-10-02T20:09:00+02:00")).await;
    let p = plan("2025-10-01T12:00:00+02:00", 6_000);
    let (body, sig) = signed(&p);
    lock_core(&leader)
        .offer(&body, Some(&sig))
        .expect("accepted");
    leader.settle().await;
    assert!(converge(&nodes, Duration::from_secs(5)).await);
    step_all(&nodes, t("2025-10-02T20:10:40+02:00")).await;
    assert!(converge(&nodes, Duration::from_secs(5)).await);
    for n in &nodes {
        let lost = lock_core(n).facts("setpoint-lost").expect("journal");
        assert_eq!(
            lost.len(),
            1,
            "node {}: one loss, journaled once",
            n.cluster().node
        );
    }

    // A planner that counts who reaches it.
    let hits = Arc::new(AtomicUsize::new(0));
    let counted = {
        let hits = Arc::clone(&hits);
        move || {
            hits.fetch_add(1, Ordering::SeqCst);
            async { axum::http::StatusCode::NOT_FOUND }
        }
    };
    let app = axum::Router::new()
        .route("/api/v1/rt/plan", axum::routing::get(counted.clone()))
        .route("/api/v1/rt/reports", axum::routing::post(counted));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("addr"));
    tokio::spawn(async move { axum::serve(listener, app).await });
    let client = reqwest::Client::new();
    for n in nodes
        .iter()
        .filter(|n| n.cluster().node != leader.cluster().node)
    {
        let head = n.journal().head();
        flexrtd::commands::fetch(&client, &base, "", n).await;
        assert_eq!(flexrtd::commands::report(&client, &base, "", n).await, None);
        assert_eq!(n.journal().head(), head, "a standby appends nothing");
    }
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "no standby reached flexpoold"
    );
    flexrtd::commands::fetch(&client, &base, "", &leader).await;
    assert!(
        flexrtd::commands::report(&client, &base, "", &leader)
            .await
            .is_some()
    );
    assert!(
        hits.load(Ordering::SeqCst) >= 2,
        "the leader fetched and reported"
    );
    // SR-005: every node's page says whether it leads, and a standby's names the leader.
    use flexrtd::status::{Lang, page};
    let lead = leader.cluster().node;
    for n in &nodes {
        n.observe();
        let html = page(&lock_core(n).status(), Lang::En, None);
        if n.cluster().node == lead {
            assert!(html.contains(&format!("Node {lead}/3 · leads")), "{html}");
        } else {
            assert!(html.contains("· standby, node"), "{html}");
            assert!(html.contains(&format!("node {lead} leads")), "{html}");
        }
    }
    for n in &nodes {
        n.shutdown().await;
    }
}

fn envelope(
    key: &SigningKey,
    context: &str,
    from: u64,
    to: u64,
    at_ms: u64,
    body: &[u8],
) -> http::HeaderMap {
    let mut h = http::HeaderMap::new();
    let sig = key.sign(
        context,
        &flexrtd::cluster::signed_bytes(from, to, at_ms, body),
    );
    h.insert("x-flexpool-from", from.into());
    h.insert("x-flexpool-to", to.into());
    h.insert("x-flexpool-at", at_ms.into());
    h.insert(
        flexpool_rt::SIGNATURE_HEADER,
        sig.to_string().parse().expect("header"),
    );
    h
}

#[test]
fn only_signed_addressed_fresh_envelopes_reach_raft() {
    // 034-rt-failover/SR-001.
    use flexrtd::cluster::{CLUSTER_CONTEXT, Refused, admit};
    let group = SigningKey::from_bytes(&CORE_SECRET);
    let key = group.public_key();
    let cluster = Cluster {
        node: 2,
        voters: (1..=3)
            .map(|id| (id, format!("http://127.0.0.1:849{id}")))
            .collect(),
        listen: "127.0.0.1:8492".parse().expect("addr"),
    };
    let now = 1_800_000_000_000;
    let body = b"a raft message";
    let ok = envelope(&group, CLUSTER_CONTEXT, 1, 2, now, body);
    assert_eq!(admit(&ok, body, &cluster, &key, now), Ok(1));
    // Another key, or the group key under another context.
    let other = envelope(
        &SigningKey::from_bytes(&[1; 32]),
        CLUSTER_CONTEXT,
        1,
        2,
        now,
        body,
    );
    assert_eq!(
        admit(&other, body, &cluster, &key, now),
        Err(Refused::Signature)
    );
    let report = envelope(&group, REPORT_CONTEXT, 1, 2, now, body);
    assert_eq!(
        admit(&report, body, &cluster, &key, now),
        Err(Refused::Signature)
    );
    // A changed byte, or a header changed after signing.
    assert_eq!(
        admit(&ok, b"a raft messagf", &cluster, &key, now),
        Err(Refused::Signature)
    );
    let mut redirected = ok.clone();
    redirected.insert("x-flexpool-to", 3u64.into());
    assert_eq!(
        admit(&redirected, body, &cluster, &key, now),
        Err(Refused::Signature)
    );
    // For another node, from outside the group, from itself.
    let elsewhere = envelope(&group, CLUSTER_CONTEXT, 1, 3, now, body);
    assert_eq!(
        admit(&elsewhere, body, &cluster, &key, now),
        Err(Refused::Address)
    );
    let stranger = envelope(&group, CLUSTER_CONTEXT, 9, 2, now, body);
    assert_eq!(
        admit(&stranger, body, &cluster, &key, now),
        Err(Refused::Address)
    );
    let itself = envelope(&group, CLUSTER_CONTEXT, 2, 2, now, body);
    assert_eq!(
        admit(&itself, body, &cluster, &key, now),
        Err(Refused::Address)
    );
    // A replay from 11 s ago, or from 11 s ahead.
    let old = envelope(&group, CLUSTER_CONTEXT, 1, 2, now - 11_000, body);
    assert_eq!(admit(&old, body, &cluster, &key, now), Err(Refused::Stale));
    let ahead = envelope(&group, CLUSTER_CONTEXT, 1, 2, now + 11_000, body);
    assert_eq!(
        admit(&ahead, body, &cluster, &key, now),
        Err(Refused::Stale)
    );
    // No envelope at all.
    assert_eq!(
        admit(&http::HeaderMap::new(), body, &cluster, &key, now),
        Err(Refused::Signature)
    );
}

#[test]
fn peers_must_be_https_or_loopback_and_include_this_node() {
    // 034-rt-failover/SR-004.
    let dir = tempfile::tempdir().expect("tmp");
    let problems = |peers: &str, node: u64| {
        let r = resolved(&config_file(
            dir.path(),
            "2025-10-02T10:00:00+02:00",
            &format!("[cluster]\nnode = {node}\npeers = \"{peers}\"\n"),
        ));
        flexrtd::cross_check(&r)
            .into_iter()
            .filter(|p| p.key == "cluster.peers")
            .map(|p| p.to_string())
            .collect::<Vec<_>>()
    };
    assert!(problems("", 1).is_empty(), "a group of one");
    assert!(
        problems(
            "1=https://a.example:8490,2=https://b.example:8490,3=http://127.0.0.1:8490",
            2
        )
        .is_empty()
    );
    let plain = problems("1=http://127.0.0.1:8490,2=http://10.0.0.2:8490", 1);
    assert!(plain.iter().any(|p| p.contains("node 2")), "{plain:?}");
    let missing = problems("1=https://a.example:8490,2=https://b.example:8490", 3);
    assert!(
        missing.iter().any(|p| p.contains("not among")),
        "{missing:?}"
    );
    let twice = problems("1=https://a.example:8490,1=https://b.example:8490", 1);
    assert!(twice.iter().any(|p| p.contains("twice")), "{twice:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn three_nodes_over_http_elect_replicate_and_refuse_strangers() {
    // 034-rt-failover/SR-001 over the wire: the HTTP transport and the cluster listener.
    let dir = tempfile::tempdir().expect("tmp");
    let mut listeners = Vec::new();
    for _ in 0..3 {
        listeners.push(
            tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind"),
        );
    }
    let voters: Vec<(u64, String)> = listeners
        .iter()
        .zip(1u64..)
        .map(|(l, id)| (id, format!("http://{}", l.local_addr().expect("addr"))))
        .collect();
    let key = SigningKey::from_bytes(&CORE_SECRET);
    let mut nodes = Vec::new();
    for (listener, id) in listeners.into_iter().zip(1u64..) {
        let own = dir.path().join(id.to_string());
        std::fs::create_dir_all(&own).expect("dir");
        let r = resolved(&config_file(&own, "2025-10-02T10:00:00+02:00", ""));
        let cc = flexrtd::core_config(&r, &own).expect("a core configuration");
        let cluster = Cluster {
            node: id,
            voters: voters.clone(),
            listen: listener.local_addr().expect("addr"),
        };
        let transport = flexrtd::cluster::HttpTransport::new(id, key.clone()).expect("a transport");
        let node = Node::open(cc, cluster.clone(), transport)
            .await
            .expect("the node opens");
        let routes =
            flexrtd::cluster::routes(Arc::clone(node.journal()), cluster, key.public_key());
        tokio::spawn(async move { axum::serve(listener, routes).await });
        nodes.push(node);
    }
    let leader = leader_of(&nodes, Duration::from_secs(20))
        .await
        .expect("a leader over HTTP");
    step_all(&nodes, t("2025-10-02T10:00:00+02:00")).await;
    let p = plan("2025-10-01T12:00:00+02:00", 5_000);
    let (body, sig) = signed(&p);
    lock_core(&leader)
        .offer(&body, Some(&sig))
        .expect("accepted");
    leader.settle().await;
    assert!(
        converge(&nodes, Duration::from_secs(10)).await,
        "replicated"
    );
    for n in &nodes {
        assert_eq!(
            lock_core(n).held(DAY),
            Some(&p),
            "node {}",
            n.cluster().node
        );
    }

    // A stranger on the site network: no envelope, a forged one, a stale one.
    let client = reqwest::Client::new();
    let url = format!("{}/raft", voters[0].1);
    let status = |r: reqwest::Response| r.status().as_u16();
    let bare = client
        .post(&url)
        .body("vote for me")
        .send()
        .await
        .expect("sent");
    assert_eq!(status(bare), 401);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("time")
        .as_millis();
    let now = u64::try_from(now).expect("ms");
    let mut forged = client.post(&url).body("vote for me");
    for (k, v) in &envelope(
        &SigningKey::from_bytes(&[1; 32]),
        flexrtd::cluster::CLUSTER_CONTEXT,
        2,
        1,
        now,
        b"vote for me",
    ) {
        forged = forged.header(k, v);
    }
    assert_eq!(status(forged.send().await.expect("sent")), 401);
    let mut stale = client.post(&url).body("vote for me");
    for (k, v) in &envelope(
        &key,
        flexrtd::cluster::CLUSTER_CONTEXT,
        2,
        1,
        now - 60_000,
        b"vote for me",
    ) {
        stale = stale.header(k, v);
    }
    assert_eq!(status(stale.send().await.expect("sent")), 400);
    for n in &nodes {
        n.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_closed_quarter_is_journaled_once_and_reported_by_every_node() {
    // 035-afrr-energy/SR-003: the leader journals the 20:15 quarter with its aFRR energy; every
    // node applies it, so whichever leads reports the same quarters.
    let dir = tempfile::tempdir().expect("tmp");
    let start = "2025-10-02T20:28:00+02:00";
    let (_net, nodes) = group_of_three(dir.path(), start).await;
    let leader = leader_of(&nodes, Duration::from_secs(10))
        .await
        .expect("a leader");
    step_all(&nodes, t(start)).await;
    let p = plan("2025-10-01T12:00:00+02:00", 6_000);
    let (body, sig) = signed(&p);
    lock_core(&leader)
        .offer(&body, Some(&sig))
        .expect("accepted");
    leader.settle().await;
    assert!(converge(&nodes, Duration::from_secs(5)).await);
    step_all(&nodes, t("2025-10-02T20:30:05+02:00")).await;
    assert!(converge(&nodes, Duration::from_secs(5)).await);
    let mut reported = Vec::new();
    for n in &nodes {
        let closed = lock_core(n).facts("quarter-closed").expect("journal");
        let nord = closed.iter().filter(|q| q["group"] == "nord-rg1").count();
        assert_eq!(nord, 1, "node {}: {closed:?}", n.cluster().node);
        let (body, _) = lock_core(n).report(0);
        let r: flexpool_rt::Report = serde_json::from_slice(&body).expect("a report");
        let g = r
            .groups
            .iter()
            .find(|g| g.id == "nord-rg1")
            .expect("the group");
        reported.push(g.quarters.clone());
    }
    assert_eq!(reported[0].len(), 1);
    assert!(reported.windows(2).all(|w| w[0] == w[1]), "{reported:?}");
    let q = &reported[0][0];
    assert_eq!(q.start, t("2025-10-02T20:15:00+02:00"));
    assert!(q.requested_pos_wh + q.requested_neg_wh > 0, "{q:?}");
    let html = flexrtd::status::page(
        &lock_core(&leader).status(),
        flexrtd::status::Lang::En,
        None,
    );
    assert!(html.contains("aFRR energy requested"), "{html}");
    for n in &nodes {
        n.shutdown().await;
    }
}
