//! The trading controls, documented from what runs (029, REMIT Art. 5a, R7).
//!
//! Every control between the plan and the market, derived from the objects the pre-trade checks
//! read — `plan::Settings`, the rule book, the journal, the pager and the access configuration —
//! so the document cannot claim a limit the checks do not enforce (029-trading-controls/SR-002). Values are typed
//! settings; a secret is only ever `configured` or `not set` (029-trading-controls/SR-001). The words are the
//! desk's: this module returns ids, values and the tests that prove each control.

use serde::Serialize;
use sha2::{Digest as _, Sha256};
use time::Date;
use utoipa::ToSchema;

use flexpool_rules::RuleBook;
use flexpool_service::auth::AuthConfig;

/// What a secret setting shows when set.
pub const CONFIGURED: &str = "configured";
/// What an unset setting shows.
pub const NOT_SET: &str = "not set";

/// The access configuration, as the controls show it: no token hash, only how many.
#[derive(Debug, Clone, Default)]
pub struct Access {
    /// Accepted bearer tokens.
    pub tokens: usize,
    /// Peers trusted without a token.
    pub trusted: Vec<String>,
    /// The authenticating proxy's identity header.
    pub proxy_header: Option<String>,
    /// Host names answered to.
    pub allowed_hosts: Vec<String>,
}

impl Access {
    /// From the daemon's authentication.
    #[must_use]
    pub fn of(auth: &AuthConfig) -> Self {
        Self {
            tokens: auth.token_hashes.len(),
            trusted: auth.trusted.iter().map(ToString::to_string).collect(),
            proxy_header: auth.proxy_user_header.as_ref().map(ToString::to_string),
            allowed_hosts: auth.allowed_hosts.clone().unwrap_or_default(),
        }
    }
}

/// Where a control sits between the plan and the market.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ControlGroup {
    /// What the plan is allowed to propose.
    Algorithm,
    /// Checked before a release, in the release's critical section.
    PreTrade,
    /// Stops trading and withdraws what can be withdrawn.
    KillSwitch,
    /// Who may release.
    Release,
    /// What is watched while the day is delivered.
    Monitoring,
    /// What is kept and can be shown.
    Records,
    /// Who may reach the daemon.
    Access,
}

/// Whether a control acts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ControlStatus {
    /// Configured off: the settings say what would put it in force.
    Gap,
    /// Acting on every release.
    InForce,
}

/// One setting a control depends on, with its current value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct SettingView {
    /// The configuration key or rule id.
    pub key: String,
    /// Its value now; a secret is `configured` or `not set`.
    pub value: String,
}

/// One control.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ControlView {
    /// Stable id, e.g. `order-size`; the desk words it.
    pub id: &'static str,
    /// Where it sits.
    pub group: ControlGroup,
    /// In force, or a gap.
    pub status: ControlStatus,
    /// The settings and rules it depends on.
    pub settings: Vec<SettingView>,
    /// Tests in this repository that prove it.
    pub evidence: Vec<&'static str>,
}

/// What the plan may choose from.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AlgorithmView {
    /// Forecast models.
    pub models: Vec<&'static str>,
    /// Risk settings.
    pub risks: Vec<String>,
    /// The rule packs' fingerprint (`sha256:…`).
    pub rules: String,
}

/// Every control, gaps first, with their fingerprint.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ControlsView {
    /// flexpool's version.
    pub version: &'static str,
    /// Scenario mode: the controls of a sandbox.
    pub sandbox: bool,
    /// The delivery day whose rules apply.
    pub day: String,
    /// SHA-256 over every control's id, status and values and the algorithm (`sha256:…`): equal
    /// on every read until a control changes; recorded with each release (029-trading-controls/SR-003).
    pub fingerprint: String,
    /// What the plan may choose from.
    pub algorithm: AlgorithmView,
    /// The controls, gaps first.
    pub controls: Vec<ControlView>,
}

/// What the controls are derived from.
pub struct Inputs<'a> {
    /// The plan's and the book's settings — the ones the checks read.
    pub settings: crate::plan::Settings,
    /// The rule book the plan and the checks read.
    pub rules: &'a RuleBook,
    /// The rule packs' fingerprint.
    pub rules_fingerprint: &'a str,
    /// The delivery day.
    pub day: Date,
    /// The journal is a file.
    pub journal: bool,
    /// Paging receivers and the highest priority paged.
    pub paging: (usize, u8),
    /// The access configuration.
    pub access: &'a Access,
    /// Scenario mode.
    pub sandbox: bool,
}

fn set(key: &str, value: impl ToString) -> SettingView {
    SettingView {
        key: key.to_owned(),
        value: value.to_string(),
    }
}

fn secret(key: &str, configured: bool) -> SettingView {
    set(key, if configured { CONFIGURED } else { NOT_SET })
}

fn listed(values: &[String]) -> String {
    if values.is_empty() {
        NOT_SET.to_owned()
    } else {
        values.join(",")
    }
}

/// Every control for `inputs`, gaps first.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "one list of controls, read top to bottom"
)]
pub fn controls(inputs: &Inputs<'_>) -> ControlsView {
    let s = inputs.settings;
    let day = inputs.day;
    let rule = |id: &str| -> SettingView {
        inputs.rules.entry(id, day).map_or_else(
            |_| set(id, NOT_SET),
            |e| set(id, format!("{} ({})", value_text(&e.value), e.source)),
        )
    };
    let in_force = |ok: bool| {
        if ok {
            ControlStatus::InForce
        } else {
            ControlStatus::Gap
        }
    };
    let price = inputs.rules.da_price_limits(day).is_ok();
    let gate = inputs.rules.gate("da.gate", day).is_ok();
    let balancing = inputs.rules.share("fcr.battery-share", day).is_ok();
    let units = inputs.rules.da_mtu(day).is_ok()
        && inputs.rules.entry("da.volume-granularity", day).is_ok();
    let mut list = vec![
        ControlView {
            id: "plan-parameters",
            group: ControlGroup::Algorithm,
            status: ControlStatus::InForce,
            settings: vec![
                set("plan.round_trip_percent", s.round_trip_percent),
                set("plan.cycle_cost", s.cycle_cost),
                set("plan.ida_min_gain_eur", s.ida_min_gain_eur),
            ],
            evidence: vec![
                "sr_004_plan_settings_are_validated",
                "sr_004_the_plan_before_the_gate_stays_within_limits",
            ],
        },
        ControlView {
            id: "order-size",
            group: ControlGroup::PreTrade,
            // 0 still caps every order at its pool's rated power.
            status: ControlStatus::InForce,
            settings: vec![set("book.max_order_mw", s.max_order_mw)],
            evidence: vec!["sr_004_order_size_is_a_hard_limit"],
        },
        ControlView {
            id: "members",
            group: ControlGroup::PreTrade,
            // The plan plans on the battery every member can carry its share of; this proves it (048).
            status: ControlStatus::InForce,
            settings: vec![set("plan.round_trip_percent", s.round_trip_percent)],
            evidence: vec![
                "members_sr_001_the_plan_never_promises_more_than_the_batteries",
                "sr_001_every_schedule_of_the_shared_battery_has_a_split",
            ],
        },
        ControlView {
            id: "reserve-power",
            group: ControlGroup::PreTrade,
            // Prequalification secures the reserve against the loss of the largest unit.
            status: in_force(s.reserve_n_minus_1 && balancing),
            settings: vec![
                set(
                    "plan.reserve_n_minus_1",
                    if s.reserve_n_minus_1 { "on" } else { "off" },
                ),
                rule("fcr.battery-share"),
                rule("fcr.endurance"),
                rule("afrr.endurance"),
            ],
            evidence: vec![
                "balancing_sr_002_offered_before_the_gates_within_the_checks",
                "balancing_bids_are_whole_mw_within_the_offer_and_priced_from_their_cost",
            ],
        },
        ControlView {
            id: "day-buy",
            group: ControlGroup::PreTrade,
            status: in_force(s.max_day_buy_eur > 0),
            settings: vec![set("book.max_day_buy_eur", s.max_day_buy_eur)],
            evidence: vec![
                "sr_002_limits_and_the_gate_refuse",
                "ida_sr_002_the_purchase_limit_counts_every_auction",
            ],
        },
        ControlView {
            id: "price-limits",
            group: ControlGroup::PreTrade,
            status: in_force(price),
            // The intraday auctions have their own range (030); without it there are none, so no gap.
            settings: vec![
                rule("da.price-limits"),
                rule("ida.price-limits"),
                rule("afrr.energy-price-limits"),
            ],
            evidence: vec![
                "sr_002_limits_and_the_gate_refuse",
                "ida_sr_002_offered_after_the_results_and_refused_without_them",
            ],
        },
        ControlView {
            id: "units",
            group: ControlGroup::PreTrade,
            status: in_force(units),
            settings: vec![
                rule("da.mtu"),
                rule("da.volume-granularity"),
                rule("ida3.delivery"),
                rule("balancing.product"),
                rule("balancing.volume-granularity"),
            ],
            evidence: vec![
                "sr_002_limits_and_the_gate_refuse",
                "ida_sr_002_the_third_auction_trades_only_from_noon",
                "balancing_sr_002_offered_before_the_gates_within_the_checks",
            ],
        },
        ControlView {
            id: "gate",
            group: ControlGroup::PreTrade,
            status: in_force(gate),
            settings: vec![
                rule("fcr.gate"),
                rule("afrr.gate"),
                rule("da.gate"),
                rule("ida1.gate"),
                rule("ida2.gate"),
                rule("ida3.gate"),
            ],
            evidence: vec![
                "sr_002_limits_and_the_gate_refuse",
                "balancing_sr_002_the_halt_and_the_gates_refuse",
                "ida_sr_002_offered_after_the_results_and_refused_without_them",
            ],
        },
        ControlView {
            id: "kill-switch",
            group: ControlGroup::KillSwitch,
            status: ControlStatus::InForce,
            settings: Vec::new(),
            evidence: vec![
                "sr_002_the_kill_switch_withdraws_and_refuses",
                "ida_sr_003_a_halt_withdraws_every_open_release",
                "balancing_sr_004_replayed_withdrawn_and_restored",
            ],
        },
        ControlView {
            id: "person-release",
            group: ControlGroup::Release,
            status: ControlStatus::InForce,
            settings: Vec::new(),
            evidence: vec![
                "sr_003_release_is_journaled_and_becomes_the_position",
                "mcp_serves_the_declared_read_tools_only",
                "ida_sr_001_the_release_is_authenticated_and_no_tool",
                "balancing_sr_001_the_release_is_authenticated_and_no_tool",
            ],
        },
        ControlView {
            id: "alarms",
            group: ControlGroup::Monitoring,
            status: ControlStatus::InForce,
            settings: Vec::new(),
            evidence: vec![
                "delivery_sr_003_a_tripped_battery_raises_the_deviation_alarm",
                "imbalance_sr_003_the_trip_is_seen_within_a_minute_with_bounded_proposals",
            ],
        },
        ControlView {
            id: "paging",
            group: ControlGroup::Monitoring,
            status: in_force(inputs.paging.0 > 0),
            // The priority matters only with receivers; without, there is no pager to ask.
            settings: if inputs.paging.0 > 0 {
                vec![
                    secret("alarms.webhooks", true),
                    set("alarms.webhook_priority", inputs.paging.1),
                ]
            } else {
                vec![secret("alarms.webhooks", false)]
            },
            evidence: vec!["sr_006_a_p1_alarm_is_paged_as_a_signed_cloudevent"],
        },
        ControlView {
            id: "journal",
            group: ControlGroup::Records,
            status: in_force(inputs.journal),
            settings: vec![set(
                "journal.path",
                if inputs.journal { "file" } else { NOT_SET },
            )],
            evidence: vec![
                "sr_002_a_tampered_journal_stops_the_daemon",
                "sr_003_004_a_release_survives_a_restart_with_its_routes",
            ],
        },
        ControlView {
            id: "decision-record",
            group: ControlGroup::Records,
            status: ControlStatus::InForce,
            settings: Vec::new(),
            evidence: vec![
                "explanation_sr_003_releases_replay_from_the_record_alone",
                "balancing_sr_004_replayed_withdrawn_and_restored",
            ],
        },
        ControlView {
            id: "authentication",
            group: ControlGroup::Access,
            status: ControlStatus::InForce,
            settings: vec![
                // Only whether tokens exist: a hash is a secret (029-trading-controls/SR-001).
                secret("auth.token_hashes", inputs.access.tokens > 0),
                set("auth.trusted_networks", listed(&inputs.access.trusted)),
                set(
                    "auth.proxy_user_header",
                    inputs.access.proxy_header.as_deref().unwrap_or(NOT_SET),
                ),
                set("http.allowed_hosts", listed(&inputs.access.allowed_hosts)),
            ],
            evidence: vec![
                "sr_001_remote_requests_need_a_valid_token",
                "sr_003_forwarded_requests_are_remote_unless_the_proxy_vouches",
            ],
        },
    ];
    list.sort_by_key(|c| (c.status, c.group));
    let algorithm = AlgorithmView {
        models: flexpool_forecast::Model::ALL
            .iter()
            .map(|m| m.name())
            .collect(),
        risks: flexpool_plan::Risk::ALL
            .iter()
            .map(|r| {
                serde_json::to_value(r)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default()
            })
            .collect(),
        rules: format!("sha256:{}", inputs.rules_fingerprint),
    };
    ControlsView {
        version: env!("CARGO_PKG_VERSION"),
        sandbox: inputs.sandbox,
        day: day.to_string(),
        fingerprint: fingerprint(&list, &algorithm),
        algorithm,
        controls: list,
    }
}

/// SHA-256 over the controls and the algorithm, one line each (R4): not the time, not the halt.
fn fingerprint(controls: &[ControlView], algorithm: &AlgorithmView) -> String {
    let mut lines: Vec<String> = controls
        .iter()
        .map(|c| {
            let settings: Vec<String> = c
                .settings
                .iter()
                .map(|s| format!("{}={}", s.key, s.value))
                .collect();
            format!("{}|{:?}|{}", c.id, c.status, settings.join("|"))
        })
        .collect();
    lines.push(format!(
        "algorithm|{}|{}|{}",
        algorithm.models.join(","),
        algorithm.risks.join(","),
        algorithm.rules
    ));
    lines.sort();
    let mut h = Sha256::new();
    for l in &lines {
        h.update(l.as_bytes());
        h.update(b"\n");
    }
    format!("sha256:{}", hex(&h.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// A rule's value as a reader writes it: `15 min`, `12:00 Europe/Berlin, the day before`,
/// `-500 … 4000 EUR/MWh`, `step 0.1`.
fn value_text(v: &flexpool_rules::Value) -> String {
    use flexpool_rules::Value;
    match v {
        Value::Minutes(m) => format!("{m} min"),
        Value::Gate {
            local_time,
            day_offset,
        } => {
            let day = match day_offset {
                0 => "the delivery day".to_owned(),
                -1 => "the day before".to_owned(),
                d => format!("{d} days"),
            };
            format!(
                "{:02}:{:02} Europe/Berlin, {day}",
                local_time.hour(),
                local_time.minute()
            )
        }
        Value::PriceRange { min, max } => {
            format!("{} … {} EUR/MWh", min.value(), max.value())
        }
        Value::Step(g) => format!("step {}", g.step()),
        Value::Seconds(s) if s % 3600 == 0 => format!("{} h", s / 3600),
        Value::Seconds(s) if s % 60 == 0 => format!("{} min", s / 60),
        Value::Seconds(s) => format!("{s} s"),
        Value::Share(x) => format!(
            "{} %",
            (*x * rust_decimal::Decimal::ONE_HUNDRED).normalize()
        ),
        Value::Pricing(p) => match p {
            flexpool_rules::Pricing::PayAsCleared => "pay-as-cleared".to_owned(),
            flexpool_rules::Pricing::PayAsBid => "pay-as-bid".to_owned(),
        },
        other => format!("{other:?}"),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "tests fail loudly")]
mod tests {
    use super::*;

    fn view(paging: (usize, u8), tokens: usize) -> ControlsView {
        let rules = RuleBook::bundled().unwrap();
        let access = Access {
            tokens,
            ..Access::default()
        };
        controls(&Inputs {
            settings: crate::plan::Settings::default(),
            rules: &rules,
            rules_fingerprint: "sha256:00",
            day: time::macros::date!(2025 - 10 - 02),
            journal: true,
            paging,
            access: &access,
            sandbox: false,
        })
    }

    fn values(v: &ControlsView, id: &str) -> Vec<(String, String)> {
        v.controls
            .iter()
            .find(|c| c.id == id)
            .unwrap()
            .settings
            .iter()
            .map(|s| (s.key.clone(), s.value.clone()))
            .collect()
    }

    /// 029-trading-controls/SR-001: paging receivers and tokens read `configured`, never their URLs
    /// or hashes (the controls are not even given them); without receivers no priority is shown.
    #[test]
    fn sr_001_receivers_and_tokens_read_only_configured() {
        let on = view((2, 3), 1);
        assert_eq!(
            values(&on, "paging"),
            [
                ("alarms.webhooks".into(), CONFIGURED.into()),
                ("alarms.webhook_priority".into(), "3".into()),
            ]
        );
        assert_eq!(values(&on, "authentication")[0].1, CONFIGURED);
        let off = view((0, 2), 0);
        assert_eq!(
            values(&off, "paging"),
            [("alarms.webhooks".into(), NOT_SET.into())]
        );
        assert_eq!(values(&off, "authentication")[0].1, NOT_SET);
        assert_ne!(on.fingerprint, off.fingerprint);
    }
}
