//! PQ rehearsals (032): the TSOs' operating test for a reserve group, rehearsed on the sandbox.
//!
//! A person starts one; the group's batteries answer the double-peak programme second by second
//! from the scenario's seed and faults, `flexpool-pq` evaluates it as the PQ conditions do, and the
//! journal keeps a `pq-rehearsal` record with the inputs, the fingerprints of the rules, the
//! scenario and the group, the result and the digest of the seconds. The seconds are never stored:
//! every read recomputes them from the record and serves them only when the digest matches
//! (032-pq-evidence/SR-003). Nothing here reaches a device — outside the sandbox a rehearsal is refused
//! (032-pq-evidence/SR-002) — and nothing leaves per asset: values are per technical unit (032-pq-evidence/SR-004).

use std::fmt::Write as _;
use std::sync::{Arc, OnceLock};

use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Json, Router};
use flexpool_alarms::{Action, Kind};
use flexpool_core::calendar::to_berlin;
use flexpool_portfolio::{AssetKind, Portfolio};
use flexpool_pq::{Battery, Evaluation, Params, Period, Phase, Product, Seconds};
use flexpool_rules::RuleBook;
use flexpool_service::auth::Identity;
use flexpool_service::problem::{ClientError, ErrorCode};
use flexpool_telemetry::sim::{Fault, FaultKind};
use rust_decimal::prelude::ToPrimitive;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use utoipa::ToSchema;

use crate::alarms::{Alarms, refused, who};
use crate::book::cell;
use crate::telemetry::Telemetry;

/// PQ rehearsals over the journal and the sandbox.
pub struct Pq {
    telemetry: Arc<Telemetry>,
    alarms: Arc<Alarms>,
    round_trip_percent: u8,
}

fn rules() -> Option<&'static RuleBook> {
    static RULES: OnceLock<Option<RuleBook>> = OnceLock::new();
    RULES.get_or_init(|| RuleBook::bundled().ok()).as_ref()
}

fn sha256(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(71);
    out.push_str("sha256:");
    for b in Sha256::digest(bytes) {
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn rfc3339(t: i64) -> String {
    OffsetDateTime::from_unix_timestamp(t)
        .ok()
        .and_then(|t| t.format(&Rfc3339).ok())
        .unwrap_or_default()
}

fn mw(kw: f64) -> f64 {
    (kw).round() / 1000.0
}

/// A refusal, boxed: a response is large.
type Rejection = Box<Response>;

fn problem(code: ErrorCode, detail: impl Into<String>) -> Rejection {
    Box::new(ClientError::new(code, detail.into()).into_response())
}

/// What recomputes a rehearsal.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Inputs {
    group: String,
    product: Product,
    kw: i64,
    start: i64,
    round_trip: u8,
}

/// A rehearsal, computed.
struct Run {
    inputs: Inputs,
    group_name: String,
    seconds: Seconds,
    evaluation: Evaluation,
    params: Params,
    csv: String,
    digest: String,
    fingerprints: Fingerprints,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Fingerprints {
    rules: String,
    scenario: String,
    group: String,
}

fn scenario_fingerprint(seed: u64, faults: &[Fault]) -> String {
    let mut text = format!("seed={seed}\n");
    for f in faults {
        let kind = match f.kind {
            FaultKind::Offline => "offline",
            FaultKind::Stuck => "stuck",
            FaultKind::Tripped => "tripped",
        };
        let _ = writeln!(text, "{},{kind},{},{}", f.asset.as_str(), f.from, f.to);
    }
    sha256(text.as_bytes())
}

fn group_fingerprint(batteries: &[Battery]) -> String {
    let mut text = String::new();
    for b in batteries {
        let _ = writeln!(
            text,
            "{},{},{},{}",
            b.id.as_str(),
            b.unit,
            b.rated_kw,
            b.energy_kwh
        );
    }
    sha256(text.as_bytes())
}

/// The reserve group's batteries, each at half charge: the BSP prepares the storage for a test.
fn batteries(portfolio: &Portfolio, group: &str) -> Result<(String, Vec<Battery>), Rejection> {
    let Some(g) = portfolio.reserve_groups().find(|g| g.id.as_str() == group) else {
        return Err(problem(
            ErrorCode::NotFound,
            format!("no reserve group {group}"),
        ));
    };
    let list: Vec<Battery> = portfolio
        .assets()
        .filter(|a| {
            a.kind == AssetKind::Battery
                && portfolio.reserve_group_of(a).is_some_and(|r| r.id == g.id)
        })
        .map(|a| Battery {
            id: a.id.clone(),
            unit: a.technical_unit.as_str().to_owned(),
            rated_kw: a.rated_kw.value().to_f64().unwrap_or_default(),
            energy_kwh: a
                .energy_kwh
                .map(|e| e.value().to_f64().unwrap_or_default())
                .unwrap_or_default(),
            soc: 0.5,
        })
        .collect();
    if list.is_empty() {
        return Err(problem(
            ErrorCode::Conflict,
            format!("reserve group {group} has no batteries to rehearse with"),
        ));
    }
    Ok((g.name.clone(), list))
}

impl Pq {
    /// The rehearsals of a daemon.
    #[must_use]
    pub fn new(
        telemetry: Arc<Telemetry>,
        alarms: Arc<Alarms>,
        round_trip_percent: u8,
    ) -> Arc<Self> {
        Arc::new(Self {
            telemetry,
            alarms,
            round_trip_percent,
        })
    }

    fn run(&self, inputs: Inputs) -> Result<Run, Rejection> {
        let Some((seed, faults)) = self.telemetry.rehearsal_inputs() else {
            return Err(problem(
                ErrorCode::Conflict,
                "a rehearsal needs the sandbox: a real operating test is run with the TSO",
            ));
        };
        let portfolio = self.telemetry.portfolio();
        let (group_name, batteries) = batteries(portfolio, &inputs.group)?;
        let day = OffsetDateTime::from_unix_timestamp(inputs.start)
            .map(|t| to_berlin(t).date())
            .map_err(|e| problem(ErrorCode::InvalidRequest, e.to_string()))?;
        let book =
            rules().ok_or_else(|| problem(ErrorCode::Internal, "the rule packs did not load"))?;
        let params = Params::from_rules(book, day)
            .map_err(|e| problem(ErrorCode::Conflict, e.to_string()))?;
        let claimed = inputs.kw as f64;
        let rated: f64 = batteries.iter().map(|b| b.rated_kw).sum();
        if claimed > rated {
            return Err(problem(
                ErrorCode::InvalidRequest,
                format!(
                    "{} MW is more than the group's rated {} MW",
                    mw(claimed),
                    mw(rated)
                ),
            ));
        }
        let phases = flexpool_pq::programme(claimed, inputs.start, params.phase_s);
        let seconds = flexpool_pq::respond(
            &phases,
            &batteries,
            &faults,
            seed,
            f64::from(inputs.round_trip) / 100.0,
        );
        let evaluation = flexpool_pq::evaluate(
            inputs.product,
            claimed,
            &phases,
            &seconds,
            &batteries,
            &params,
        );
        let csv = csv(
            inputs.product,
            claimed,
            &params,
            &seconds,
            &evaluation,
            &phases,
        );
        let digest = sha256(csv.as_bytes());
        Ok(Run {
            fingerprints: Fingerprints {
                rules: crate::book::rules_fingerprint().to_owned(),
                scenario: scenario_fingerprint(seed, &faults),
                group: group_fingerprint(&batteries),
            },
            inputs,
            group_name,
            seconds,
            evaluation,
            params,
            csv,
            digest,
        })
    }

    fn record_text(run: &Run) -> String {
        let i = &run.inputs;
        let d = &run.evaluation.directions;
        let pq = |k: usize| d.get(k).map_or(0.0, |d| d.prequalifiable_kw);
        format!(
            "group={} product={} kw={} start={} round_trip={} rules=sha256:{} scenario={} assets={} passed={} pos_kw={:.3} neg_kw={:.3} check={} digest={}",
            i.group,
            i.product.name(),
            i.kw,
            rfc3339(i.start),
            i.round_trip,
            run.fingerprints.rules,
            run.fingerprints.scenario,
            run.fingerprints.group,
            run.evaluation.passed,
            pq(0),
            pq(1),
            run.evaluation.failure.as_ref().map_or("-", |f| f.check),
            run.digest,
        )
    }

    /// Starts a rehearsal and journals it.
    fn start(&self, inputs: Inputs, by: &str) -> Result<RehearsalView, Rejection> {
        let run = self.run(inputs)?;
        let record = self
            .alarms
            .act(by, Action::Rehearsed(Self::record_text(&run)))
            .map_err(|e| Box::new(refused(&e)))?
            .ok_or_else(|| problem(ErrorCode::Internal, "the rehearsal was not journaled"))?;
        Ok(view(&run, &summary(&record, &run.group_name)))
    }

    /// The recorded rehearsal `seq`, recomputed; refused when it no longer recomputes.
    fn recompute(&self, seq: u64) -> Result<(Run, RehearsalSummary), Rejection> {
        let Some(record) = self
            .alarms
            .records_of(Kind::PqRehearsal)
            .into_iter()
            .find(|r| r.seq == seq)
        else {
            return Err(problem(ErrorCode::NotFound, format!("no rehearsal {seq}")));
        };
        let text = record.body.text.clone().unwrap_or_default();
        let f = fields(&text);
        let get = |k: &str| f.iter().find(|(key, _)| *key == k).map_or("", |(_, v)| *v);
        let inputs = Inputs {
            group: get("group").to_owned(),
            product: Product::parse(get("product"))
                .ok_or_else(|| problem(ErrorCode::Conflict, "the record names no product"))?,
            kw: get("kw").parse().unwrap_or_default(),
            start: OffsetDateTime::parse(get("start"), &Rfc3339)
                .map(OffsetDateTime::unix_timestamp)
                .unwrap_or_default(),
            round_trip: get("round_trip").parse().unwrap_or_default(),
        };
        let run = self.run(inputs)?;
        // Name what changed before saying that the seconds differ.
        let recorded = [
            ("rules", get("rules")),
            ("scenario", get("scenario")),
            ("assets", get("assets")),
        ];
        let current = [
            format!("sha256:{}", run.fingerprints.rules),
            run.fingerprints.scenario.clone(),
            run.fingerprints.group.clone(),
        ];
        for ((name, was), now) in recorded.iter().zip(&current) {
            if was != now {
                return Err(problem(
                    ErrorCode::Conflict,
                    format!(
                        "rehearsal {seq} no longer recomputes: the {name} changed since ({was} → {now})"
                    ),
                ));
            }
        }
        if get("digest") != run.digest {
            return Err(problem(
                ErrorCode::Conflict,
                format!(
                    "rehearsal {seq} no longer recomputes: its seconds differ ({} → {})",
                    get("digest"),
                    run.digest
                ),
            ));
        }
        let s = summary(&record, &run.group_name);
        Ok((run, s))
    }

    fn list(&self) -> Vec<RehearsalSummary> {
        let portfolio = self.telemetry.portfolio();
        let mut out: Vec<RehearsalSummary> = self
            .alarms
            .records_of(Kind::PqRehearsal)
            .iter()
            .map(|r| {
                let text = r.body.text.clone().unwrap_or_default();
                let f = fields(&text);
                let group = f
                    .iter()
                    .find(|(k, _)| *k == "group")
                    .map_or("", |(_, v)| *v);
                let name = portfolio
                    .reserve_groups()
                    .find(|g| g.id.as_str() == group)
                    .map_or_else(|| group.to_owned(), |g| g.name.clone());
                summary(r, &name)
            })
            .collect();
        out.reverse();
        out
    }

    /// The portfolio against the KRITIS thresholds in force today.
    fn kritis(&self) -> Option<KritisView> {
        let portfolio = self.telemetry.portfolio();
        let day = to_berlin(
            OffsetDateTime::from_unix_timestamp(self.telemetry.now())
                .unwrap_or(OffsetDateTime::UNIX_EPOCH),
        )
        .date();
        let book = rules()?;
        let (general, entry) = book.power("kritis.threshold", day).ok()?;
        let (fcr, fcr_entry) = book.power("kritis.threshold-fcr", day).ok()?;
        let (general, fcr) = (general.to_f64()?, fcr.to_f64()?);
        let capacity = portfolio
            .assets()
            .map(|a| a.rated_kw.value().to_f64().unwrap_or_default())
            .sum::<f64>()
            / 1000.0;
        let fcr_prequalified = portfolio.reserve_groups().any(|g| {
            g.products
                .contains(&flexpool_portfolio::ReserveProduct::Fcr)
        });
        let threshold = if fcr_prequalified { fcr } else { general };
        Some(KritisView {
            capacity_mw: round3(capacity),
            threshold_mw: general,
            threshold_fcr_mw: fcr,
            fcr_prequalified,
            in_scope: capacity >= threshold,
            in_scope_with_fcr: capacity >= fcr,
            clause: if fcr_prequalified { fcr_entry } else { entry }
                .clause
                .clone(),
        })
    }

    /// Every reserve group with what it may claim at most.
    fn groups(&self) -> Vec<GroupView> {
        let portfolio = self.telemetry.portfolio();
        let day = to_berlin(
            OffsetDateTime::from_unix_timestamp(self.telemetry.now())
                .unwrap_or(OffsetDateTime::UNIX_EPOCH),
        )
        .date();
        let params = rules().and_then(|b| Params::from_rules(b, day).ok());
        portfolio
            .reserve_groups()
            .filter_map(|g| {
                let (_, list) = batteries(portfolio, g.id.as_str()).ok()?;
                let rated: f64 = list.iter().map(|b| b.rated_kw).sum();
                let energy: f64 = list.iter().map(|b| b.energy_kwh).sum();
                let mut units: Vec<String> = Vec::new();
                for b in &list {
                    if !units.contains(&b.unit) {
                        units.push(b.unit.clone());
                    }
                }
                let (fcr, afrr) = params.map_or((0.0, 0.0), |p| {
                    (
                        (rated * p.fcr_power_share).min(energy * 3600.0 / p.fcr_energy_s),
                        rated.min(energy / 2.0 * 3600.0 / p.afrr_energy_s),
                    )
                });
                Some(GroupView {
                    id: g.id.as_str().to_owned(),
                    name: g.name.clone(),
                    pool: g.pool.as_str().to_owned(),
                    units,
                    rated_mw: mw(rated),
                    energy_mwh: mw(energy),
                    fcr_max_mw: (fcr / 1000.0).floor(),
                    afrr_max_mw: (afrr / 1000.0).floor(),
                })
            })
            .collect()
    }
}

fn fields(text: &str) -> Vec<(&str, &str)> {
    text.split_whitespace()
        .filter_map(|kv| kv.split_once('='))
        .collect()
}

fn summary(record: &flexpool_alarms::Record, group_name: &str) -> RehearsalSummary {
    let text = record.body.text.clone().unwrap_or_default();
    let f = fields(&text);
    let get = |k: &str| f.iter().find(|(key, _)| *key == k).map_or("", |(_, v)| *v);
    let kw: f64 = get("kw").parse().unwrap_or_default();
    RehearsalSummary {
        seq: record.seq,
        at: rfc3339(record.body.at),
        by: record.body.who.clone().unwrap_or_default(),
        group: get("group").to_owned(),
        group_name: group_name.to_owned(),
        product: get("product").to_owned(),
        mw: mw(kw),
        start: get("start").to_owned(),
        passed: get("passed") == "true",
        pos_mw: mw(get("pos_kw").parse().unwrap_or_default()),
        neg_mw: mw(get("neg_kw").parse().unwrap_or_default()),
        check: Some(get("check"))
            .filter(|c| !c.is_empty() && *c != "-")
            .map(str::to_owned),
        digest: get("digest").to_owned(),
    }
}

/// The 1-second evidence in the PQ data conventions: injection positive, MW to the watt, no
/// interpolation; per technical unit, never per asset (032-pq-evidence/SR-004).
fn csv(
    product: Product,
    claimed: f64,
    params: &Params,
    s: &Seconds,
    e: &Evaluation,
    phases: &[Phase],
) -> String {
    let mut out = String::from(
        "time_utc,phase,period,setpoint_mw,operating_point_mw,actual_mw,reserve_mw,frequency_hz,status",
    );
    for u in &s.units {
        out.push(',');
        out.push_str(&cell(&format!("{u}_mw")));
    }
    out.push('\n');
    for (i, (set, act)) in s.setpoint_kw.iter().zip(&s.actual_kw).enumerate() {
        let t = s.start + i as i64;
        let phase = phases
            .iter()
            .position(|p| p.start <= t && t < p.end)
            .unwrap_or_default();
        let period = e.periods.get(i).map_or("", |p| Period::name(*p));
        let frequency = match product {
            Product::Fcr if claimed > 0.0 => {
                format!("{:.3}", 50.0 - params.fcr_deviation_hz * set / claimed)
            }
            _ => String::new(),
        };
        let _ = write!(
            out,
            "{},{},{period},{:.3},0.000,{:.3},{:.3},{frequency},ON",
            rfc3339(t),
            phase + 1,
            set / 1000.0,
            act / 1000.0,
            act / 1000.0,
        );
        for col in &s.unit_kw {
            out.push(',');
            if let Some(v) = col.get(i).copied().flatten() {
                let _ = write!(out, "{:.3}", v / 1000.0);
            }
        }
        out.push('\n');
    }
    out
}

fn md(text: &str) -> String {
    text.replace(['|', '\n', '\r'], " ")
}

/// The report: inputs, result, checks, what is simplified, the sources and the digest.
fn report(run: &Run, s: &RehearsalSummary) -> String {
    let i = &run.inputs;
    let e = &run.evaluation;
    let mut out = String::new();
    let product = match i.product {
        Product::Fcr => "FCR",
        Product::Afrr => "aFRR",
    };
    let _ = writeln!(
        out,
        "# PQ rehearsal {}: {} {} at {} MW\n",
        s.seq,
        md(&run.group_name),
        product,
        mw(i.kw as f64)
    );
    let _ = writeln!(
        out,
        "**{}** — {}\n",
        if e.passed { "Passed" } else { "Failed" },
        e.failure.as_ref().map_or_else(
            || "every phase within its bands, the storage as the conditions ask".to_owned(),
            |f| format!(
                "first failure: {}{}{} (value {:.3}, limit {:.3})",
                f.check,
                f.phase
                    .map(|p| format!(", phase {}", p + 1))
                    .unwrap_or_default(),
                f.direction
                    .map(|d| if d > 0 { ", positive" } else { ", negative" })
                    .unwrap_or_default(),
                f.value,
                f.limit
            )
        )
    );
    let _ = writeln!(out, "| | |\n|---|---|");
    for (k, v) in [
        (
            "Reserve group",
            format!("{} (`{}`)", md(&run.group_name), i.group),
        ),
        ("Technical units", run.seconds.units.join(", ")),
        ("Product", product.to_owned()),
        ("Claimed power", format!("{} MW", mw(i.kw as f64))),
        ("Start", rfc3339(i.start)),
        (
            "Programme",
            format!(
                "9 phases of {} s: R, A+, R, A+, R, A-, R, A-, R",
                run.params.phase_s
            ),
        ),
        ("Started by", format!("{} at {}", md(&s.by), s.at)),
        ("Journal record", format!("{}", s.seq)),
    ] {
        let _ = writeln!(out, "| {k} | {v} |");
    }
    for d in &e.directions {
        let _ = writeln!(
            out,
            "\n## {} — prequalifiable power {:.3} MW\n",
            if d.direction > 0 {
                "Positive"
            } else {
                "Negative"
            },
            d.prequalifiable_kw / 1000.0
        );
        let _ = writeln!(
            out,
            "| Phase | Kind | Mean MW | Power change ends | Allowed | Acceptable | Outside | Reaction s | Passed |\n|---|---|---|---|---|---|---|---|---|"
        );
        for ph in &d.phases {
            let _ = writeln!(
                out,
                "| {} | {} | {:.3} | +{} s | {} | {} | {} | {} | {} |",
                ph.index + 1,
                match ph.kind {
                    flexpool_pq::PhaseKind::Reservation => "reservation",
                    flexpool_pq::PhaseKind::Activation => "activation",
                },
                ph.mean_kw / 1000.0,
                ph.pcp_end - ph.start,
                ph.counts.allowed,
                ph.counts.acceptable,
                ph.counts.outside,
                ph.reaction_s
                    .map_or_else(|| "–".to_owned(), |r| r.to_string()),
                phase_verdict(ph.passed, ph.failed.map(|c| c.check), ph.storage_limited),
            );
        }
    }
    let _ = writeln!(
        out,
        "\n## Storage\n\n| Check | Has | Needs | Passed |\n|---|---|---|---|"
    );
    for c in &e.storage {
        let _ = writeln!(
            out,
            "| {} | {:.3} {} | {:.3} {} | {} |",
            c.id,
            c.value / 1000.0,
            if c.unit == "kW" { "MW" } else { "MWh" },
            c.limit / 1000.0,
            if c.unit == "kW" { "MW" } else { "MWh" },
            if c.passed { "yes" } else { "no" }
        );
    }
    let _ = writeln!(
        out,
        "\n## How it was evaluated\n\n\
         German TSOs, *PQ conditions* v1.05 of 05-July-2024: 2.3.2 periods, 2.3.3 prequalifiable power \
         (MIN of the activation means − MAX of the reservation means), 2.3.4 bands (at least 95 % allowed, \
         none outside), 2.7.1 and 3.1.5 storage. Every number is a dated rule of `pq.toml` and `balancing.toml`.\n\n\
         Simplified: the operating point is 0 MW; aFRR's power change corridor is the band between the \
         previous and the new phase mean; FCR's additional behaviour of 3.1.2 is not rehearsed; the batteries \
         answer in simulation, each from half charge.\n"
    );
    let _ = writeln!(
        out,
        "## Evidence\n\n- seconds: {} rows, `{}`\n- rules: `sha256:{}`\n- scenario: `{}`\n- reserve group: `{}`",
        run.seconds.actual_kw.len(),
        run.digest,
        run.fingerprints.rules,
        run.fingerprints.scenario,
        run.fingerprints.group
    );
    out
}

/// The report's verdict on one phase; a battery at an empty or full storage is said (edge case).
fn phase_verdict(passed: bool, check: Option<&str>, storage_limited: bool) -> String {
    let limit = if storage_limited {
        "; storage at its limit"
    } else {
        ""
    };
    if passed {
        format!("yes{limit}")
    } else {
        format!("no: {}{limit}", check.unwrap_or(""))
    }
}

#[cfg(test)]
mod tests {
    use super::phase_verdict;

    #[test]
    fn the_report_says_when_the_storage_ran_out() {
        assert_eq!(phase_verdict(true, None, false), "yes");
        assert_eq!(phase_verdict(true, None, true), "yes; storage at its limit");
        assert_eq!(
            phase_verdict(false, Some("allowed-share"), true),
            "no: allowed-share; storage at its limit"
        );
    }
}

/// A reserve group to rehearse.
#[derive(Debug, Serialize, ToSchema)]
pub struct GroupView {
    /// Id.
    pub id: String,
    /// Name.
    pub name: String,
    /// Its pool.
    pub pool: String,
    /// Its technical units.
    pub units: Vec<String>,
    /// Rated power of its batteries, MW.
    pub rated_mw: f64,
    /// Usable energy of its batteries, MWh.
    pub energy_mwh: f64,
    /// The most FCR the storage rules allow, whole MW.
    pub fcr_max_mw: f64,
    /// The most aFRR the storage rules allow, whole MW.
    pub afrr_max_mw: f64,
}

/// Whether the portfolio makes its operator a KRITIS operator: a Digitaler Energiedienst above
/// the capacity threshold of BSI-KritisV Anhang 1 Teil 3 Nr. 1.1.2, lower once prequalified for FCR.
#[derive(Debug, Serialize, ToSchema)]
pub struct KritisView {
    /// Installed net capacity of every asset of the portfolio, MW.
    pub capacity_mw: f64,
    /// The threshold, MW (`kritis.threshold`).
    pub threshold_mw: f64,
    /// The threshold once prequalified for FCR, MW (`kritis.threshold-fcr`).
    pub threshold_fcr_mw: f64,
    /// Whether a reserve group is prequalified for FCR.
    pub fcr_prequalified: bool,
    /// Whether the portfolio is above its threshold now.
    pub in_scope: bool,
    /// Whether an FCR prequalification would put it above.
    pub in_scope_with_fcr: bool,
    /// The rule's clause.
    pub clause: String,
}

/// The reserve groups.
#[derive(Debug, Serialize, ToSchema)]
pub struct GroupsView {
    /// Groups with batteries.
    pub groups: Vec<GroupView>,
    /// The KRITIS threshold against the portfolio; none without the rules for the day.
    pub kritis: Option<KritisView>,
}

/// A rehearsal to start.
#[derive(Debug, Deserialize, ToSchema)]
pub struct RehearsalRequest {
    /// The reserve group.
    pub group: String,
    /// `fcr` or `afrr`.
    pub product: String,
    /// The power to prove, MW, whole kW.
    pub mw: f64,
    /// When the programme starts (RFC 3339); default: the next full minute.
    pub start: Option<String>,
}

/// One rehearsal as the journal holds it.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct RehearsalSummary {
    /// Journal sequence number.
    pub seq: u64,
    /// When it was started.
    pub at: String,
    /// Who started it.
    pub by: String,
    /// Reserve group.
    pub group: String,
    /// Its name.
    pub group_name: String,
    /// `fcr` or `afrr`.
    pub product: String,
    /// Claimed power, MW.
    pub mw: f64,
    /// Programme start.
    pub start: String,
    /// Whether it passed.
    pub passed: bool,
    /// Prequalifiable power, positive, MW.
    pub pos_mw: f64,
    /// Prequalifiable power, negative, MW.
    pub neg_mw: f64,
    /// The first failing check.
    pub check: Option<String>,
    /// `sha256:` of the evidence CSV.
    pub digest: String,
}

/// The rehearsals, newest first.
#[derive(Debug, Serialize, ToSchema)]
pub struct RehearsalsView {
    /// Newest first.
    pub rehearsals: Vec<RehearsalSummary>,
}

/// The first failure.
#[derive(Debug, Serialize, ToSchema)]
pub struct FailureView {
    /// 1–9.
    pub phase: Option<usize>,
    /// `positive` or `negative`.
    pub direction: Option<String>,
    /// The check: `outside`, `allowed-share`, `reaction`, `not-reached`, `over-fulfilment`,
    /// `no-power`, `claimed-power`, `fcr-power`, `fcr-energy`, `afrr-energy`, `afrr-pq-energy`.
    pub check: String,
    /// Its value (MW, MWh, s, a count or a share).
    pub value: f64,
    /// Its limit.
    pub limit: f64,
}

/// A storage check.
#[derive(Debug, Serialize, ToSchema)]
pub struct StorageView {
    /// `fcr-power`, `fcr-energy`, `afrr-energy`, `afrr-pq-energy`.
    pub id: String,
    /// What the group has, MW or MWh.
    pub value: f64,
    /// What the conditions ask for.
    pub limit: f64,
    /// `MW` or `MWh`.
    pub unit: String,
    /// value ≥ limit.
    pub passed: bool,
}

/// One phase in one direction.
#[derive(Debug, Serialize, ToSchema)]
pub struct PhaseView {
    /// 1–9.
    pub phase: usize,
    /// `reservation` or `activation`.
    pub kind: String,
    /// Phase start.
    pub start: String,
    /// Mean reserve value, MW.
    pub mean_mw: f64,
    /// Seconds until the power change period ended.
    pub pcp_s: i64,
    /// Half-width of the stationary bands, MW: allowed, acceptable.
    pub allowed_mw: f64,
    /// Acceptable band, MW.
    pub acceptable_mw: f64,
    /// Values within the allowed band.
    pub allowed: u32,
    /// Values in the acceptable band.
    pub acceptable: u32,
    /// Values outside.
    pub outside: u32,
    /// aFRR: the reaction time, s.
    pub reaction_s: Option<i64>,
    /// Activation: the prequalifiable power reached in the power change period.
    pub reached: Option<bool>,
    /// Passed.
    pub passed: bool,
    /// The failing check.
    pub check: Option<String>,
    /// A battery stood at an empty or full storage.
    pub storage_limited: bool,
}

/// One direction.
#[derive(Debug, Serialize, ToSchema)]
pub struct DirectionView {
    /// `positive` or `negative`.
    pub direction: String,
    /// Prequalifiable power, MW.
    pub mw: f64,
    /// Its five phases.
    pub phases: Vec<PhaseView>,
}

/// The seconds for the chart: setpoint and actual reserve value of the group.
#[derive(Debug, Serialize, ToSchema)]
pub struct SeriesView {
    /// First second.
    pub start: String,
    /// 1.
    pub step_s: u32,
    /// Setpoint per second, MW.
    pub setpoint_mw: Vec<f64>,
    /// Actual reserve value per second, MW.
    pub actual_mw: Vec<f64>,
}

/// A rehearsal and its result.
#[derive(Debug, Serialize, ToSchema)]
pub struct RehearsalView {
    /// The record.
    #[serde(flatten)]
    pub summary: RehearsalSummary,
    /// The first failure; none when passed.
    pub failure: Option<FailureView>,
    /// The storage checks.
    pub storage: Vec<StorageView>,
    /// Positive, then negative.
    pub directions: Vec<DirectionView>,
    /// The technical units.
    pub units: Vec<String>,
    /// The seconds.
    pub series: SeriesView,
}

fn direction_name(d: i8) -> String {
    if d > 0 { "positive" } else { "negative" }.to_owned()
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn view(run: &Run, summary: &RehearsalSummary) -> RehearsalView {
    let e = &run.evaluation;
    RehearsalView {
        summary: summary.clone(),
        failure: e.failure.as_ref().map(|f| {
            // Powers and energies in MW and MWh; counts, shares and seconds as they are.
            let scale = match f.check {
                "outside" | "allowed-share" | "reaction" | "programme" => 1.0,
                _ => 1000.0,
            };
            FailureView {
                phase: f.phase.map(|p| p + 1),
                direction: f.direction.map(direction_name),
                check: f.check.to_owned(),
                value: round3(f.value / scale),
                limit: round3(f.limit / scale),
            }
        }),
        storage: e
            .storage
            .iter()
            .map(|c| StorageView {
                id: c.id.to_owned(),
                value: round3(c.value / 1000.0),
                limit: round3(c.limit / 1000.0),
                unit: if c.unit == "kW" { "MW" } else { "MWh" }.to_owned(),
                passed: c.passed,
            })
            .collect(),
        directions: e
            .directions
            .iter()
            .map(|d| DirectionView {
                direction: direction_name(d.direction),
                mw: round3(d.prequalifiable_kw / 1000.0),
                phases: d
                    .phases
                    .iter()
                    .map(|p| PhaseView {
                        phase: p.index + 1,
                        kind: match p.kind {
                            flexpool_pq::PhaseKind::Reservation => "reservation",
                            flexpool_pq::PhaseKind::Activation => "activation",
                        }
                        .to_owned(),
                        start: rfc3339(p.start),
                        mean_mw: round3(p.mean_kw / 1000.0),
                        pcp_s: p.pcp_end - p.start,
                        allowed_mw: round3(p.band_kw.0 / 1000.0),
                        acceptable_mw: round3(p.band_kw.1 / 1000.0),
                        allowed: p.counts.allowed,
                        acceptable: p.counts.acceptable,
                        outside: p.counts.outside,
                        reaction_s: p.reaction_s,
                        reached: p.reached,
                        passed: p.passed,
                        check: p.failed.map(|c| c.check.to_owned()),
                        storage_limited: p.storage_limited,
                    })
                    .collect(),
            })
            .collect(),
        units: run.seconds.units.clone(),
        series: SeriesView {
            start: rfc3339(run.seconds.start),
            step_s: 1,
            setpoint_mw: run
                .seconds
                .setpoint_kw
                .iter()
                .map(|v| round3(v / 1000.0))
                .collect(),
            actual_mw: run
                .seconds
                .actual_kw
                .iter()
                .map(|v| round3(v / 1000.0))
                .collect(),
        },
    }
}

fn inputs_of(pq: &Pq, req: &RehearsalRequest) -> Result<Inputs, Rejection> {
    let product = Product::parse(&req.product)
        .ok_or_else(|| problem(ErrorCode::InvalidRequest, "product must be fcr or afrr"))?;
    let kw = req.mw * 1000.0;
    if !(kw.is_finite() && (1.0..=10_000_000.0).contains(&kw) && (kw - kw.round()).abs() < 1e-6) {
        return Err(problem(
            ErrorCode::InvalidRequest,
            "mw must be a positive power in whole kW",
        ));
    }
    let start = match req.start.as_deref() {
        Some(s) => OffsetDateTime::parse(s, &Rfc3339)
            .map_err(|_| problem(ErrorCode::InvalidRequest, "start must be RFC 3339"))?
            .unix_timestamp(),
        None => (pq.telemetry.now() / 60 + 1) * 60,
    };
    Ok(Inputs {
        group: req.group.clone(),
        product,
        kw: kw.round() as i64,
        start,
        round_trip: pq.round_trip_percent,
    })
}

/// Starts a PQ rehearsal of a reserve group in the sandbox and journals it. A person decides: no
/// MCP tool (032-pq-evidence/SR-001).
#[utoipa::path(post, path = "/api/v1/pq/rehearsals", tag = "pq", request_body = RehearsalRequest,
    responses((status = 201, description = "Rehearsed and journaled", body = RehearsalView),
              (status = 400, description = "Bad product, power or start", body = crate::ProblemSchema),
              (status = 404, description = "Unknown reserve group", body = crate::ProblemSchema),
              (status = 409, description = "Not the sandbox, no batteries or no test rules for the day", body = crate::ProblemSchema),
              (status = 415, description = "Body is not JSON", body = crate::ProblemSchema)))]
async fn start(
    State(pq): State<Arc<Pq>>,
    identity: Option<Extension<Identity>>,
    Json(req): Json<RehearsalRequest>,
) -> Response {
    let inputs = match inputs_of(&pq, &req) {
        Ok(i) => i,
        Err(r) => return *r,
    };
    let by = who(identity);
    let p = Arc::clone(&pq);
    match tokio::task::spawn_blocking(move || p.start(inputs, &by)).await {
        Ok(Ok(v)) => (StatusCode::CREATED, Json(v)).into_response(),
        Ok(Err(r)) => *r,
        Err(_) => *problem(ErrorCode::Internal, "the rehearsal failed"),
    }
}

/// The PQ rehearsals in the journal, newest first.
#[utoipa::path(get, path = "/api/v1/pq/rehearsals", tag = "pq",
    responses((status = 200, description = "Rehearsals", body = RehearsalsView)),
    extensions(("x-mcp" = json!({"tool": "list_pq_rehearsals", "level": "read"}))))]
async fn list(State(pq): State<Arc<Pq>>) -> Response {
    Json(RehearsalsView {
        rehearsals: pq.list(),
    })
    .into_response()
}

/// The reserve groups that can rehearse, the most each may claim, and the portfolio against the
/// KRITIS thresholds.
#[utoipa::path(get, path = "/api/v1/pq/groups", tag = "pq",
    responses((status = 200, description = "Reserve groups with batteries", body = GroupsView)))]
async fn groups(State(pq): State<Arc<Pq>>) -> Response {
    Json(GroupsView {
        groups: pq.groups(),
        kritis: pq.kritis(),
    })
    .into_response()
}

async fn recomputed<T>(
    pq: Arc<Pq>,
    seq: u64,
    f: impl FnOnce(&Run, &RehearsalSummary) -> T + Send + 'static,
) -> Result<T, Rejection>
where
    T: Send + 'static,
{
    match tokio::task::spawn_blocking(move || pq.recompute(seq).map(|(run, s)| f(&run, &s))).await {
        Ok(r) => r,
        Err(_) => Err(problem(ErrorCode::Internal, "the recomputation failed")),
    }
}

/// One rehearsal, recomputed from its record.
#[utoipa::path(get, path = "/api/v1/pq/rehearsals/{seq}", tag = "pq",
    params(("seq" = u64, Path, description = "Journal sequence number")),
    responses((status = 200, description = "The rehearsal", body = RehearsalView),
              (status = 404, description = "No such rehearsal", body = crate::ProblemSchema),
              (status = 409, description = "It no longer recomputes: names what changed", body = crate::ProblemSchema)))]
async fn one(State(pq): State<Arc<Pq>>, Path(seq): Path<u64>) -> Response {
    match recomputed(pq, seq, view).await {
        Ok(v) => Json(v).into_response(),
        Err(r) => *r,
    }
}

/// The 1-second evidence of a rehearsal as CSV, served only when it recomputes to the recorded
/// digest (032-pq-evidence/SR-003).
#[utoipa::path(get, path = "/api/v1/pq/rehearsals/{seq}/evidence.csv", tag = "pq",
    params(("seq" = u64, Path, description = "Journal sequence number")),
    responses((status = 200, description = "One row per second", content_type = "text/csv", body = String),
              (status = 404, description = "No such rehearsal", body = crate::ProblemSchema),
              (status = 409, description = "It no longer recomputes: names what changed", body = crate::ProblemSchema)))]
async fn evidence(State(pq): State<Arc<Pq>>, Path(seq): Path<u64>) -> Response {
    let file = |run: &Run, s: &RehearsalSummary| {
        (
            format!(
                "pq-{}-{}-{}.csv",
                run.inputs.group,
                run.inputs.product.name(),
                s.seq
            ),
            run.csv.clone(),
            run.digest.clone(),
        )
    };
    match recomputed(pq, seq, file).await {
        Ok((name, body, digest)) => (
            [
                (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_owned()),
                (
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"{name}\""),
                ),
                (header::ETAG, format!("\"{digest}\"")),
            ],
            body,
        )
            .into_response(),
        Err(r) => *r,
    }
}

/// The report of a rehearsal as Markdown, served only when it recomputes (032-pq-evidence/SR-003).
#[utoipa::path(get, path = "/api/v1/pq/rehearsals/{seq}/report.md", tag = "pq",
    params(("seq" = u64, Path, description = "Journal sequence number")),
    responses((status = 200, description = "The report", content_type = "text/markdown", body = String),
              (status = 404, description = "No such rehearsal", body = crate::ProblemSchema),
              (status = 409, description = "It no longer recomputes: names what changed", body = crate::ProblemSchema)))]
async fn report_md(State(pq): State<Arc<Pq>>, Path(seq): Path<u64>) -> Response {
    let file = |run: &Run, s: &RehearsalSummary| {
        (
            format!(
                "pq-{}-{}-{}.md",
                run.inputs.group,
                run.inputs.product.name(),
                s.seq
            ),
            report(run, s),
        )
    };
    match recomputed(pq, seq, file).await {
        Ok((name, body)) => (
            [
                (
                    header::CONTENT_TYPE,
                    "text/markdown; charset=utf-8".to_owned(),
                ),
                (
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"{name}\""),
                ),
            ],
            body,
        )
            .into_response(),
        Err(r) => *r,
    }
}

/// The routes.
pub fn routes(pq: Arc<Pq>) -> Router {
    Router::new()
        .route("/api/v1/pq/groups", get(groups))
        .route("/api/v1/pq/rehearsals", get(list).post(start))
        .route("/api/v1/pq/rehearsals/{seq}", get(one))
        .route("/api/v1/pq/rehearsals/{seq}/evidence.csv", get(evidence))
        .route("/api/v1/pq/rehearsals/{seq}/report.md", get(report_md))
        .with_state(pq)
}

#[derive(utoipa::OpenApi)]
#[openapi(paths(start, list, groups, one, evidence, report_md),
    components(schemas(GroupView, GroupsView, KritisView, RehearsalRequest, RehearsalSummary, RehearsalsView, FailureView, StorageView, PhaseView, DirectionView, SeriesView, RehearsalView)),
    tags((name = "pq", description = "Rehearsals of the TSOs' prequalification operating test on the sandbox, with 1-second evidence recomputed from the journal.")))]
pub(crate) struct PqDoc;
