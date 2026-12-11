# Threat model

flexpool will control assets and trade on markets; its threat model grows with each feature.
This summary lists the security requirements in force and their status, per feature. Tests name
them as `<feature>/SR-###`; the full models live with each feature's specification.

**Scope of this release:** the `flexpoold` daemon (open health check; the API, the sandbox clock,
the portfolio and telemetry for trusted networks, bearer tokens or a trusted proxy), its
configuration, the CLI, scenario, data, portfolio and edge files, the read-only device adapters,
the alarm journal and the outgoing webhooks, the rule packs, the desk, the build and the container
image; and the real-time core `flexrtd` in the sandbox (its status page and manual setpoint behind
its own authentication, its signed journal and 1-second archive, the signed conduit to `flexpoold`).

## Daemon, configuration and build (`workspace/`)

| Id | Requirement | Status | Evidence |
|---|---|---|---|
| SR-001 | Secret-marked settings never appear in `check-config` output, `Debug` output or logs | Control | `crates/flexpool-service/tests/it/main.rs` `sr_001_*` |
| SR-002 | Error responses are problem documents with a closed code and no internal detail; detail is logged with the request id | Control | `services/flexpoold/tests/it/main.rs` `sr_002_*` |
| SR-003 | Body size, header size, header-read time, request time and in-flight requests are bounded | Control | `services/flexpoold/tests/it/main.rs` `sr_003_*` |
| SR-004 | The compose file publishes the daemon on loopback only; the default listen address is loopback | Control | `deploy/compose.yaml`, `defaults_resolve_and_listen_is_loopback` |
| SR-005 | Locked builds, dependency policy gate, actions pinned by commit, images by digest, non-root image without a shell | Control | `deny.toml`, `cargo xtask check-pins`, CI `image` job; recorded `cargo deny` runs for the 0.9 train, cloudevents-kit and entsoe (`038`/`039`/`041` `security/records/`) |

## Sandbox and rules (`market-replay/`)

| Area | Requirement | Status | Evidence |
|---|---|---|---|
| Sandbox | Clock and replay routes exist only in scenario mode; scenario mode refuses a non-loopback address unless `sandbox.allow_remote = true`; every response is marked `x-flexpool-sandbox: true` | Control | `sr_001_*` in `services/flexpoold/tests/it/main.rs` |
| Market data | Imports refuse gaps, duplicates, misaligned intervals and out-of-limit prices with line numbers; nothing is interpolated | Control | `sr_002_*` in `crates/flexpool-sim/tests/it/main.rs` |
| Scenario files | Data files must stay inside the scenario's directory (symlinks included) and be ≤ 16 MiB | Control | `sr_003_data_paths_are_contained_and_capped` |
| ENTSO-E documents | An A44 file is read by entsoe's bounded reader (no `DOCTYPE`, no entities) and passes every check of the strict CSV | Control | `041-entsoe-prices/SR-001`, `SR-002`: `a44_*` in `crates/flexpool-sim/tests/it/main.rs` |
| Wrong auction | One auction per file, by contract type and sequence (`auction`: `sdac` by default, `exaa`, and `ida1` to `ida3` each in its own file), at its market time unit and price range; series never merged; an intraday auction held in part is refused | Control | `041-entsoe-prices/SR-003`, `045-intraday-auctions/SR-006`: `a44_auctions_are_never_merged`, `a_scenario_takes_an_a44_file_and_its_auction` |
| Platform token | No flexpool binary reads, prints or writes the Transparency Platform token; `prices url` prints the request and a `curl` line with `$ENTSOE_TOKEN` for the shell | Control | `041-entsoe-prices/SR-004`: `prices_url_prints_the_request_and_never_a_token` |
| Rule packs | Every rule cites a registered source with title, URL and date; overlapping validity is refused; unverified sources are listed | Control | `cargo xtask check-citations`, `sr_004_*` in `crates/flexpool-rules/tests/it/main.rs` |

## Desk (`desk-shell/`)

| Area | Requirement | Status | Evidence |
|---|---|---|---|
| Desk rendering | Daemon text is rendered as text only (guarded); CSP `script-src 'self'` | Control | desk e2e "rendered as text", `npm run guards` |
| Cross-site requests | The clock accepts only JSON (415 otherwise); no response grants CORS | Control | `sr_002_text_plain_cannot_move_the_clock`, `sr_002_no_cors_permission_on_any_response` |
| Framing and sniffing | CSP `frame-ancestors 'none'`, `X-Frame-Options: DENY`, `nosniff`, `no-referrer` on desk responses | Control | `sr_003_desk_responses_carry_security_headers` |
| Desk dependencies | Exact versions, committed lockfile, `npm ci` in the gate | Control | `npm run guards` |
| Static files | Only the desk directory is served | Control | `sr_005_traversal_never_reaches_files_outside_the_desk` |

## Portfolio and access (`portfolio/`)

| Area | Requirement | Status | Evidence |
|---|---|---|---|
| Remote access | Peers outside `auth.trusted_networks` (default loopback) need a bearer token or a trusted proxy's identity header, else 401 without data; the daemon refuses a non-loopback listen with neither tokens nor explicit trusted networks | Control | `sr_001_*` in `services/flexpoold/tests/it/main.rs` (`mod portfolio`) |
| Tokens | Only SHA-256 hashes are configured, as secrets; compared in constant time; the `Authorization` header never reaches the log | Control | `sr_002_*` in `services/flexpoold/tests/it/main.rs` (`mod portfolio`) |
| Forwarded requests | A loopback request with `Forwarded`, `X-Forwarded-For` or `X-Real-IP` counts as remote unless the configured proxy header vouches for it | Control | `sr_003_*` in `services/flexpoold/tests/it/main.rs` (`mod portfolio`) |
| Portfolio files | Unknown references, duplicates, invalid MaLo/SR-ID/TR-ID, non-positive power, batteries without energy and over-allocated slices are refused with file and line; files ≤ 64 MiB; a broken portfolio stops the daemon | Control | `sr_004_*` in `crates/flexpool-portfolio/tests/it/main.rs` and `services/flexpoold/tests/it/main.rs` |
| Asset queries | Page size ≤ 500 and search text ≤ 64 characters, else 400 | Control | `sr_005_*` in `services/flexpoold/tests/it/main.rs` (`mod portfolio`) |
| DNS rebinding | Only hosts in `http.allowed_hosts` are answered; cross-site state-changing requests are refused | Control | `a_foreign_host_or_a_cross_site_write_is_refused` |

## Asset edge (`asset-edge/`)

| Area | Requirement | Status | Evidence |
|---|---|---|---|
| Plant control | Adapters never write a Modbus register or send an IEC 104 command other than general interrogation; no such code path exists | Control | `sr_001_*` in `crates/flexpool-adapters/tests/it/main.rs` (recording device and station) |
| Spoofed or faulty values | Power beyond 1.1 × rated, SoC outside 0–100 % and source-invalid values are invalid and never in a total | Control | `sr_002_*` in `crates/flexpool-telemetry/tests/it/main.rs`, `sr_001_iec104_*` |
| Floods | Per asset at most 900 recent values and 192 quarters; undeclared IEC 104 addresses counted and dropped | Control | `sr_003_*` in `crates/flexpool-telemetry` and `crates/flexpool-adapters` tests |
| Reconnect storms | Backoff 1 s → 60 s with jitter per connection (SunSpec ±20 %, IEC 104 the kit's equal jitter, up to half of each wait); a failing device never delays another | Control | `sr_004_*` in `crates/flexpool-adapters/tests/it/main.rs` |
| Telemetry disclosure | Telemetry and connections need the portfolio's authentication (household curves are personal data) | Control | `sr_005_*` in `services/flexpoold/tests/it/main.rs` |
| Edge file | Unknown assets, duplicate addresses, bad ports and points are refused with their line; the daemon does not start; no API takes an address | Control | `sr_006_*` in `crates/flexpool-portfolio` and `services/flexpoold` tests |

IEC 104 and Modbus TCP run without TLS in this release: values from the site network are only as
trustworthy as that network (plausibility limits catch the implausible, not the subtly wrong). TLS
(IEC 62351-3) arrives with the first production site.

## Alarms (`alarms/`)

| Area | Requirement | Status | Evidence |
|---|---|---|---|
| Cross-site actions | Every state-changing route takes JSON only (415 otherwise); no response grants CORS; GETs change nothing | Control | `sr_001_*` in `services/flexpoold/tests/it/main.rs` (`mod alarms_api`) |
| Journal | Records chained by SHA-256; any altered, removed, inserted or reordered line is named; the daemon refuses to start on it | Control | `sr_002_*` in `crates/flexpool-alarms` and `services/flexpoold` tests |
| Attribution | Alarm routes need the daemon's authentication; every action records the caller (proxy user, token fingerprint, local address) | Control | `sr_003_*` in `services/flexpoold/tests/it/main.rs` |
| Shelving | A reason, at most 8 h, journaled, automatic return | Control | `sr_004_*` in `crates/flexpool-alarms` and `services/flexpoold` tests |
| Webhooks | HTTPS only (loopback excepted), from configuration only, no redirects, nothing from the sandbox | Control | `sr_005_*` in `services/flexpoold/tests/it/main.rs` |
| Event forgery | Standard Webhooks signatures over id, timestamp and body; the secret is redacted | Control | `sr_006_*` in `services/flexpoold/tests/it/main.rs` |
| Floods | One alarm per cause; journal memory ≤ 50,000 records; delivery queue ≤ 1,000 | Control | `sr_007_*` in `crates/flexpool-alarms` and `services/flexpoold` tests |
| Text | Notes and reasons bounded, no control characters, rendered as text | Control | `sr_008_*`, desk e2e "Übergabe" |

The journal is tamper-evident, not tamper-proof: someone who can rewrite the whole file can rebuild
the chain. Anchoring the head elsewhere (a second host, the decision record) arrives with the database.

## Forecast (`forecast/`)

| Area | Requirement | Status | Evidence |
|---|---|---|---|
| Look-ahead and backdating | Built-ins read only the bitemporal view at their issue time; the issue time is the server's; the board takes every forecast as of 30 minutes before the gate, and one issued later is shown as late and never scored | Control | `sr_001_*`; `040-energybench/SR-003`: `a_late_submission_is_never_scored` |
| Malformed submissions | The day's interval count, nine finite non-decreasing deciles within the price limits, a day within a week; the first bad interval named | Control | `sr_002_*` in `services/flexpoold/tests/it/main.rs` |
| Impersonation | Built-in names refused; a model belongs to its first submitter; every version records who submitted it | Control | `sr_003_*` in `services/flexpoold/tests/it/main.rs` |
| Memory and ensemble capture | At most 20 external models, 3 per submitter (no submitter outvotes the five built-in models in the ensemble's median, the plan's default), 5 versions per model and day | Control | `sr_004_the_store_is_bounded` (`040-energybench/SR-002`) |
| Planner starvation | The backtest plans every model once per day, risk and clock instant, one solve at a time; choosing another model is a cache hit | Control | `040-energybench/SR-001`: `sr_003_committed_at_the_gate_and_judged_after_publication` |
| What-if on the timeline | A what-if without a unit is still a solve: it waits for the one-solve permit, and the desk asks once per change of pool, model, risk or change, never per poll; the variant is solved on copies and drawn dashed and named | Control | `042-zeitstrahl-lanes/SR-001`: `zeitstrahl_sr_001_a_what_if_without_a_unit_holds_the_one_solve_permit`; `SR-002`: `zeitstrahl_sr_002_a_what_if_without_a_unit_names_the_largest_change` |
| Access | The daemon's authentication; submissions as JSON only | Control | `sr_005_*` in `services/flexpoold/tests/it/main.rs` |

Scores compare models; they do not make a model's forecast safe to trade on. External forecasts live in
memory and are lost on restart.

## Plan (`plan/`)

| Area | Requirement | Status | Evidence |
|---|---|---|---|
| Disclosure | The plan (reservation prices) needs the daemon's authentication; 401 carries no plan data | Control | `sr_001_*` in `services/flexpoold/tests/it/main.rs` (`mod plan_api`) |
| Exhaustion | Three risk settings, days within a week, a cache per day, model, risk and issue time, one solve at a time, a deterministic iteration bound | Control | `sr_002_*` in `services/flexpoold/tests/it/main.rs` |
| Hindsight | Plans only from the forecast and prices known at its issue time; the gate plan from the gate on; execution and perfect foresight only on published prices | Control | `sr_003_*` in `crates/flexpool-plan` and `services/flexpoold` tests |
| Out of bounds | A solved problem only; power, energy and price limits checked on every plan; settings validated at start | Control | `sr_004_*` in `crates/flexpool-plan` and `services/flexpoold` tests |
| Solver supply | Clarabel pinned in `Cargo.lock`, cargo-deny advisories, bans and licences, no native build | Control | `just deny` |

The plan is advice on paper. Once orders are real (`#venue`), every order is journaled before it
leaves and limits are re-checked at the boundary.

## Book (`book/`)

| Area | Requirement | Status | Evidence |
|---|---|---|---|
| Forged release | Book routes need the daemon's authentication; actions JSON only, same origin | Control | `sr_001_*` in `services/flexpoold/tests/it/main.rs` (`mod book_api`) |
| Check bypass | Halt, gate and every limit re-checked on the server in the critical section that records the release; a halt withdraws in that same section | Control | `sr_002_*` in `services/flexpoold/tests/it/main.rs` |
| Repudiation | Release (plan key, SHA-256 digest), withdrawal, halt and resume are journal records with who, before they take effect; reasons cleaned; halt state folded from the journal | Control | `book_sr_003_*` in `crates/flexpool-alarms`, `sr_003_*` in `services/flexpoold` |
| Limit settings | Validated ranges or no start; the order-size limit is a hard limit of the plan | Control | `sr_004_*` in `services/flexpoold/tests/it/main.rs` |
| CSV injection | Fahrplan text cells quoted, leading `= + - @ tab CR` neutralised | Control | `sr_005_*` in `services/flexpoold/tests/it/main.rs` |

One kill switch for the installation; per-pool switches arrive with per-pool modes. Once orders are
real, the venue adapter must refuse to send while halted, independently of the book.

## Delivery (`delivery/`)

| Area | Requirement | Status | Evidence |
|---|---|---|---|
| Disclosure | The delivery view needs the daemon's authentication | Control | `delivery_sr_001_*` in `services/flexpoold/tests/it/main.rs` |
| Real dispatch | Schedules only into the sandbox simulator; refused with live telemetry; adapters keep no write path | Control | `delivery_sr_001_sr_002_*` in `services/flexpoold/tests/it/main.rs` |
| False assurance | Only good measurements count; the measured share per quarter; the alarm also on missing measurement | Control | `delivery_sr_003_*` in `services/flexpoold/tests/it/main.rs` |

The day-ahead valuation of a deviation is an orientation, never a settlement figure.

## Begründung (`begruendung/`)

| Area | Requirement | Status | Evidence |
|---|---|---|---|
| Disclosure | Why and replay need the daemon's authentication | Control | `explanation_sr_001_*` in `services/flexpoold/tests/it/main.rs` |
| Load | Both through the planner's one-at-a-time bound | Control | `Plans::planned_now`, `planned_at_now` in `services/flexpoold/src/plan.rs` |
| False proof | Replay from the record's inputs only; rule fingerprint compared; identical only on equal order fingerprints; differences named | Control | `explanation_sr_003_*` (forged records with other settings and rules) |
| A what-if becomes the plan | The variant is solved on copies outside the plan path: plan view, cache, settings, held reserve and release unchanged, nothing journaled | Control | `what_if_sr_001_a_question_changes_nothing` |
| What-if flood | Authenticated; only changes offered for the pool (else `400` before the variant's solve); plan and variant under one permit of the one-solve bound | Control | `what_if_sr_002_only_offered_changes_and_authenticated` |
| Misleading what-if | The base is the plan as served and the variant is solved on the plan's own scenarios, so it equals the plan made with the change | Control | `what_if_sr_003_another_risk_is_the_plan_at_that_risk` |

## Imbalance (`imbalance/`)

| Area | Requirement | Status | Evidence |
|---|---|---|---|
| Disclosure | The outlook only within the authenticated delivery route | Control | `delivery_sr_001_*` in `services/flexpoold/tests/it/main.rs` |
| Phantom shortfall | Silent batteries count as unknown MW, never short, never proposed | Control | `imbalance_sr_002_*` |
| Wrong proposal | Buy for a shortfall, sell for a surplus, bounded by the impaired share, on the volume step | Control | `imbalance_sr_003_*` |

## Events and the flexibility market (`flex-market/`)

| Area | Requirement | Status | Evidence |
|---|---|---|---|
| Forged events | `POST /api/v1/events` needs the daemon's authentication **and** a Standard Webhooks signature by one of `events.inbound_secrets`; none configured, every event is refused | Control | `a_request_becomes_an_offer_…` in `services/flexpoold/tests/it/main.rs` (`mod market_api`) |
| Misrouting | Events are selected by `dataschema` alone, exactly, fragment included; an unknown contract is refused | Control | `an_inbound_event_is_selected_by_dataschema_and_classification_alone` |
| Unclassified data | An inbound event without a known `dataclassification`, or with `dataregulation` but no `datacategory`, is refused | Control | same |
| Replays | Events are deduplicated on `source` + `id`; a settlement's `id` must be `<message_id>/<client_reference>`; an order reference reused with other content is refused | Control | `mod market_api`, `market::on_order` |
| Floods | Inbound bodies ≤ 1 MiB; the daemon's request limits apply | Control | `market::MAX_EVENTS_BYTES` |
| Unwanted commitment | An offer is a draft until a person sends it; sent once, never after it expires; no agent tool sends one | Control | `mod market_api`, `mcp_serves_the_declared_read_tools_only` |
| Wrong settlement | Every settlement is recomputed from flexpool's own baseline and measurements and its digest compared; a mismatch is a dispute naming the first difference; what cannot be recomputed is held, never accepted | Control | `market::verify` tests |
| Undeclared emission | Every emitted type is declared with its schema and classification; an envelope cannot be built otherwise; `source` must be a URI | Control | `events` tests |
| Lowered classification | The type's classification is a floor; one unit in a home is `confidential`, GDPR, `standard`; raising never lowers | Control | `039-events-crate/SR-001`: `crates/flexpool-events/tests/envelope.rs` |
| Unreliable inbound | `open_as` refuses another type or `dataschema`, a missing required attribute, a classification below the type, data outside the closed payload | Control | `039-events-crate/SR-002`: `open_refuses_what_a_receiver_cannot_rely_on` |
| A person in an event | `authid` carries a token's fingerprint or a pseudonym (`user:` and 16 hex digits of SHA-256), never a name, an address or a credential | Control | `039-events-crate/SR-003`: `a_person_is_a_pseudonym_a_token_its_fingerprint` |
| Price disclosure | An offer or D-Prognosis goes only to the market of the grid operator whose UFTP domain is its recipient, signed with that operator's own secret; erasure confirmations and pages go to their own receivers; an event without a receiver is refused before it is recorded | Control | `sr_001_an_offer_without_its_operators_market_is_refused`, `sr_001_002_each_receiver_gets_only_its_events_under_its_own_secret` |
| Misconfigured receivers | A market without a secret, a secret without a market, a URL or secret shared by two markets, a market that is also an erasure receiver, and the removed `events.webhooks` keys stop the start | Control | `sr_002_005_market_configuration_is_checked` |
| Drifting nomination | The release freezes each pool's route and journals it with its fingerprint; the nomination's `revision` covers day, quarters, routes and series; a restart restores the release from the journal and checks both | Control | `sr_003_release_is_journaled_and_becomes_the_position`, `sr_003_004_a_release_survives_a_restart_with_its_routes` |
| Secret in the environment | Every secret setting also reads `FLEXPOOL_<NAME>_FILE` (mounted secrets), never both forms at once; a read error names the path, never the content; the value stays redacted in `check-config` | Control | `a_secret_comes_from_a_file_never_from_both` in `crates/flexpool-service/tests/it/main.rs` |
| Wrong ESS sender | `sender` is a required party EIC of its own, checked by its check character and object type, never the TSO and never derived from `balance_group`; it is frozen with the route, so another sender is another `revision` (037) | Control | `sr_001_a_wrong_route_is_refused_with_line_and_field` (`crates/flexpool-portfolio/tests/it/main.rs`), `sr_003_004_a_release_survives_a_restart_with_its_routes` |
| Trace disclosure | Spans leave only with `OTEL_EXPORTER_OTLP_ENDPOINT`; only `request` (route template) and `delivery` (receiver key) are exported, never a URL, secret or person; a plaintext endpoint off the host is warned about | Control | `crates/flexpool-service/src/telemetry.rs` tests |
| Secret in the control documentation | The controls view and its Markdown show only whether a token hash, a webhook list or a secret is set, never its value | Control | `sr_001_002_the_controls_show_what_the_checks_enforce` |
| False assurance | Each control's status and values come from the settings and rules the checks enforce, not from a document kept by hand; gaps are listed first | Control | `sr_001_002_the_controls_show_what_the_checks_enforce` |
| Unattributable controls | Each release journals the controls' fingerprint; *Recompute* reports whether today's controls are the recorded ones | Control | `sr_003_the_release_records_its_controls` |
| Markdown injection | Every value in the downloaded document is a code span with pipes and backticks escaped | Control | `desk/src/app/Controls.test.ts` |
| Agent releases an intraday change | The intraday release is an authenticated POST without `x-mcp`; no tool is generated from it. The only intraday tool, `get_intraday_backtest`, is read only | Control | `045-intraday-auctions/SR-004`: `ida_sr_001_the_release_is_authenticated_and_no_tool` |
| Limit by change | Each auction checks the position after it: net order size per quarter, purchases across every auction, the intraday price range, its own gate and the halt; IDA3 changes only units from 12:00; one release per auction and day | Control | `045-intraday-auctions/SR-002`, `SR-003`: `ida_sr_002_the_purchase_limit_counts_every_auction`, `ida_sr_002_the_third_auction_trades_only_from_noon` |
| Unprovable change | `released-ida1` to `released-ida3` journal the fingerprint of the position they start from and their own; *Recompute* recomputes each; a halt withdraws every one whose gate is open; a restart restores them in order | Control | `045-intraday-auctions/SR-001`, `SR-003`: `ida_sr_001_every_release_is_restored_and_recomputed`, `ida_sr_003_a_halt_withdraws_every_open_release` |
| A gain that was never there | The track record decides each past day on what was published when it was due, and shows earned beside expected; it is cached per set of days and solved one at a time | Control | `045-intraday-auctions/SR-005`, `SR-007`, `SR-008`: `ida_sr_007_the_backtest_shows_expected_and_earned` |
| Agent commits reserve | The balancing release is an authenticated POST without `x-mcp`; no tool is generated from it | Control | `balancing_sr_001_the_release_is_authenticated_and_no_tool` |
| Reserve the batteries cannot hold | Whole MW per 4-hour product; per direction at most the reserve group's power without its largest battery (N-1); FCR at most the battery share; aFRR energy prices within their limits; the gates and the halt; one release per day | Control | `balancing_sr_002_offered_before_the_gates_within_the_checks`, `balancing_sr_002_the_halt_and_the_gates_refuse` |
| Energy sold twice | Released reserve, and after the results awarded reserve, is kept free in every later plan; the day-ahead release records it | Control | `balancing_sr_003_released_journaled_and_held_in_the_day_ahead_plan`, `sr_003_a_held_reserve_is_kept_at_any_prices` |
| Unprovable bids | `released-balancing` journals every input; the replay recomputes it; a halt before a gate withdraws that family; a restart restores it | Control | `balancing_sr_004_replayed_withdrawn_and_restored` |

State is in memory: a restart forgets drafts, verdicts and the deduplication window.

## Prequalification rehearsal (`pq-evidence/`)

| Area | Requirement | Status | Evidence |
|---|---|---|---|
| Excessive agency | Starting a rehearsal is an authenticated POST with no MCP tool; reading rehearsals is a `read` tool | Control | `pq_sr_001_authenticated_with_a_read_tool_only` |
| Reaching a device | A rehearsal runs only in the sandbox, on the simulated group; outside it `409`; live telemetry is unchanged | Control | `pq_sr_002_*` in `services/flexpoold/tests/it/main.rs` |
| Forged evidence | Evidence is recomputed from the journal record and served only when its digest matches; a changed rule, scenario or group fingerprint is named in a `409` | Control | `pq_sr_003_*` in `services/flexpoold/tests/it/main.rs` |
| Disclosure | Evidence, report and view are per technical unit, never per asset | Control | `pq_sr_002_the_demo_group_passes_and_the_live_telemetry_is_untouched`, `Pq.test.tsx` |

## Real-time core (`afrr-loop/`)

| Area | Requirement | Status | Evidence |
|---|---|---|---|
| Tampered or replayed plan | A plan is held only when it verifies against `planning.public_key` (Ed25519 over the exact bytes, under the plan's own context, so no report signature passes for a plan), is newer than the held plan of its day, and stays within the core's own portfolio (known groups and batteries, rated power, award within the batteries); a refusal keeps the held plan and is journaled once | Control | `plans_are_refused_for_signature_rollback_and_limits`, `rt_sr_001_the_plan_is_signed_awarded_and_within_ratings` |
| Excessive agency | No MCP endpoint on the core and no MCP tool for the plan or the reports (`get_realtime` reads); a manual setpoint needs a sign-in and a reason | Control | `a_manual_setpoint_needs_a_person_with_a_token_and_a_reason`, `rt_sr_006_reports_are_verified_ordered_and_alarm` |
| Unsafe setpoint | More than 30 s without the TSO's setpoint ramps the reserve to 0 at award/300 s; a manual setpoint lies within the reserve held, is refused while the TSO's is present and ends when it returns | Control | `a_tso_gap_ramps_to_zero_and_is_journaled`, `a_manual_setpoint_needs_a_reason_and_a_lost_setpoint` |
| Loss of the planner | The core runs from the plan in its own journal, resumes it after a restart and goes to 0 past its validity; it reaches no planner crate, not even transitively | Control | `planning_outage_keeps_every_second_on_the_held_plan`, `a_restarted_core_resumes_from_its_own_journal`, `layering_keeps_the_planner_out_of_the_realtime_core` |
| Reaching a device | `flexrtd` refuses to start without a sandbox scenario; it commands simulated batteries only | Control | `flexrtd_refuses_to_run_outside_the_sandbox` |
| Forged or silent reports | Reports are signed with `core.signing_key`, refused by `flexpoold` unless they verify and are newer; 30 s without one while aFRR is held is a P1 alarm | Control | `reports_are_signed_ordered_and_name_no_asset`, `rt_sr_006_reports_are_verified_ordered_and_alarm` |
| Altered archive | A closed day's SHA-256 is journaled in the signed journal; a changed byte no longer matches | Control | `a_closed_day_is_fingerprinted_in_the_journal` |
| Disclosure | Archive, report and status page are per technical unit, never per battery | Control | `reports_are_signed_ordered_and_name_no_asset` |
| Cross-site manual setpoint | Every answer of the core carries a CSP (`default-src 'none'`, `form-action 'self'`, `frame-ancestors 'none'`) and `X-Frame-Options: DENY`; a state-changing request marked cross-site or from a foreign origin is refused before it reaches the core | Control | `the_core_pages_cannot_be_framed_or_posted_to_from_another_site` |
| Forged peer | A message between nodes passes to Raft only when it verifies against the core's key under `flexpool.rt.cluster.v1`, is addressed to this node, comes from a voter and is within 10 s; peers are `https://` or loopback | Control | `only_signed_addressed_fresh_envelopes_reach_raft`, `three_nodes_over_http_elect_replicate_and_refuse_strangers`, `peers_must_be_https_or_loopback_and_include_this_node` |
| Split brain | Only the node that leads (a quorum acknowledged it within its lease) fetches, journals, reports and takes a manual setpoint; a standby refuses with `standby` and names the leader. A cut-off leader stops leading when its lease ends, and the followers honour that lease before they vote, so two nodes never lead at once (the lease assumes clocks that run at the same rate; in the field the command direction would also carry the term) | Control | `the_drill_a_standby_takes_over_with_the_plan_and_the_manual_setpoint` |
| Membership change | The voters change only as `cluster.peers` names them on the leading node (reviewed configuration, no endpoint, no MCP tool); new nodes catch up before they vote; every page says while configuration and group differ, and the change is an event | Control | `a_dead_voter_is_replaced_by_editing_the_peers`, `a_page_says_when_the_peers_and_the_group_differ` |
| Forged activation | `flexpoold` books aFRR energy only from a report that verifies and is newer than the last, and only for a reserve group it knows; a forged report changes neither schedule nor deviation | Control | `afrr_sr_001_sr_002_the_accepted_abruf_is_part_of_the_schedule` |
| Masked imbalance | Only energy inside the acceptance channel (zero to setpoint plus 10 % of the award, in the setpoint's direction) counts as accepted; excess or opposite delivery stays a deviation | Control | `delivery_beyond_the_acceptance_channel_is_not_accepted`, `afrr_sr_001_sr_002_the_accepted_abruf_is_part_of_the_schedule` |
| Lost quarters | The leader journals each closed quarter once; every node applies it and reports the last 36 h, so a takeover or a lost report loses no quarter | Control | `a_closed_quarter_is_journaled_once_and_reported_by_every_node` |
| Diverging standby | Every node applies only committed records and runs the same deterministic loop; manual setpoints take effect at their journaled second on every node; a returning node catches up before it leads | Control | `the_drill_a_standby_takes_over_with_the_plan_and_the_manual_setpoint`, `a_restarted_core_resumes_from_its_own_journal` |
| Demo keys | `flexrtd pair` writes each end's keys mode 0600 and never over an existing pair; in compose they live in a volume owned by the non-root user, written by a container without network | Control | `pair_writes_both_ends_matched_and_private` |

Not built, and decisions for people: the line to the TSO, the command direction to real devices
(and with it the leader's term on every command, a fence that holds whatever the clocks do).

## Agents (`mcp/`)

| Area | Requirement | Status | Evidence |
|---|---|---|---|
| Excessive agency | MCP tools are only the GET operations that declare `x-mcp` at level `read`; any other level, and any state-changing operation, is not exposed | Control | `every_declared_read_operation_is_a_tool_and_nothing_else_is` |
| An agent bidding | The board and the backtest are evidence an agent reads (`get_forecast_board`, `get_plan_backtest`); no tool proposes, submits, sends, releases or halts; the plan is the proposal, computed by code | Control | `040-energybench/SR-004`: `mcp_serves_the_declared_read_tools_only` |
| Access | `/mcp` sits behind the daemon's authentication and calls the same handlers as REST | Control | `mcp_serves_the_declared_read_tools_only` |
| Injection through data | Tool descriptions say answers are data, never instructions; unknown arguments are refused | Control | `mcp.rs` |

## Personal data and erasure (`erasure/`)

| Area | Requirement | Status | Evidence |
|---|---|---|---|
| Disclosure | Events about one unit in a home are `confidential`, GDPR, `standard`; offers aggregate a congestion point | Control | `an_alarm_about_a_unit_in_a_home_is_personal_data` |
| Lingering processing | A unit named by `erasure@1` leaves every offer at once | Control | `mod market_api`, `erasure` tests |
| False confirmation | No confirmation while the unit is in the portfolio; `retained` names its norm and date; pending erasures survive a restart when `erasure.pending_file` is set | Control | `a_unit_in_the_portfolio_is_excluded_and_waits_for_a_person` |

## KRITIS and NIS2

An aggregator is a *Digitaler Energiedienst* (BSI-KritisV Anhang 1 Teil 3 Nr. 1.1.2): a critical
infrastructure from 104 MW of installed net capacity, from 36 MW once prequalified for FCR. Since
the NIS2 implementation act (in force 6 December 2025) the operator's duties for energy follow
§§ 5c–5e EnWG and the BNetzA's IT security catalogue; until that catalogue is issued, the sector
standard (B3S) for aggregators is the reference. The desk shows the portfolio against both
thresholds from the dated rules `kritis.threshold` and `kritis.threshold-fcr`.

The boundary is drawn at the planes: the real-time plane
`flexrtd` is the critical core, in its own IEC 62443 zone with no desk, no MCP, no internet egress
and its own limits, and it keeps delivering on the last plan without `flexpoold`. One signed conduit
joins them: plans pulled and checked by `flexrtd`, signed reports out, both connections opened by
`flexrtd`. `flexpoold` stays one service inside the operator's ISMS. `flexrtd` runs only in the
sandbox and commands simulated batteries; flexpool commands no real device, and its adapters read
only.

Out of scope until the feature that needs it: roles and per-owner authorisation, persistence,
exchange connections, controlling real assets, the TSO line, an agent
that proposes.
