# ⚡ flexpool

**An open-source virtual power plant for aggregators.** flexpool pools batteries, homes and
depots, plans them for the day-ahead and intraday auctions, offers their flexibility to grid
operators and proves what was delivered. Every number is exact, every decision has a reason, and
every step can be replayed.

The services (`flexpoold`, `flexrtd`) are the reference implementation: run them as they are, or
build your own on the published crates ([`flexpool-service`](crates/flexpool-service),
[`flexpool-events`](crates/flexpool-events), the domain crates) and stay interchangeable by
speaking the same contracts. [Build your own service](https://hupe1980.github.io/flexpool/custom-service/).

[![crates.io](https://img.shields.io/crates/v/flexpool.svg)](https://crates.io/crates/flexpool)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#-license)
[![Rust 1.100](https://img.shields.io/badge/rust-1.100-orange.svg)](rust-toolchain.toml)

📖 [Documentation](https://hupe1980.github.io/flexpool/) ·
🚀 [Getting started](https://hupe1980.github.io/flexpool/getting-started/) ·
🔌 [API](https://hupe1980.github.io/flexpool/api/) ·
📝 [Changelog](CHANGELOG.md)

> 🧪 **Experimental.** Pre-1.0: APIs can change between releases. Everything runs end to end on
> simulated and replayed market days; orders are paper orders, no exchange is connected, and
> devices are only ever read. Test with your counterparties before production use.

<a href="site/static/img/desk-plan.en.webp"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="site/static/img/desk-plan-dark.en.webp">
  <img width="720" src="site/static/img/desk-plan.en.webp" alt="The flexpool desk's Plan view: for Pool Nord the revenue on paper against perfect foresight, the expected revenue with its range, one sentence on when the batteries charge and discharge, and charts of price, power and state of charge over the day.">
</picture></a>

## 🚀 Quick start

```sh
git clone https://github.com/hupe1980/flexpool && cd flexpool
just demo                             # docker compose -f deploy/compose.yaml up -d --build --wait
open http://localhost:8380            # 🖥️ the operator desk
open http://localhost:8390            # ⏱️ the real-time core (node 1 of 3; :8391, :8392), waiting for its first plan
```

The demo replays a market day on a test clock, with 400 assets in two pools. To build nothing, run the
[published image](https://hupe1980.github.io/flexpool/getting-started/#container-images). Some of the API:

```sh
curl -s localhost:8380/api/v1/portfolio                       # pools, assets, MW and MWh
curl -s 'localhost:8380/api/v1/plan/day-ahead?risk=cautious'   # schedule, water values, orders per pool
curl -s localhost:8380/api/v1/plan/heat                       # the heat site: what its tank saves today
curl -s localhost:8380/api/v1/book/day-ahead/delivery         # the Fahrplan against measured delivery
curl -s -X POST localhost:8380/api/v1/sandbox/clock/advance \
     -H 'content-type: application/json' -d '{"to":"next-gate"}'   # ⏩ jump to the next market gate
```

🦀 **From source** (Rust 1.100, [`just`](https://just.systems)): `just dev` starts the daemon,
`just ci` runs every check, `just doctor` says what is missing, `just demo-down` stops the demo.

🧰 **The command line** checks portfolios, scenarios and journals offline:

```sh
cargo install flexpool
flexpool portfolio check examples/portfolios/demo
```

## 🖥️ The desk

Calm by default, loud on exception. Every value shows its age, every order has a reason, and
nothing reaches a market until a person releases it. In German and English, light and dark.

| | |
|---|---|
| <a href="site/static/img/desk-book.en.webp"><img width="420" src="site/static/img/desk-book.en.webp" alt="The Book view during delivery: the three intraday auctions released, each pool's position per auction, and a battery trip in Pool Nord with buy proposals for the next hour."></a> | <a href="site/static/img/desk-timeline.en.webp"><img width="420" src="site/static/img/desk-timeline.en.webp" alt="The Timeline view: the day's prices inside the forecast's fan of central intervals, the gates as markers, and below it Pool Nord's planned position and state of charge."></a> |
| 📒 **Book and delivery:** the release with its digest, positions after the auctions, the Fahrplan against measured power | 📈 **Timeline:** prices, the forecast fan and a pool's planned position on one axis |
| <a href="site/static/img/desk-flex.en.webp"><img width="420" src="site/static/img/desk-flex.en.webp" alt="The Flexibility view: a grid operator's request, the offered 0.28 MW against the requested band, the offer sent and ordered, and the settlement disputed at ISP 72."></a> | <a href="site/static/img/desk-overview.en.webp"><img width="420" src="site/static/img/desk-overview.en.webp" alt="The Overview: the open alarm, the connection, the sandbox scenario, the next gate and the portfolio's feed-in and stored energy."></a> |
| 🤝 **Flexibility:** a grid operator's request answered, sent by a person, the settlement recomputed | 🧭 **Overview:** what matters now, readable in five seconds |

## ✨ What it does

| | | |
|---|---|---|
| 📋 | **Portfolio as code** | Owners, pools, technical units and assets in `portfolio.toml` and `assets.csv`, checked down to every MaLo check digit |
| 📡 | **Telemetry** | Simulated in the sandbox, or read from SunSpec and IEC 60870-5-104 devices, read-only, with a quality on every value |
| 🚨 | **Alarms** | One alarm per cause (ISA-18.2), acknowledged on a hash-chained journal, handed over between shifts, paged as signed CloudEvents |
| 🔮 | **Forecast** | Nine day-ahead price deciles per quarter hour, your own model beside the built-in ones, scored by error and by the bids each would have made ([results on real prices](https://hupe1980.github.io/flexpool/forecast/#on-real-prices)) |
| 🧮 | **Plan** | Scenarios and a storage optimiser with a risk knob: a schedule, water values and protective orders per battery pool, planned only as far as every battery can follow |
| 🔥 | **Heat** | A CHP or a heat pump with its tank and peak boiler planned on the day's prices, the cost with and without the tank side by side, and demand met in every interval ([docs](https://hupe1980.github.io/flexpool/heat/)) |
| 📒 | **Book** | Pre-trade checks, a release a person makes, a kill switch, positions, the Fahrplan nomination for mako and the TSO's answer to it |
| 🔋 | **Balancing reserve** | FCR and aFRR capacity bids chosen in the same storage model as the energy, priced from their opportunity cost, secured N-1, released by a person and kept free in every later plan |
| 🎯 | **Prequalification** | The TSO's operating test for FCR and aFRR rehearsed on the sandbox and judged by the PQ conditions; evidence per technical unit recomputed from the journal; the portfolio against the KRITIS thresholds |
| 🔁 | **Intraday auctions** | IDA1, IDA2 and IDA3: after each result the plan re-solved against it, per pool only the change worth trading, released by a person and recomputable, with what each auction [earned against what it promised](https://hupe1980.github.io/flexpool/book/#expected-and-earned) |
| ⏱️ | **Real-time reserve** | `flexrtd`, a second service, follows the TSO's aFRR setpoint each second from a signed plan, ramps to 0 when it goes missing, keeps delivering without the planner, fails over in seconds and keeps the 1-second PQ archive (sandbox only) |
| ⚡ | **Delivery** | The Fahrplan against measured power, the running quarter projected, and what to trade back |
| 💬 | **Explanations** | *Why?* on every order from its facts, *What if …* for risk, reserve, order limit and cycle cost on the real timeline, and *Recompute* for any release from its journal record |
| 🧪 | **Sandbox** | A market day replayed on a test clock, synthetic or from ENTSO-E prices (SDAC or EXAA, IDA1 to IDA3), with faults to rehearse |
| 🛡️ | **Trading controls** | Every control between plan and market with its values now, gaps first, fingerprinted into each release and downloadable as REMIT Art. 5a documentation |
| 🤝 | **Flexibility market** | UFTP 3.1 requests become offers built from the units behind a congestion point, delivered exactly as recorded across restarts; every settlement is recomputed before it is accepted |
| 🔌 | **Interfaces** | REST with OpenAPI 3.1, CloudEvents with published schemas, Standard Webhooks, read-only MCP tools, W3C Trace Context, OpenTelemetry traces over OTLP |
| 🔒 | **Data protection** | Personal data declared on every event; `erasure@1` acted on and confirmed truthfully |

## 🏗️ Workspace

| Component | Purpose |
|---|---|
| [flexpool-core](crates/flexpool-core) | Exact units, the Berlin quarter-hour calendar, the single float-to-decimal boundary |
| [flexpool-portfolio](crates/flexpool-portfolio) | Parse, check, query and summarise the portfolio |
| [flexpool-telemetry](crates/flexpool-telemetry) | Measurement quality, the live store, quarter-hour means, the sandbox simulator |
| [flexpool-alarms](crates/flexpool-alarms) | The alarm engine, the hash-chained journal (flexpool's system of record, outbox obligations included), handover and KPIs |
| [flexpool-forecast](crates/flexpool-forecast) | Probabilistic price forecasts, day-ahead and intraday, and their scoring |
| [flexpool-plan](crates/flexpool-plan) | Scenarios, the storage optimiser with CVaR, water values, orders, the intraday re-plan, what a pool's batteries can carry together, the heat site's plan |
| [flexpool-rt](crates/flexpool-rt) | The real-time core's logic: the plan and its checks, the controller, the corridor, the signed report |
| [flexpool-pq](crates/flexpool-pq) | The TSO's operating test: programme, simulated response and verdict by the PQ conditions |
| [flexpool-rules](crates/flexpool-rules) | Dated market and alarm rules, each citing its source ([`rules/`](rules)) |
| [flexpool-sim](crates/flexpool-sim) | Bitemporal market data, scenarios, the test clock and replay |
| [flexpool-adapters](crates/flexpool-adapters) | Read-only SunSpec Modbus TCP and IEC 60870-5-104 sessions |
| [flexpool-files](crates/flexpool-files) | Bounded, contained reads of the files an operator keeps |
| [flexpool-service](crates/flexpool-service) | The HTTP shell: configuration, authentication, limits, problem documents, trace context |
| [flexpool-events](crates/flexpool-events) | flexpool's CloudEvents: types, schemas, classification and the envelope |
| [flexpoold](services/flexpoold) | The daemon: API, MCP, events, the flexibility market |
| [flexrtd](services/flexrtd) | The real-time core: holds the plan, follows the TSO, records every second; no desk, no MCP (sandbox only) |
| [flexpool](crates/flexpool) | The offline command line; it never links the daemon |
| [web/desk](web/desk) | The operator desk (React, TypeScript), served by flexpoold |
| [xtask](xtask) | The repository guards `just ci` runs |

🎯 The domain crates read no clock, do no I/O and spawn no task. Money and energy are exact
decimals, and business time is the Europe/Berlin quarter hour.

## 🌐 Part of the Open Utility Stack

flexpool fills the aggregator role in the
[Open Utility Stack](https://hupe1980.github.io/open-utility-stack/). It follows the stack's
conventions for events, contracts and autonomy, so its counterparts, like
[fms](https://github.com/hupe1980/fms) on the grid operator's side, can be replaced by any
system that follows them too. [`platform.toml`](platform.toml) declares what it emits and
consumes.

## 🤝 Contributing and security

- 🛠️ [CONTRIBUTING.md](CONTRIBUTING.md): build, test and the repository guards
- 🤖 [AGENTS.md](AGENTS.md): the rules for AI coding agents
- 🛡️ [SECURITY.md](SECURITY.md) and the [threat model](THREAT_MODEL.md)

## 📄 License

Licensed under either [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
