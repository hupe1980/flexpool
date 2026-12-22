# Changelog

All notable changes are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow
[Semantic Versioning](https://semver.org/). Before 1.0, any minor version may break.

## [Unreleased]

## [0.13.0] - 2026-12-22

### Added

- Fahrplan acceptance: mako reports the TSO's answer per Bilanzkreis as a CloudEvent
  (`urn:open-utility-stack:fahrplan-acceptance:1`): delivered (AS4 receipt), rejected (A17, A16 with
  reasons) or accepted (A07, A08, compared quarter by quarter with the nomination). flexpool checks
  revision, release digest, Bilanzkreis, submitter, ESS document id and version, journals every
  answer and keeps a superseded revision's answers apart. In *Book*, at
  `GET /api/v1/book/day-ahead/acceptance` and as MCP tool `get_fahrplan_acceptance`; a synthetic case
  with expected results and the proposed profile in `examples/fahrplan-acceptance/`.
- Desk: the stack's design (shared tokens and icons); status always as word, icon and tint; a
  component gallery (`?view=gallery`) checked by axe and a design lint in CI.
- `ridge-weather`: `ridge` plus the delivery day's load, wind and solar forecasts known at the cut-off,
  each as its deviation from its own recency-weighted base; without them, no forecast.
  `flexpool forecast day --model ridge-weather` reads them as columns `load_mw,wind_ms,solar_wm2`.
  `examples/energybench/flexpool_ridge_weather` is the matching EnergyBench forecast entry.
- Contributions are licensed under the Platform CLA (`CLA.md`).

### Changed

- **Breaking:** the first read of a released nomination is journaled (`nominated`); answers are
  journaled as `answered`. A journal that cannot record the nomination answers `503`.
- **Breaking:** `POST /api/v1/events` answers `unchanged` for an AS4 receipt after a business answer.
- SunSpec reads go through modbus-kit and sunspec-kit directly; ems-drv and its second `metering` are
  gone. Power now also comes from models 111–113, state of charge from model 713.
- factlog 0.8, cloudevents-kit 0.3, flexibility 0.10, metering 0.40, probcast 0.11 (seeded paths
  differ, so the demo's reserve sizes differ).

## [0.12.1] - 2026-12-16

### Fixed

- A pool's schedule is split among its batteries by their shares of the shared battery the plan is
  made on, min(P, E / r), in the sandbox dispatch, delivery, the setpoints now and flexrtd's
  operating points. The split by rated power asked short-duration batteries for more than they hold.

## [0.12.0] - 2026-12-16

### Added

- Heat site: a CHP or heat pump with tank and peak boiler, planned on the day's prices with and
  without the tank, so the tank's worth shows beside the cost. Demand is met in every interval; a day
  that cannot meet it or refill the tank is refused with the reason. In the desk under *Plan*, at
  `GET /api/v1/plan/heat`, as MCP tool `get_heat_plan` and as `flexpool heat check|plan`; setting
  `heat.site`, demo in `examples/heat/`.
- Pre-trade check *members*: a linear programme proves each pool's batteries can follow the plan.
  A pool short by 0.1 MW or more, or `unproven`, is not released. The plan reports `members` per pool.
- Desk *Overview*: the price now, the day's low and high with their times, and the day as a step line.

### Changed

- **Breaking:** pools are planned as one shared battery that every member can follow (each counts
  min(P, E / r)), not as the sum of their batteries, which over-promised by up to 0.24 MW. `power_mw`
  and `energy_mwh` are the shared battery's; the demo pools give up 0.6 % and 2.2 % of their power
  ([Plan](https://hupe1980.github.io/flexpool/plan/#what-the-batteries-can-carry)).
- **Breaking:** a Fahrplan route has no `sender`: the balance group sends (Fahrplananmeldung v4.6,
  A.2.1.1 f). A service provider that transmits is the optional `submitter` (MP-ID). The route
  fingerprint and release record include it; a release recorded before does not restore its route.
- **Breaking:** the forecast board omits a bootstrap interval when too few days resample.
- A route accepts a Y-coded balance group; one equal to the control area is refused.
- ems-drv 0.20, flexibility 0.9, probcast 0.10, rubo4e 0.16, factlog 0.6, entsoe 0.2,
  serde_json 1.0.157 (RUSTSEC-2026-0649, -0650, -0659).

### Fixed

- The forecast board scores every day on the quarter-hour grid, so a day across the switch to
  quarter-hour prices (2025-10-01) is kept.

## [0.11.0] - 2026-12-11

### Added

- All three intraday auctions. IDA2 and IDA3 follow IDA1: each re-plans every pool against the results
  before it, is checked, released by a person, journaled (`released-ida2`, `released-ida3`),
  recomputed and withdrawn by a halt. IDA3 trades 12:00 to 24:00. A cancelled auction trades nothing.
- A track record per intraday auction: the last 14 days on paper, expected beside earned, in the desk,
  at `GET /api/v1/plan/intraday/backtest` and as the read-only MCP tool `get_intraday_backtest`.
- `flexpool backtest`: what a battery would have earned in the day-ahead and each intraday auction, from
  price CSVs.
- Real intraday prices: `flexpool prices url|import --auction ida1|ida2|ida3`, up to 365 days, and the
  scenario keys `ida1`, `ida2` and `ida3`.
- The image `ghcr.io/hupe1980/flexrtd`, beside `flexpoold`'s.

### Changed

- **Breaking:** `POST /api/v1/book/intraday/release` takes `{auction, day}`. In the book and its replay the
  field `ida1` is now the list `intraday`, one entry per auction.
- **Breaking:** `--auction sdac|exaa` replaces `--sequence 1|2`, and `auction` replaces `sequence` in a
  scenario.
- **Breaking:** an IDA1 release recorded by an earlier version is not restored from the journal.
- The default forecast model is `ensemble` instead of `blend`, for the forecast, the plan and the
  release. It includes submitted models; `model=blend` keeps the old behaviour.
- probcast 0.4. In `flexpool-forecast`, `submitted()` makes a submitted model from its versions and
  replaces the `Submitted` struct. The scores are unchanged.

### Fixed

- After a halt that withdrew the day-ahead release, a restart no longer brings its intraday release back.
- A price file with an instant no UTC date can hold is refused with its line instead of a panic.

## [0.10.0] - 2026-12-11

### Added

- `ridge`, a price model that learns from 28 days of prices. The plan's default stays `blend`.
- Forecasts on real prices: the earlier days in a price file become the forecast's history (up to 60).
  `flexpool prices url|import --days N` covers them in one document and one file.
- `flexpool forecast day` and `flexpool forecast board`: tomorrow's deciles and the model comparison
  from a price CSV, without a daemon.
- The forecast board shows a 95 % interval, the Diebold–Mariano p-value, the 90 % model confidence set
  and calibration, and the desk says in one sentence whether one model is really better.
- `examples/energybench/`: `ridge` packaged for the EnergyBench benchmark.
- The site answers common questions and has a search title and description on every page.

### Changed

- **Breaking:** `GET /api/v1/forecasts/day-ahead/ladder` is now `…/board`, with a new row shape. The MCP
  tool `get_forecast_board` keeps its name.
- **Breaking:** `flexpool-forecast` and `flexpool-plan` build on probcast; the `Forecaster` trait and
  the scoring functions are probcast's.
- Plans over a history that mixes hourly and quarter-hourly prices can differ: a quarter-hourly day
  counts once, not four times. A release of such a day recorded by 0.9.0 may recompute differently.
- `ridge` is a member of the median ensemble.
- Dependencies: probcast 0.3, metering 0.36, ems-drv 0.16, standardwebhooks 1.4.

### Fixed

- The planner refused some days with a state of charge just outside its window.
- The backtest's *capture* is rounded.
- A problem with a whole price file no longer names line 0.

## [0.9.0] - 2026-12-08

### Added

- `flexpool-events` on crates.io: flexpool's event types with schema and classification, the
  typed alarm, and (feature `envelope`) building and opening events on cloudevents-kit 0.2.
- `flexpool-service` on crates.io, with a README, the `heartbeat` example and the guide
  *Build your own service*.
- Caused events carry their actor (`authtype`, `authid`): a grid operator's `source`, a token
  fingerprint or a pseudonymous person; never a name or an address.
- Forecasts on EnergyBench's protocol: one `Forecaster` trait, `climatology` and a median
  `ensemble`, and a board with MAE, RMSE, bias, WIS, Winkler, coverage, relative scores and
  Bradley–Terry Elo (`get_forecast_board`).
- The plan backtest: the last 14 days planned on every model's forecast against perfect
  foresight (`get_plan_backtest`).
- Real prices from the ENTSO-E Transparency Platform: scenarios replay A44 documents (SDAC or
  the second auction); `flexpool prices url` and `flexpool prices import`.
- *Zeitstrahl* lanes: a pool's planned position, state of charge and reserve headroom under the
  prices on one cursor, and its what-ifs as a dashed variant, a delta lane and one sentence
  (`?pool=`, `?wi=`). The what-if's `start` is optional.
- The site serves `llms.txt`.

### Changed

- **Breaking:** forecasts carry nine deciles (q10…q90) instead of five quantiles, everywhere.
- **Breaking:** the erasure confirmation's `dataschema` is
  `urn:open-utility-stack:erasure:1:confirmation` (D-025).
- A submitter holds at most 3 external models (of 20).
- Dependencies: flexibility 0.6, uftp 0.4, ems-core and ems-drv 0.15, metering 0.34.

### Fixed

- The site showed version 0.5.0.
- *Build your own service* lists every dependency a project outside the repository needs.
- CI checks `flexpool-events` on its `rust-version` (1.88).

## [0.8.0] - 2026-12-05

### Added

- `flexrtd`, the real-time core (sandbox only), with its pure crate `flexpool-rt`. It pulls the
  day's signed plan from `flexpoold` (`GET /api/v1/rt/plan`), checks it against its own portfolio,
  follows the TSO's setpoint every second within the award (ramp to 0 after 30 s without one), and
  sends signed reports back (`POST /api/v1/rt/reports`; `GET /api/v1/rt`, MCP `get_realtime`, read).
  A person may set a manual setpoint on its own page. Three P1 alarms watch it; *Book* has a
  *Real-time reserve* card.
- `flexrtd` fails over: a group of voters on factlog's Raft (`cluster.node`, `cluster.peers`,
  `cluster.listen`), each with a replica of the journal; only the leader acts, a standby answers
  `409 standby`. Takeover in 3 to 4 s. The demo runs three nodes on :8390–:8392.
- aFRR energy per quarter: requested, delivered and accepted (inside the acceptance channel),
  journaled once as `quarter-closed`; `flexpoold` books the accepted energy into the schedule, so
  *Delivery* nets out the *Abruf*.
- Balancing capacity: FCR and aFRR bids per pool and 4-hour block, priced from their opportunity
  cost, secured N-1, released by a person (`POST /api/v1/book/balancing/release`, no MCP tool) and
  kept free in the day-ahead plan. Rule pack `balancing.toml`; reserve groups name their `products`.
- Prequalification rehearsal (sandbox only): the TSO's operating test for FCR and aFRR, judged by
  rule pack `pq.toml` (crate `flexpool-pq`), journaled, with evidence CSV and report on download.
  Desk view *Präqualifikation* (`g q`).
- KRITIS: rule pack `kritis.toml` (104 MW; 36 MW once prequalified for FCR); the desk shows the
  portfolio against both thresholds.
- *What if …* in *Why?*: re-solve one pool on the plan's own scenarios with one changed setting and
  see the difference in euros and over the day (`GET /api/v1/plan/day-ahead/what-if`, MCP
  `what_if_plan_step`, read). Nothing is released or stored.
- Scenarios may declare `[[tso_gap]]`; the demo loses the setpoint for RG Nord 1 at 20:10.
- `[pool.fahrplan]` names the ESS `sender` (EIC, object type X); it is part of the frozen route and
  the nomination's `revision`.
- Rule shape `mw`.

### Changed

- **Breaking:** `sender` is required in every `[pool.fahrplan]`, never derived from
  `balance_group`. Releases journaled before 0.8.0 are not restored; release the day again.
- **Breaking:** the stack's layout: `web/desk/`, `schemas/openapi/flexpoold.json`,
  `deploy/compose.yaml`, `deploy/Dockerfile`, `examples/portfolios/`, `examples/scenarios/`.
  `just demo-down` and `just dev` replace `just down` and `just run`.
- `just demo` starts `flexpoold` and the three `flexrtd` nodes with a fresh conduit key pair.
- The image has one final stage per daemon (`--target flexrtd`); the default stays `flexpoold`.
- The demo day starts at 07:00, before the FCR gate.
- iec60870 0.6 (jittered reconnects), factlog 0.4.1, utoipa 6.

### Security

- Every secret setting also accepts `FLEXPOOL_<NAME>_FILE`; setting both forms is refused.
- The conduit and the messages between `flexrtd` nodes are signed (Ed25519), each under its own
  context; a node refuses what does not verify, is not addressed to it or is more than 10 s off.
- `flexrtd` sends a strict Content-Security-Policy and refuses framing.

## [0.7.0] - 2026-12-05

### Added

- IDA1 on paper: after the day-ahead results each pool is re-planned and the change offered with
  its expected gain (P10–P90) when it exceeds `plan.ida_min_gain_eur` (default 50 €).
  `POST /api/v1/book/intraday/release` (no MCP tool) checks the position after the change and
  journals `released-ida1`; a halt before the gate withdraws it. Positions, Fahrplan and nomination
  follow both auctions; *Book* has an IDA1 card. Rules `ida1.publication`, `ida.price-limits`.
- Trading controls (REMIT Art. 5a): `GET /api/v1/book/controls` lists every control with the values
  its checks use now, gaps first, its tests and a fingerprint journaled with each release. *Book*
  shows them and downloads them as Markdown. MCP tool `get_trading_controls` (read).
- A nomination that cannot drift: the release freezes each pool's route; the nomination has a
  `revision` (SHA-256 over day, quarters, routes and series). *Book* marks a route changed since
  release. *Recompute* reports changed controls and routes.
- With `journal.path`, releases survive a restart.
- One market per grid operator (`flex.markets`, `flex.market_secrets`): offers and D-Prognoses go
  only to their recipient's market, signed with its secret; without one they are refused before
  they are recorded.
- Erasure confirmations have their own receivers (`erasure.webhooks`, `erasure.webhook_secret`).
- OpenTelemetry traces over OTLP/HTTP when `OTEL_EXPORTER_OTLP_ENDPOINT` is set.
- `LOG_FORMAT` and `RUST_LOG` feed `log.format` and `log.level` (`FLEXPOOL_LOG_*` wins).
- `flexpoold.example.toml` names every key with its default.

### Changed

- **Breaking:** `events.webhooks` and `events.webhook_secret` are removed.
- **Breaking:** `log.format` is `text` or `json` (was `pretty` or `json`).
- The IEC 60870-5-104 adapter uses `iec60870`'s listen-only session.
- `flexibility` 0.5, `iec60870` 0.5, `ems-drv` 0.14.

## [0.6.0] - 2026-12-01

### Added

- A durable market outbox: D-Prognoses, offers and erasure confirmations are journaled as `owed`
  (id, SHA-256 of the exact bytes, receiver keys) before they leave, and each outcome as
  `delivered` or `failed`. The bytes wait in `outbox/` beside the journal until every receiver has
  them. A restart delivers what is owed, byte for byte, and never sends bytes that differ from the
  record.
- *Flexibilität › Versand* lists every delivery, counts failed ones by the title and resends a failed
  one with the same id and bytes (`POST /api/v1/flex/deliveries/resend`, no MCP tool). MCP tool
  `list_flex_deliveries`.
- `/livez`, `/readyz` and `/metrics` (Prometheus: requests, durations, outbox deliveries, alarms);
  `ops.listen` serves only these on a second listener.

### Changed

- **Breaking:** `alarms.journal` is `journal.path`; `events.webhooks` outside the sandbox requires
  it.
- **Breaking:** default and demo port 8380 (was 8080).
- **Breaking:** the desk's URL view ids are English: `overview`, `timeline`, `book`, `assets`,
  `alarms`, `handover`, `integrations`.
- A full market outbox (1,000 waiting) refuses a send with `503` instead of dropping the oldest.
- An offer sent before a restart is refused with `409`; a recorded D-Prognosis revision is never
  reused.
- Inbound events are deduplicated on the authenticated sender, `source` and `id`.
- An erasure confirmation that cannot be recorded keeps the erasure pending.
- The page *Begründung* is *Explanations* (`/explanations/`); English pages use the English desk
  labels.
- `ems-drv` 0.13.

## [0.5.0] - 2026-12-01

### Added

- The Fahrplan nomination for mako: a pool's optional `[pool.fahrplan]` names its Bilanzkreis,
  the counterparty, the control area, the TSO and the TSO's MP-ID, each checked by check
  character, object type or check digit at load. `GET /api/v1/book/day-ahead/nomination` serves
  per pool the route and whole kW per quarter, as a `sell_kw` and a `buy_kw` series, with the
  release digest. *Buch* shows where each pool's Fahrplan goes and links the JSON.

### Changed

- The Fahrplan CSV has one row per quarter hour of the Berlin day (92, 96 or 100); an hourly
  product fills its four quarters.
- `iec60870` 0.3, `ems-drv` 0.12 (the direct `ems-core` dependency is gone) and `flexibility` 0.4.
  A SunSpec battery with model 124 and no inverter model now reports its state of charge.
- Screenshots in the README and on the site open the full-size image.

## [0.4.0] - 2026-11-30

### Added

- `flex-prognosis@1`: sending an offer first sends the pool plan for the whole day as the
  D-Prognosis, with `revision` counting up per congestion point and day when the plan changes;
  settlements are recomputed against the prognosis the order names or the highest revision sent
  before it. The offer view names the prognosis it stands on.
- Erasure answers `pending` with `expected_by` (a month on) at once when a person must still
  remove the unit from the portfolio, then the final answer under an id of its own;
  `subject.kind` `device` is accepted.

### Changed

- Retention follows `common/retention.md`: an offer an order accepted, its order and settlement
  are accounting vouchers kept until 31 December eight years after the year they were created;
  an offer no order accepted is no voucher, and an erased unit leaves it.
- `flexibility` 0.3: the offer split weighs each battery by `EnergyEnvelope::steady_headroom`
  over the offered window, and the final band check reads `MisfitKind` (a left-out ISP is
  allowed, an offer outside its band or where none was asked is not). The demo's offer is
  unchanged.

## [0.3.0] - 2026-11-30

### Added

- *Flexibilität* in the desk (`g f`): each grid operator request as a conversation — request,
  draft, sent, order, settlement — with the requested band against the offer per quarter hour,
  the share that fits and why, a send dialog that states what is committed, the verdict with
  the differing quarter hour marked, and the erasures that wait for a person.
- A sandbox grid operator: a scenario's `[dso]` table asks for a band at `request_at`, orders
  what a person sends and settles from measured power after delivery (`dispute_isp` shows a
  dispute). It signs with a per-process secret through the same inbound checks, in scenario
  mode only. The demo has one; `flexpool scenario check` shows it and checks its congestion
  point.
- Request revisions: a higher revision for the same operator, congestion point and day
  replaces the draft; a sent offer stays bound to its revision; a lower or equal one is
  refused. Requests show `open`, `expired` or `superseded`; offers `withdrawn`, and `sent_at`.
- `list_erasures` as an MCP read tool.

### Changed

- A requested band has one direction (`flex-request@1`, UFTP § 3.8.2); a band across zero is
  refused with the ISP named. The profile examples follow the umbrella's fixes, and the
  settlement example reproduces its digest without a workaround.
- The offer split weighs each battery's stored energy, so a small store beside a large inverter
  no longer caps the pool; a quarter hour whose share falls short of the band is left out, and
  the finished offer is checked against the bands.
- An erased unit leaves open drafts at once: each is built again from the other batteries or
  withdrawn.
- The market reads the test clock in the sandbox, and keeps the newest 500 entries of each
  kind and 10 000 event ids.
- `ems-core` and `ems-drv` 0.11; one `metering` version.

### Fixed

- The offer builder skipped the storage search when the batteries aggregated exactly and then
  offered nothing.
- The OpenAPI document described flexibility orders with the plan's order schema, and erasure
  outcomes with the events' outcome schema; they now have their own (`FlexOrderView`,
  `ErasureOutcome`, and `Flex*View` for the other market views).

## [0.2.1] - 2026-11-30

### Documentation

- Screenshots of the desk in the README, on the landing page and in the documentation, in English
  and German, light and dark. `just screenshots` takes them again from the demo.
- The README is reorganised around a quick start, the desk and the workspace.
- The documentation describes what flexpool does, without a list of plans.

### Fixed

- The release workflow attaches only the binary archives, the REST contract and the checksums to
  the GitHub release, and so reaches the step that tags the multi-architecture image.

## [0.2.0] - 2026-11-29

### Added

- Portfolio: `household = true` on an `[[owner]]` marks a person; their units and meters are
  personal data. `assets.csv` takes an optional `congestion_point` column, the UFTP entity address
  an asset sits behind. The demo marks its household owner and puts its homes behind one
  congestion point per region.
- One event catalogue (`flexpoold` `events`): every type flexpoold emits, with its `dataschema` and
  classification, and the one envelope builder; an undeclared type cannot leave. Alarm pages carry
  `dataschema` (closed schemas under `site/static/schemas/events/v1/`), `partitionkey`,
  `dataclassification` (`internal`; `confidential`, GDPR, `standard` for a unit in a home) and the
  deployment's `source` from the new `events.source` setting, required once events are sent.
  Inbound events are selected by `dataschema` alone and refused without a known classification.
- The local flexibility market, aggregator side (FX3), on the standalone `uftp` 0.3 and
  `flexibility` 0.2 crates, mapped to the Open Utility Stack profiles exactly as the DSO role maps
  them. Signed CloudEvents arrive at `POST /api/v1/events`: a `flex-request@1` becomes an offer
  draft built from the batteries behind its congestion point (`pool::aggregate`, headroom,
  `pool::check_split`, the largest share that fits); a person sends it as `flex-offer@1`
  (`POST /api/v1/flex/offers/{id}/send`); `flex-order@1` is checked against the sent offer; every
  `flex-settlement@1` is deduplicated on `source` + `id`, recomputed with `flexibility::settle` from
  flexpool's D-Prognosis and measurements and its `settlement_digest` compared: agreed, disputed
  (naming the first differing ISP) or held as unverifiable. Views under `/api/v1/flex/…`; settings
  `events.webhooks`, `events.webhook_secret`, `events.inbound_secrets`, `flex.*`.
- Erasure (N6): `erasure@1` from the roles that send flexpool a household's references, matched by
  `unit` (asset id, SR-ID, TR-ID) and `metering-point` (MaLo). A matched unit leaves every offer at
  once; while it is still in the portfolio a person removes it, and afterwards flexpool answers
  with a true `erasure@1#/$defs/Confirmation` (`retained` for settlement records, `anonymised`,
  `none-held`). `GET /api/v1/erasures`; settings `erasure.consumer`, `erasure.pending_file`.
- MCP at `POST /mcp` (Streamable HTTP, JSON responses): the tools are the OpenAPI operations that
  declare `x-mcp {tool, level}`, and an undeclared operation is not exposed (AUT-1). Fifteen `read`
  tools answer the desk's questions about portfolio, alarms, plan, book, forecast and the flexibility
  market, each by running its REST operation. Releasing orders, sending offers and halting stay a
  person's decision.
- `platform.toml` (tier, role, target level L4, emitted and consumed profiles, event schemas) and
  `AGENTS.md` (build and test, the rules that bind an agent, what an agent never touches).
- Inbound events are processed in a span named by the OpenTelemetry CloudEvents and messaging
  conventions (`cloudevents.event_id`, `cloudevents.event_source`, …).
- A release workflow: a version tag publishes the `flexpool` and `flexpoold` binaries, the REST
  contract and checksums as a GitHub release, the flexpoold image to GHCR (SBOM, provenance), and
  any crate marked `publish = true` to crates.io through Trusted Publishing; flexpoold, which
  speaks the stack's contracts, is never published.
- W3C Trace Context: every request takes its caller's `traceparent` or starts a trace, named on its
  log span; each page starts a trace, carried as the event's `traceparent` and sent hop by hop.

### Documentation

- The site is rebuilt as a landing page and a documentation site: grouped sidebar, previous and
  next, breadcrumbs, canonical and hreflang links, Open Graph and Twitter cards, JSON-LD
  (SoftwareApplication, TechArticle, BreadcrumbList), sitemap and robots.txt, light and dark, no
  script. New pages in English and German: Flexibility market, Events, Data protection and erasure,
  Agents and MCP. The README is rewritten, and the threat model covers events, MCP and erasure.
- Code comments state the rule instead of citing internal notes; `check-publication` now refuses
  such citations in published text.

### Fixed

- The OpenAPI document described every query parameter as a required path parameter; they are
  optional query parameters.

### Changed

- Published to crates.io: `flexpool` (the CLI) and the domain crates `flexpool-core`, `-portfolio`,
  `-rules`, `-sim`, `-telemetry`, `-alarms`, `-forecast`, `-plan` and `-files`. `flexpoold`,
  `flexpool-service` and `flexpool-adapters` stay unpublished; no published crate names a stack
  contract.
- The rule packs live in `crates/flexpool-rules/rules/` so they ship with the crate; `rules/` at
  the repository root links to them.
- Dependencies: `ems-core` and `ems-drv` 0.10, `metering` 0.29. `metering` now speaks `jiff`;
  `flexpool_core::calendar` is the one place it is called (`to_berlin`, `BusinessDay`) and converts
  exactly at that boundary, so the rest of flexpool stays on `time`.
- Alarm pages: `source` is a URI naming the deployment (was the word `flexpoold`), and `data.link`
  is left out when no desk URL is configured (was `null`).
- The command line is the `flexpool` crate (was `flexpool-cli`) and no longer links the daemon:
  `serve` and `check-config` are `flexpoold serve` and `flexpoold check-config`. Both binaries read
  the portfolio, scenarios and the alarm journal through the new `flexpool-files` crate, and the
  guard `check-layering` keeps `flexpoold` and `flexpool-service` out of the CLI.

## [0.1.0] - 2026-11-29

### Added

- Imbalance: *Jetzt* in *Lieferung* — the running quarter projected from live values, the batteries
  off their setpoint or silent, and for the next hour the expected deviation with paper proposals (buy
  a shortfall, sell a surplus, on the volume step, day-ahead price as indication); silent batteries are
  unknown, never short. The delivery view carries `outlook` per pool.
- `alarm.delivery-deviation` is raised from the projection within a minute (demo: 18:46 instead of
  19:00), still one alarm per cause.

- Begründung: *Warum?* on every order in *Plan* (`GET /api/v1/plan/day-ahead/why`) — one paragraph
  from the facts: forecast quantiles, the scenario range behind the limit, water value, state of charge,
  the binding limits, and the rules applied with their sources; a template, never a model.
- The release is a `key=value` decision record (model, risk, issue time, settings, rule-pack
  fingerprint, order fingerprint); *Nachrechnen* (`GET /api/v1/book/day-ahead/replay`) recomputes it
  from the journal alone and names what differs.
- Plan steps carry the scenario range (`low`, `high`).

- Delivery: *Lieferung* in *Buch* and `GET /api/v1/book/day-ahead/delivery` — per pool and completed
  quarter hour the Fahrplan against the batteries' good measured power, the measured share, the
  deviation and its value at the day-ahead price (an orientation; reBAP comes after delivery).
- The alarm `alarm.delivery-deviation` (P2, 15 min): a pool off its schedule by more than 10 % of its
  battery power, or measured below 90 % while scheduled.
- The sandbox batteries follow the released, filled Fahrplan (pro rata, starting half full, with
  losses); the fault kind `tripped` (online, reporting, 0 kW); the demo trips BESS Kiel during the
  evening discharge.

- Book: *Buch* (`g b`) and `/api/v1/book/…` — pre-trade checks (largest order, worst-case purchase of
  the day, price limits, market time units, gate, halt) evaluated on the server in the same critical
  section as the release; the release of one plan's orders, journaled with who, plan key and a
  SHA-256 digest of the order set; the kill switch (`POST /api/v1/book/halt`, `/resume`, each with a
  reason) withdrawing released orders whose gate is open, with a red banner on every view; after the
  auction positions and paper P&L per pool and the Fahrplan as formula-neutral CSV. Settings
  `book.max_order_mw` (also the plan's power limit) and `book.max_day_buy_eur`.
- Journal kinds `released`, `withdrawn`, `halted`, `resumed`; the halt state is folded from the journal
  and survives restarts; the handover lists trading events under *Handel*.
- Problem code `conflict` (409).

### Fixed

- The sound toggle's word shows only on wide screens (its icon carries it), so the desk header fits
  on one line at 1280 px with the new views.
- Cross-site protection no longer depends on `http.allowed_hosts`: a state-changing request marked
  `Sec-Fetch-Site: cross-site`, or with an `Origin` other than the request's own host, is refused even
  when no allow-list is configured (found while testing the book's release).
- A 409 produced by a handler was rendered as `code: internal`: every code now round-trips through its
  status (tested for all codes).

- Plan (`flexpool-plan`): a day-ahead plan per battery pool — 200 Gaussian-copula scenarios from the
  forecast quantiles (correlated like the forecast's own errors), one linear programme per pool
  maximising (1 − β)·expected revenue + β·CVaR 10 % (risk *neutral*, *balanced*, *cautious*) under
  hard power, energy and efficiency limits, solved by Clarabel; water values from the duals; one
  protective limit order per quarter hour, quantised by the dated volume and price rules; committed at
  the gate; executed on paper after publication and compared with perfect foresight.
  `GET /api/v1/plan/day-ahead`, `GET …/backtest` (14 days), cached (`x-flexpool-cache`), one solve at a
  time; settings `plan.round_trip_percent` and `plan.cycle_cost`.
- The desk: *Plan* (`g p`) with figures, the reason in one sentence, aligned price, power and
  state-of-charge charts, the orders, the result and the 14-day capture; risk and model in the URL.
- `flexpool-forecast`: `error_lag1`, the forecast errors' time correlation.

- Forecast (`flexpool-forecast`): day-ahead price forecasts as five quantiles (10–90 %) per market
  time unit — `naive-day`, `naive-week` (the reference) and `blend`, with split-conformal bands from
  28 days of errors per Berlin hour; DST-correct. Scored by pinball loss, 80/50 % coverage, median
  error and skill on a rolling origin, each day as of its own gate. `GET /api/v1/forecasts/day-ahead`,
  `GET …/ladder`, and `POST` for external models: server-timed, owned by their first submitter,
  validated against the day's rules and price limits, late ones shown but never scored.
- The sandbox's synthetic market generates a price history (`history_days`, default 28, at most 60).
- The desk: the *Zeitstrahl* draws the forecast fan before publication and the prices over it after,
  says in one sentence how the forecast did, compares every model over 14 days and keeps the chosen
  model in the URL (`?model=`).
- `http.allowed_hosts` (default `localhost,127.0.0.1,::1`) and an origin check on state-changing
  requests guard against DNS rebinding.

- Alarms (`flexpool-alarms`, `rules/alarms.toml`): an alarm philosophy as dated rules citing ISA-18.2
  and EEMUA 191 — five alarm types with priority, delays, cause, consequence, action and time to
  respond in German and English; targets for rate, flood, chattering, standing and shelving.
- An event-sourced alarm engine: delays dated by when the condition began, one alarm per cause,
  asset alarms suppressed behind a connection that is down, acknowledge, shelve with a reason for at
  most 8 h and automatic return; a SHA-256-chained journal (`alarms.journal`) that survives restarts,
  refuses to start when altered and is checked by `flexpool alarms verify`.
- Paging: CloudEvents 1.0 `de.flexpool.alarm.raised` / `.cleared` signed per Standard Webhooks to
  `alarms.webhooks` (HTTPS, no redirects, never from the sandbox), retried for eight hours, logged and
  resendable; `flexpool alarms secret`.
- `GET /api/v1/alarms`, actions to acknowledge, shelve and unshelve, the handover with notes and
  acceptance, the journal and deliveries; every action records who did it.
- The desk: *Meldungen* (`g m`) with one-tap acknowledge, a shelve dialog, KPIs and history, usable
  on a phone; *Übergabe* (`g u`), printable; an alarm tile on *Lage*; a nav badge and an opt-in tone;
  outgoing deliveries in *Integrationen*.
- Telemetry (`flexpool-telemetry`): power (feed-in positive) and battery state of charge with a
  quality — current, stale, implausible, no data — decided at read time; a bounded live store
  (latest, 15 minutes, two days of quarter-hour means); pool totals that count only good values and
  say how many assets they include.
- The sandbox simulates every asset of the portfolio on the test clock — deterministic, never ahead
  of it — and scenario files can take assets offline or freeze them (`[[fault]]`;
  `flexpool scenario check --portfolio`). The demo scenario carries two faults.
- Real devices, read-only (`flexpool-adapters`): SunSpec over Modbus TCP (ems-drv) and
  IEC 60870-5-104 (iec60870) declared in `edge.toml` next to the portfolio, checked with every
  problem and its line; reconnects with backoff from 1 s to 60 s; no code path writes a register or
  sends a command. `examples/edge/` shows both.
- `GET /api/v1/telemetry`, `GET /api/v1/assets/{id}/telemetry`, `GET /api/v1/connections`; asset rows
  carry their `quality` and the list filters by it.
- The desk: live power, state of charge, age, quality and the day's curve in the *Anlagen* detail;
  live totals and a link to assets without data on *Lage*; the new view *Integrationen*
  (<kbd>g</kbd> <kbd>i</kbd>) with every connection's health.

- The portfolio as code (`flexpool-portfolio`): owners, pools, reserve groups, technical units,
  assets and slices in `portfolio.toml` + `assets.csv`; every problem reported at once with file,
  line and column; MaLo, SR-ID and TR-ID check digits verified; 10 000 assets load in under 2 s.
  `flexpool portfolio check|summary|demo`; a 400-asset demo portfolio in the container.
- `GET /api/v1/portfolio`, `GET /api/v1/assets` (filter, search, cursor pages) and
  `GET /api/v1/assets/{id}`; the desk view *Anlagen* with search (`/`), filters and a linkable
  detail; a portfolio tile on *Lage*.
- Authentication: trusted networks (default loopback), bearer tokens stored only as SHA-256
  (`flexpool token new`), or a trusted proxy's identity header; problem code `unauthorized`. The
  daemon refuses to listen beyond loopback without tokens unless trusted networks are explicit.
- The desk: shortcuts never fire inside form controls and can be turned off; the shortcut sheet
  returns focus; the price chart has a table alternative; no horizontal scrolling at 360 px.
- The desk: *Lage* (connection, mode, next gate, day-ahead status, each with its age) and
  *Zeitstrahl* (prices on a Berlin-time axis with gate markers and the now line), German and English,
  light and dark, keyboard shortcuts, every view linkable; served by `flexpoold` from `desk.dir` with a
  strict Content-Security-Policy; fixtures mode (`just dev-ui`); Playwright + axe tests in the gate.
- Problem documents for `not-yet-known` carry `available_at`; the sandbox clock lists every event of
  the day and says when it has `finished`.
- Market rules as dated data (`rules/`): day-ahead time unit (60 min before delivery day
  2025-10-01, 15 min from it), gate closures and publication, intraday auction gates, harmonised
  price limits and order granularity — each citing a registered source; `cargo xtask check-citations`.
- Sandbox: scenario files, a forward-only test clock that jumps between gates, bitemporal market
  data that refuses reads from the future, a deterministic synthetic day and strict CSV import.
- `flexpoold` scenario mode: `GET /api/v1/sandbox/clock`, `POST /api/v1/sandbox/clock/advance`,
  `GET /api/v1/market/day-ahead/prices`; problem codes `invalid-request` and `not-yet-known`.
- `flexpool scenario check|run`; the demo stack replays a bundled day.
- `flexpool-core`: exact `Kw`, `Kwh`, `Eur`, `EurPerMwh`, `EurPerMwPerH`; the Europe/Berlin
  quarter-hour calendar (92/96/100 quarters per day); portfolio identities; `quantize`, the single boundary from planner `f64` to market quantities.
- `flexpool-service`: configuration from defaults, TOML and `FLEXPOOL_*` that reports every problem
  at once with the source of each value and redacts secrets; RFC 9457 problem documents; an HTTP
  server with body, time, header and concurrency limits and graceful shutdown.
- `flexpoold`: `GET /healthz`, `GET /api/v1/openapi.json` (OpenAPI 3.1).
- `flexpool` CLI: `serve`, `check-config`, `health`, `version`.
- Container image (distroless, non-root) and a loopback-only compose file.
- Repository guards and the `just ci` gate.

### Changed

- Security: flexpoold answers only to `http.allowed_hosts` and refuses cross-site state-changing
  requests (DNS rebinding could otherwise make a web page a trusted loopback client); webhook URLs
  are shown as scheme and host only, also in logs.
- Alarms: a record is written before it counts (a full disk refuses the action instead of breaking
  the journal); a torn last line is moved aside at start; a shelving survives its alarm clearing;
  raises are never dated before the last clear or the start; evaluations are serialised and run off
  the async workers; pages go out in parallel; the alert tone says when the browser blocks it; a
  flood is *more than* ten alarms in ten minutes.
- The simulator computes each value in constant time (the evening summary for 10,000 assets fell
  from 2.2 s to milliseconds); the live store restarts a series after a clock step back, never treats a
  value from the future as current, keeps the first loss as "offline since" and credits no outage time;
  SunSpec allows one lost reply; the desk marks a value it can no longer refresh as stale and ages it.
- Slice owners in `GET /api/v1/assets/{id}` are `{id, name}` objects.
- `flexpool portfolio check` and `flexpoold` read the optional `edge.toml`.
- The site's German pages link to German pages.

[Unreleased]: https://github.com/hupe1980/flexpool/compare/v0.13.0...HEAD
[0.13.0]: https://github.com/hupe1980/flexpool/compare/v0.12.1...v0.13.0
[0.12.1]: https://github.com/hupe1980/flexpool/compare/v0.12.0...v0.12.1
[0.12.0]: https://github.com/hupe1980/flexpool/compare/v0.11.0...v0.12.0
[0.11.0]: https://github.com/hupe1980/flexpool/compare/v0.10.0...v0.11.0
[0.10.0]: https://github.com/hupe1980/flexpool/compare/v0.9.0...v0.10.0
[0.9.0]: https://github.com/hupe1980/flexpool/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/hupe1980/flexpool/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/hupe1980/flexpool/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/hupe1980/flexpool/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/hupe1980/flexpool/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/hupe1980/flexpool/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/hupe1980/flexpool/compare/v0.2.1...v0.3.0
[0.2.1]: https://github.com/hupe1980/flexpool/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/hupe1980/flexpool/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/hupe1980/flexpool/releases/tag/v0.1.0
