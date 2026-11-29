# ⚡ flexpool

flexpool is an open-source virtual power plant for the market side of flexibility: it turns
batteries, renewable parks and flexible loads into what the energy markets buy — day-ahead,
intraday, balancing reserve and Redispatch — inside hard risk and grid limits, explains every
decision it takes, and gives every asset owner a receipt.

**Status:** unreleased, pre-alpha. flexpool replays market days in a sandbox: dated market rules with
their sources, a test clock that jumps between gates, and day-ahead prices that appear only once
they would have been published — and it knows its pool: owners, pools, reserve groups, technical units
and assets as code, checked down to every MaLo check digit, and what every asset does now, simulated
on the test clock or read from SunSpec and IEC 104 devices — with alarms an operator can trust: one per
cause, acknowledged on a tamper-evident record, handed over between shifts and paged as signed
CloudEvents — and it forecasts day-ahead prices as an honest fan of quantiles, scored against what
was published, with a place for your own model, and turns the forecast into a plan per battery pool:
schedule, water value, orders with their reason, and the result against perfect foresight — released
by a person after pre-trade checks, with a kill switch, positions and the Fahrplan in the book — and
then watched against what the batteries actually delivered — the running quarter projected each minute,
with what to trade back. Every order says why
from its facts, and every release can be recomputed from its journal record alone. No real market is connected and no asset is controlled: devices are only ever read.

## Try it (Docker only)

```sh
git clone https://github.com/hupe1980/flexpool && cd flexpool
docker compose up -d --wait
open http://localhost:8080                                          # the desk: Lage, g z then n n; g p Plan; g b Buch; g m Meldungen; g u Übergabe
curl -s localhost:8080/api/v1/portfolio                           # the demo pool: 400 assets in two pools
curl -s localhost:8080/api/v1/telemetry                           # feed-in, consumption, storage, quality
curl -s localhost:8080/api/v1/alarms                              # after n n: a P1 for Pool Süd, with what to do
curl -s localhost:8080/api/v1/forecasts/day-ahead/ladder          # every forecast model scored on 14 past days
curl -s 'localhost:8080/api/v1/plan/day-ahead?risk=cautious'       # schedule, water value and orders per battery pool
curl -s localhost:8080/api/v1/book/day-ahead                      # pre-trade checks, release, kill switch, positions
curl -s localhost:8080/api/v1/book/day-ahead/delivery             # Fahrplan against measured delivery, per quarter
curl -s localhost:8080/api/v1/book/day-ahead/replay               # recompute a release from its journal record
curl -s localhost:8080/api/v1/sandbox/clock                       # a replayed day, 10:00 the day before
curl -s 'localhost:8080/api/v1/market/day-ahead/prices?day=2025-10-02'   # 425: not published yet
curl -s -XPOST localhost:8080/api/v1/sandbox/clock/advance \
     -H 'content-type: application/json' -d '{"to":"next-gate"}'      # → 12:00 gate, then → 12:57 publication
```

The daemon listens on `127.0.0.1` only. [Getting started](https://hupe1980.github.io/flexpool/getting-started/) ·
[Sandbox and scenarios](https://hupe1980.github.io/flexpool/sandbox/) ·
[Desk](https://hupe1980.github.io/flexpool/desk/) ·
[Portfolio](https://hupe1980.github.io/flexpool/portfolio/) ·
[Telemetry](https://hupe1980.github.io/flexpool/telemetry/) ·
[Alarms](https://hupe1980.github.io/flexpool/alarms/) ·
[Forecast](https://hupe1980.github.io/flexpool/forecast/) ·
[Plan](https://hupe1980.github.io/flexpool/plan/) ·
[Book](https://hupe1980.github.io/flexpool/book/) ·
[Delivery](https://hupe1980.github.io/flexpool/delivery/) ·
[Begründung](https://hupe1980.github.io/flexpool/begruendung/) ·
[Imbalance](https://hupe1980.github.io/flexpool/imbalance/)

## Workspace

| Component | Purpose |
|---|---|
| [flexpool-core](crates/flexpool-core) | Exact units, the quarter-hour calendar, portfolio identities, the single `quantize` boundary — no I/O, no clock |
| [flexpool-portfolio](crates/flexpool-portfolio) | The pool as code: parse and check `portfolio.toml` + `assets.csv`, query and summarise — no I/O |
| [flexpool-telemetry](crates/flexpool-telemetry) | Measurement quality, the bounded live store, quarter-hour means, pool totals and the sandbox simulator, whose batteries follow a traded schedule — no I/O, no clock |
| [flexpool-alarms](crates/flexpool-alarms) | The event-sourced alarm engine (ISA-18.2 states, delays, shelving), the hash-chained journal of operator and trading events, the kill-switch state, handover and KPIs — no I/O, no clock |
| [flexpool-forecast](crates/flexpool-forecast) | Probabilistic day-ahead forecasts (seasonal naive + split-conformal quantiles), pinball scoring and the rolling-origin ladder — no I/O, no clock |
| [flexpool-plan](crates/flexpool-plan) | Day-ahead planning: copula scenarios, a storage LP with CVaR (Clarabel), water values, protective limit orders, paper execution — no I/O, no clock |
| [flexpool-adapters](crates/flexpool-adapters) | Read-only SunSpec Modbus TCP and IEC 60870-5-104 sessions with backoff and visible connection state |
| [flexpool-files](crates/flexpool-files) | Bounded, contained reads of the portfolio, scenarios and the alarm journal, for both binaries |
| [flexpool-rules](crates/flexpool-rules) | Dated market rules, each citing a registered source (`rules/`) |
| [flexpool-sim](crates/flexpool-sim) | Bitemporal market data, scenarios, the test clock, replay — no I/O, no real clock |
| [flexpool-service](crates/flexpool-service) | Daemon shell: layered configuration, problem documents, authentication, hardened HTTP server |
| [flexpoold](services/flexpoold) | Planning-plane daemon |
| [flexpool](crates/flexpool) | The `flexpool` command line |
| [desk](desk) | The operator desk (React, TypeScript) served by flexpoold |
| [xtask](xtask) | Repository guards run by `just ci` |

From source with Rust 1.100: `just` lists every task, `just ci` is the gate, `just run` starts the
daemon, `flexpoold check-config` validates a configuration and prints where every value came from,
`flexpool scenario run scenarios/demo.toml` replays a day in the terminal, `flexpool portfolio check
portfolio/demo` checks a portfolio (and its `edge.toml`, see [examples/edge](examples/edge)) and
`flexpool token new` issues an API token, `flexpool alarms verify` checks a journal and
`flexpool alarms secret` makes a webhook secret.

[Documentation](https://hupe1980.github.io/flexpool) · [API](https://hupe1980.github.io/flexpool/api/) ·
[Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [Threat model](THREAT_MODEL.md)

flexpool is part of an open utilities stack with [mako](https://github.com/hupe1980/mako)
(market communication), [ems](https://github.com/hupe1980/ems) (energy management),
[emob](https://github.com/hupe1980/emob) (e-mobility) and [fms](https://github.com/hupe1980/fms)
(grid-side flexibility).

Licensed under either [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).
