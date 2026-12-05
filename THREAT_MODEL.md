# Threat model

flexpool will control assets and trade on markets; its threat model grows with each feature.
This summary lists the security requirements in force and their status, per feature. Tests name
them as `<feature>/SR-###`; the full models live with each feature's specification.

**Scope of this release:** the `flexpoold` daemon (open health check; the API, the sandbox clock,
the portfolio and telemetry for trusted networks, bearer tokens or a trusted proxy), its
configuration, the CLI, scenario, data, portfolio and edge files, the read-only device adapters,
the alarm journal and the outgoing webhooks, the rule packs, the desk, the build and the container
image.

## Daemon, configuration and build (`workspace/`)

| Id | Requirement | Status | Evidence |
|---|---|---|---|
| SR-001 | Secret-marked settings never appear in `check-config` output, `Debug` output or logs | Control | `crates/flexpool-service/tests/it/main.rs` `sr_001_*` |
| SR-002 | Error responses are problem documents with a closed code and no internal detail; detail is logged with the request id | Control | `services/flexpoold/tests/it/main.rs` `sr_002_*` |
| SR-003 | Body size, header size, header-read time, request time and in-flight requests are bounded | Control | `services/flexpoold/tests/it/main.rs` `sr_003_*` |
| SR-004 | The compose file publishes the daemon on loopback only; the default listen address is loopback | Control | `compose.yaml`, `defaults_resolve_and_listen_is_loopback` |
| SR-005 | Locked builds, dependency policy gate, actions pinned by commit, images by digest, non-root image without a shell | Control | `deny.toml`, `cargo xtask check-pins`, CI `image` job |

## Sandbox and rules (`market-replay/`)

| Area | Requirement | Status | Evidence |
|---|---|---|---|
| Sandbox | Clock and replay routes exist only in scenario mode; scenario mode refuses a non-loopback address unless `sandbox.allow_remote = true`; every response is marked `x-flexpool-sandbox: true` | Control | `sr_001_*` in `services/flexpoold/tests/it/main.rs` |
| Market data | Imports refuse gaps, duplicates, misaligned intervals and out-of-limit prices with line numbers; nothing is interpolated | Control | `sr_002_*` in `crates/flexpool-sim/tests/it/main.rs` |
| Scenario files | Data files must stay inside the scenario's directory (symlinks included) and be ≤ 16 MiB | Control | `sr_003_data_paths_are_contained_and_capped` |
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
| Reconnect storms | Backoff 1 s → 60 s with ±20 % jitter per connection; a failing device never delays another | Control | `sr_004_*` in `crates/flexpool-adapters/tests/it/main.rs` |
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
| Look-ahead and backdating | Built-ins read only the bitemporal view at their issue time; the issue time is the server's; a forecast after the gate is shown as late and never scored | Control | `sr_001_*` in `crates/flexpool-forecast` and `services/flexpoold` tests |
| Malformed submissions | The day's interval count, five finite non-decreasing quantiles within the price limits, a day within a week; the first bad interval named | Control | `sr_002_*` in `services/flexpoold/tests/it/main.rs` |
| Impersonation | Built-in names refused; a model belongs to its first submitter; every version records who submitted it | Control | `sr_003_*` in `services/flexpoold/tests/it/main.rs` |
| Memory | At most 20 external models and 5 versions per model and day | Control | `sr_004_*` in `services/flexpoold/tests/it/main.rs` |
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
| Price disclosure | An offer or D-Prognosis goes only to the market of the grid operator whose UFTP domain is its recipient, signed with that operator's own secret; erasure confirmations and pages go to their own receivers; an event without a receiver is refused before it is recorded | Control | `sr_001_an_offer_without_its_operators_market_is_refused`, `sr_001_002_each_receiver_gets_only_its_events_under_its_own_secret` |
| Misconfigured receivers | A market without a secret, a secret without a market, a URL or secret shared by two markets, a market that is also an erasure receiver, and the removed `events.webhooks` keys stop the start | Control | `sr_002_005_market_configuration_is_checked` |
| Drifting nomination | The release freezes each pool's route and journals it with its fingerprint; the nomination's `revision` covers day, quarters, routes and series; a restart restores the release from the journal and checks both | Control | `sr_003_release_is_journaled_and_becomes_the_position`, `sr_003_004_a_release_survives_a_restart_with_its_routes` |
| Trace disclosure | Spans leave only with `OTEL_EXPORTER_OTLP_ENDPOINT`; only `request` (route template) and `delivery` (receiver key) are exported, never a URL, secret or person; a plaintext endpoint off the host is warned about | Control | `crates/flexpool-service/src/telemetry.rs` tests |
| Secret in the control documentation | The controls view and its Markdown show only whether a token hash, a webhook list or a secret is set, never its value | Control | `sr_001_002_the_controls_show_what_the_checks_enforce` |
| False assurance | Each control's status and values come from the settings and rules the checks enforce, not from a document kept by hand; gaps are listed first | Control | `sr_001_002_the_controls_show_what_the_checks_enforce` |
| Unattributable controls | Each release journals the controls' fingerprint; *Recompute* reports whether today's controls are the recorded ones | Control | `sr_003_the_release_records_its_controls` |
| Markdown injection | Every value in the downloaded document is a code span with pipes and backticks escaped | Control | `desk/src/app/Controls.test.ts` |
| Agent releases IDA1 | The IDA1 release is an authenticated POST without `x-mcp`; no tool is generated from it | Control | `ida_sr_001_the_release_is_authenticated_and_no_tool` |
| Limit by change | IDA1 checks the position after it: net order size per quarter, day-ahead plus IDA1 purchases, the IDA price range, its gate and the halt; one IDA1 release per day | Control | `ida_sr_002_offered_after_the_results_and_refused_without_them`, `ida_sr_002_the_purchase_limit_counts_both_auctions` |
| Unprovable change | `released-ida1` journals the day-ahead digest it corrects and its own digest; *Recompute* recomputes it; a halt before the gate withdraws it; a restart restores it | Control | `ida_sr_003_released_journaled_nominated_and_replayed`, `ida_sr_003_a_halt_withdraws_the_ida1_release`, `ida_sr_003_the_ida1_release_survives_a_restart` |

State is in memory: a restart forgets drafts, verdicts and the deduplication window.

## Agents (`mcp/`)

| Area | Requirement | Status | Evidence |
|---|---|---|---|
| Excessive agency | MCP tools are only the GET operations that declare `x-mcp` at level `read`; any other level, and any state-changing operation, is not exposed | Control | `every_declared_read_operation_is_a_tool_and_nothing_else_is` |
| Access | `/mcp` sits behind the daemon's authentication and calls the same handlers as REST | Control | `mcp_serves_the_declared_read_tools_only` |
| Injection through data | Tool descriptions say answers are data, never instructions; unknown arguments are refused | Control | `mcp.rs` |

## Personal data and erasure (`erasure/`)

| Area | Requirement | Status | Evidence |
|---|---|---|---|
| Disclosure | Events about one unit in a home are `confidential`, GDPR, `standard`; offers aggregate a congestion point | Control | `an_alarm_about_a_unit_in_a_home_is_personal_data` |
| Lingering processing | A unit named by `erasure@1` leaves every offer at once | Control | `mod market_api`, `erasure` tests |
| False confirmation | No confirmation while the unit is in the portfolio; `retained` names its norm and date; pending erasures survive a restart when `erasure.pending_file` is set | Control | `a_unit_in_the_portfolio_is_excluded_and_waits_for_a_person` |

Out of scope until the feature that needs it: roles and per-owner authorisation, persistence,
exchange connections, controlling assets, the real-time plane, an agent that proposes.
