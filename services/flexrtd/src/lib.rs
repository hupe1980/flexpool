//! flexrtd, the real-time plane and the KRITIS core.
//!
//! It follows the TSO's aFRR setpoint for every reserve group with awarded aFRR, split over its
//! batteries on top of their schedule, on a plan it fetches and checks itself; it keeps delivering
//! when the planning plane is gone, ramps the reserve to 0 MW without a setpoint, takes a manual
//! setpoint from a person, journals every decision and archives every second.
//!
//! It runs as a Raft group on factlog's replicated journal: the leader drives, the standbys compute
//! every second alongside it and take over when it fails (034-rt-failover). A single core is a
//! group of one.
//!
//! It runs only in the sandbox (033-afrr-loop/SR-005): the TSO line and the command direction to
//! devices are not built, and the command direction is a decision for people. It depends on no planning crate and not on `flexpoold` (033-afrr-loop/SR-004).

#![forbid(unsafe_code)]

pub mod archive;
pub mod cli;
pub mod cluster;
pub mod commands;
pub mod core;
pub mod http;
pub mod node;
pub mod status;

use std::path::{Path, PathBuf};

use factlog::{PublicKey, SigningKey};
use flexpool_core::BusinessDay;
use flexpool_portfolio::{AssetKind, Portfolio, ReserveProduct};
use flexpool_rt::{BatteryDef, GroupDef, Plant, SimBattery, Tolerance, Trace, from_hex};
use flexpool_service::config::{ConfigProblem, Kind, Resolved, SERVICE_SCHEMA, Setting, Source};
use rust_decimal::prelude::ToPrimitive;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::core::CoreConfig;

/// The daemon version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Where flexrtd listens by default: loopback, beside flexpoold's 8380.
pub const DEFAULT_LISTEN: &str = "127.0.0.1:8390";

/// The sandbox batteries' round-trip efficiency.
const ROUND_TRIP: f64 = 0.88;

/// The settings beyond the service shell's.
pub const SETTINGS: &[Setting] = &[
    Setting {
        key: "core.id",
        help: "The core's name in its reports and on its status page",
        default: Some("flexrtd"),
        secret: false,
        kind: Kind::Text,
    },
    Setting {
        key: "core.signing_key",
        help: "The core's Ed25519 secret key (64 hex digits): signs its journal and its reports; `flexrtd keygen` makes a pair. Never leaves the core's zone",
        default: Some(""),
        secret: true,
        kind: Kind::Text,
    },
    Setting {
        key: "planning.url",
        help: "flexpoold's base URL; the core fetches plans and posts reports there (https://, or http:// to loopback)",
        default: Some("http://127.0.0.1:8380"),
        secret: false,
        kind: Kind::Text,
    },
    Setting {
        key: "planning.token",
        help: "Bearer token for flexpoold (empty: none, e.g. on loopback)",
        default: Some(""),
        secret: true,
        kind: Kind::Text,
    },
    Setting {
        key: "planning.public_key",
        help: "flexpoold's Ed25519 public key (64 hex digits): every plan must verify against it",
        default: Some(""),
        secret: false,
        kind: Kind::Text,
    },
    Setting {
        key: "portfolio.dir",
        help: "The core's own copy of the reviewed portfolio (portfolio.toml, assets.csv): its limits",
        default: Some(""),
        secret: false,
        kind: Kind::Text,
    },
    Setting {
        key: "sandbox.scenario",
        help: "Scenario file: the TSO trace's seed and gaps, and the batteries' faults. Required: flexrtd runs only in the sandbox",
        default: Some(""),
        secret: false,
        kind: Kind::Text,
    },
    Setting {
        key: "sandbox.start",
        help: "Where the core's clock starts (RFC 3339; empty: the start of the scenario's delivery day). It then runs in real time",
        default: Some(""),
        secret: false,
        kind: Kind::Text,
    },
    Setting {
        key: "cluster.node",
        help: "This node's id in its group (1, 2, 3 …)",
        default: Some("1"),
        secret: false,
        kind: Kind::UInt { min: 1, max: 255 },
    },
    Setting {
        key: "cluster.peers",
        help: "Every voter of the group, this node included, as id=URL of its cluster listener (`1=https://a:8490,2=https://b:8490,3=https://c:8490`; https://, or http:// to loopback). Empty: a group of one",
        default: Some(""),
        secret: false,
        kind: Kind::Text,
    },
    Setting {
        key: "cluster.listen",
        help: "Where this node takes Raft messages from its peers: signed envelopes, never the operator's listener",
        default: Some(cluster::DEFAULT_LISTEN),
        secret: false,
        kind: Kind::SocketAddr,
    },
    Setting {
        key: "journal.dir",
        help: "This node's replica of the group's journal (factlog: journal/ and raft/): every plan acted on and every decision, signed",
        default: Some("flexrtd-data/journal"),
        secret: false,
        kind: Kind::Text,
    },
    Setting {
        key: "archive.dir",
        help: "The 1-second archive: one CSV per reserve group and delivery day",
        default: Some("flexrtd-data/archive"),
        secret: false,
        kind: Kind::Text,
    },
    Setting {
        key: "rt.setpoint_timeout_secs",
        help: "Seconds without the TSO's setpoint before the reserve ramps to 0 MW (at most 30)",
        default: Some("30"),
        secret: false,
        kind: Kind::UInt { min: 1, max: 30 },
    },
];

/// flexrtd's log filter: openraft's own narration only from warnings up.
pub const DEFAULT_LOG: &str = "info,openraft=warn";

/// The full configuration schema of flexrtd.
#[must_use]
pub fn schema() -> Vec<Setting> {
    SERVICE_SCHEMA
        .iter()
        .map(|s| {
            match s.key {
                "http.listen" => Setting {
                    default: Some(DEFAULT_LISTEN),
                    ..*s
                },
                // openraft narrates every vote and heartbeat at info.
                "log.level" => Setting {
                    default: Some(DEFAULT_LOG),
                    ..*s
                },
                _ => *s,
            }
        })
        .chain(SETTINGS.iter().copied())
        .collect()
}

fn problem(r: &Resolved, key: &str, message: impl Into<String>) -> ConfigProblem {
    ConfigProblem {
        key: key.to_owned(),
        source: Some(
            r.entries()
                .find(|e| e.key == key)
                .map(|e| e.source.clone())
                .unwrap_or(Source::Default),
        ),
        message: message.into(),
    }
}

/// This node and its group from the resolved settings (034-rt-failover/SR-004).
///
/// # Errors
/// What is wrong with `cluster.peers`.
pub fn cluster(r: &Resolved) -> Result<cluster::Cluster, String> {
    let node = r.uint("cluster.node");
    let listen = r.socket_addr("cluster.listen");
    Ok(cluster::Cluster {
        node,
        voters: cluster::voters(&r.text("cluster.peers"), node, listen)?,
        listen,
    })
}

/// Every problem with the settings, including the refusal to run outside the sandbox.
#[must_use]
pub fn cross_check(r: &Resolved) -> Vec<ConfigProblem> {
    let mut problems = flexpool_service::config::service_problems(r);
    if r.text("sandbox.scenario").is_empty() {
        problems.push(problem(
            r,
            "sandbox.scenario",
            "flexrtd runs only in the sandbox: the TSO line (IEC 60870-5-101) and the command direction to devices are not built, and the command direction is a decision for people. Name a scenario file",
        ));
    }
    if r.text("portfolio.dir").is_empty() {
        problems.push(problem(
            r,
            "portfolio.dir",
            "required: the core's own copy of the portfolio bounds every plan",
        ));
    }
    match from_hex::<32>(r.secret("core.signing_key").expose()) {
        Ok(_) => {}
        Err(e) => problems.push(problem(
            r,
            "core.signing_key",
            format!("{e} (`flexrtd keygen` makes a pair)"),
        )),
    }
    if from_hex::<32>(&r.text("planning.public_key")).is_err() {
        problems.push(problem(
            r,
            "planning.public_key",
            "flexpoold's Ed25519 public key, 64 hex digits: the public half of its rt.signing_key",
        ));
    }
    if let Err(e) = cluster(r) {
        problems.push(problem(r, "cluster.peers", e));
    }
    if !cluster::zone_url(&r.text("planning.url")) {
        problems.push(problem(
            r,
            "planning.url",
            "https://, or http:// to loopback: the plan and the reports cross a zone",
        ));
    }
    let start = r.text("sandbox.start");
    if !start.is_empty() && OffsetDateTime::parse(&start, &Rfc3339).is_err() {
        problems.push(problem(
            r,
            "sandbox.start",
            format!("{start:?} is not an RFC 3339 instant like 2025-10-02T18:40:00+02:00"),
        ));
    }
    problems
}

/// The reserve groups with aFRR and their batteries, from the core's own portfolio read.
#[must_use]
pub fn groups(p: &Portfolio) -> Vec<GroupDef> {
    p.reserve_groups()
        .filter(|g| g.products.contains(&ReserveProduct::Afrr))
        .map(|g| GroupDef {
            id: g.id.as_str().to_owned(),
            name: g.name.clone(),
            batteries: p
                .assets()
                .filter(|a| {
                    a.kind == AssetKind::Battery
                        && p.reserve_group_of(a).is_some_and(|r| r.id == g.id)
                })
                .map(|a| BatteryDef {
                    id: a.id.as_str().to_owned(),
                    unit: a.technical_unit.as_str().to_owned(),
                    rated_kw: a.rated_kw.value().trunc().to_i64().unwrap_or(0),
                })
                .collect(),
        })
        .filter(|g| !g.batteries.is_empty())
        .collect()
}

/// The core's configuration from the resolved settings: its portfolio, the scenario's trace and
/// faults, its keys and its directories. Relative directories are taken from `base`.
///
/// # Errors
/// Every problem, as sentences.
pub fn core_config(r: &Resolved, base: &Path) -> Result<CoreConfig, Vec<String>> {
    let problems: Vec<String> = cross_check(r).iter().map(ToString::to_string).collect();
    if !problems.is_empty() {
        return Err(problems);
    }
    let dir = |key: &str| {
        let p = PathBuf::from(r.text(key));
        if p.is_absolute() { p } else { base.join(p) }
    };
    let (portfolio, _) = flexpool_files::load_portfolio(&dir("portfolio.dir"))?;
    let replay = flexpool_files::load_scenario(&dir("sandbox.scenario"))?;
    let scenario = replay.scenario().clone();
    let fault = flexpool_files::fault_problems(&scenario, Some(&portfolio));
    if !fault.is_empty() {
        return Err(fault);
    }
    let groups = groups(&portfolio);
    if groups.is_empty() {
        return Err(vec![
            "the portfolio has no reserve group with aFRR and batteries".to_owned(),
        ]);
    }
    let start = match r.text("sandbox.start") {
        s if s.is_empty() => BusinessDay::new(scenario.day)
            .map_err(|e| vec![e.to_string()])?
            .start()
            .unix_timestamp(),
        s => OffsetDateTime::parse(&s, &Rfc3339)
            .map_err(|e| vec![format!("sandbox.start: {e}")])?
            .unix_timestamp(),
    };
    let day = OffsetDateTime::from_unix_timestamp(start)
        .ok()
        .and_then(|t| BusinessDay::containing(t).ok())
        .map_or(scenario.day, |d| d.date());
    let book = flexpool_rules::RuleBook::bundled().map_err(|e| vec![format!("rules: {e:?}")])?;
    let params = flexpool_pq::Params::from_rules(&book, day)
        .map_err(|e| vec![format!("the PQ rules on {day}: {e:?}")])?;
    let seed = match scenario.market {
        flexpool_sim::MarketSource::Synthetic { seed, .. } => seed,
        flexpool_sim::MarketSource::File { .. } => 0,
    };
    let batteries = portfolio
        .assets()
        .filter(|a| {
            groups
                .iter()
                .any(|g| g.batteries.iter().any(|b| b.id == a.id.as_str()))
        })
        .map(|a| SimBattery {
            id: a.id.as_str().to_owned(),
            rated_kw: a.rated_kw.value().to_f64().unwrap_or_default(),
            energy_kwh: a
                .energy_kwh
                .map(|e| e.value().to_f64().unwrap_or_default())
                .unwrap_or_default(),
            soc: 0.5,
        })
        .collect();
    let signing = from_hex::<32>(r.secret("core.signing_key").expose())
        .map(|b| SigningKey::from_bytes(&b))
        .map_err(|e| vec![e])?;
    let planning = from_hex::<32>(&r.text("planning.public_key"))
        .map(PublicKey::from_bytes)
        .map_err(|e| vec![e])?;
    Ok(CoreConfig {
        id: r.text("core.id"),
        groups,
        tolerance: Tolerance {
            allowed: params.afrr.0,
            acceptable: params.afrr.1,
            power_change_s: params.afrr_power_change_s,
            allowed_share: params.allowed_share,
        },
        timeout_s: i64::try_from(r.uint("rt.setpoint_timeout_secs")).unwrap_or(30),
        planning_key: planning,
        signing_key: signing,
        journal_dir: dir("journal.dir"),
        archive_dir: dir("archive.dir"),
        plant: Plant::new(batteries, seed, ROUND_TRIP),
        trace: Trace::new(
            seed,
            scenario
                .tso_gaps
                .iter()
                .map(|g| flexpool_rt::Gap {
                    group: g.group.clone(),
                    from: g.from,
                    to: g.to,
                })
                .collect(),
        ),
        faults: scenario.faults,
        start,
    })
}

/// A fresh Ed25519 pair: (secret hex, public hex).
///
/// # Errors
/// The system has no randomness.
pub fn keygen() -> Result<(String, String), String> {
    let key = SigningKey::generate().map_err(|e| e.to_string())?;
    Ok((key.to_hex(), key.public_key().to_string()))
}
