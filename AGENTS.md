# AGENTS.md

flexpool is the aggregator in the Open Utility Stack (a specialist platform). It pools
batteries, homes and depots, plans them day-ahead, offers their flexibility to grid
operators and proves what was delivered. Decisions are computed deterministically: an
agent may read and explain them, never make one.

## Layout

| Path | What |
|---|---|
| `crates/flexpool-core`, `-portfolio`, `-rules`, `-sim`, `-telemetry`, `-alarms`, `-forecast`, `-plan` | Domain crates. Pure: no clock, I/O, task or float-to-decimal outside `flexpool_core::quantize` |
| `crates/flexpool-adapters` | Read-only device sessions: SunSpec (Modbus FC03 only) and IEC 60870-5-104 (interrogation only) |
| `crates/flexpool-files` | Bounded, contained reads of the portfolio, scenarios and the alarm journal |
| `crates/flexpool-service` | The HTTP shell: configuration, authentication, limits, problem documents, W3C Trace Context |
| `crates/flexpool` | The offline command line. It never links the daemon (`check-layering`) |
| `services/flexpoold` | The daemon: REST (`schemas/openapi/flexpoold.json`), MCP (`/mcp`), signed webhooks, the event catalogue (`src/events.rs`), the stack's documents (`src/profiles/`), the flexibility market (`src/market/`), its journal outbox (`src/outbox.rs`), erasure (`src/erasure.rs`) |
| `web/desk/` | The operator desk (React, TypeScript, Playwright) |
| `schemas/openapi/` | The daemon's OpenAPI document, generated (`just openapi`) |
| `deploy/` | `compose.yaml` (the demo stack) and the Dockerfile, one final stage per daemon |
| `examples/` | Demo data: `portfolios/demo`, `portfolios/edge`, `scenarios/demo.toml`; `energybench/`, a ready entry of `ridge` for the public benchmark (a person sends it) |
| `rules/` | Dated market and alarm rules, each citing its source |
| `site/` | The Zola site; event schemas under `site/static/schemas/events/v1/` |

## Build and test

```sh
just ci                  # the gate: fmt, clippy -D warnings, tests, guards, deny, docs, site, OpenAPI drift, desk
cargo test --workspace   # Rust tests only
just openapi             # rewrite schemas/openapi/flexpoold.json after changing a route
cargo xtask check-all    # the repository guards
```

The `profiles` tests run the umbrella's `contracts/check.py` when `../open-utility-stack`
(or `FLEXPOOL_UMBRELLA`) and `uv` are present; otherwise they say so and pass.

## Rules that bind an agent here

- **No agent on the control path (D3, AUT-2).** Plans, orders, offers, limits, setpoints and
  settlements are computed by code (`flexpool-plan`, `market::offer`, `market::verify`). An
  agent may read and explain them (AUT-5), never produce or change one.
- **AUT-1 to AUT-4.** Every MCP tool is an OpenAPI operation with `x-mcp {tool, level}`; an
  operation without one is not exposed. flexpool's tools are `read`. Releasing day-ahead
  orders, sending a flexibility offer, halting and resuming are a person's decision: they
  move money or commit a price (AUT-3) and get no MCP tool. Never add `x-mcp` to a POST
  without a person deciding it, and never above `propose`.
- **G2, CE-3.** Inbound events are selected by `dataschema` alone, never by sender or `type`.
- **G7, CE-6.** Every emitted type is declared once in `src/events.rs` with its schema and
  classification, and every envelope is built there. Anything about one unit or meter in a
  home is `confidential`, `GDPR`, `standard`. An inbound event without a known
  classification is refused.
- **CE-1.** `source` names the deployment (`events.source`); consumers deduplicate on
  `source` + `id`.
- **G8.** Webhooks are signed with Standard Webhooks (`whsec_` secrets); every
  state-changing endpoint sits behind the daemon's authentication. Never log or commit a
  secret.
- **G9, D-018.** Depend on standalone and standards crates, never on another platform's
  crate (the exception is `ems-drv` until they are standalone). No crate flexpool
  might publish knows the stack: profile names and URNs live only in `services/flexpoold`.

## Never touch without a person

- **The command direction to devices.** `flexpool-adapters` reads only; adding a write, a
  setpoint or a command is a decision for people.
- **The journal** (any `*.jsonl` journal and its hash chain) and the `outbox/` spool beside it.
  Never rewrite, truncate or "fix" a record or a spooled event.
- **Dated rule packs** (`rules/*.toml`). They are legal and market data with validity dates; a
  new edition is a new entry, never an edit to a published one.
- **The portfolio files** (`portfolio.toml`, `assets.csv`, under `examples/portfolios/`): reviewed operator data.
- **Commits, tags and releases.** Prepare them; a person lands them.
