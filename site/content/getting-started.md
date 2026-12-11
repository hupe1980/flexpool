+++
title = "Getting started"
description = "Run the flexpool daemon and operator desk in three minutes with Docker, or build them from source."

[extra]
seo_title = "Run a virtual power plant locally · flexpool"
+++

## With Docker (three minutes)

```sh
git clone https://github.com/hupe1980/flexpool && cd flexpool
just demo                 # docker compose -f deploy/compose.yaml up -d --build --wait
curl -s localhost:8380/healthz
# {"status":"ok","version":"0.11.0","service":"flexpoold"}
```

The stack runs both services: `flexpoold` on `127.0.0.1:8380` and the real-time core `flexrtd`
as a group of three on `127.0.0.1:8390`–`8392` ([Real-time reserve](@/realtime.md)), on loopback only.
Every response carries an `x-request-id`; every error
is a [problem document](@/problems/_index.md) whose `type` links to the page that explains it.

```sh
curl -si localhost:8380/does-not-exist
# HTTP/1.1 404 Not Found
# content-type: application/problem+json
# {"type":".../problems/not-found/","title":"Not found","status":404,"code":"not-found",...}
just demo-down            # docker compose -f deploy/compose.yaml down; -v also forgets the conduit's keys
```

The demo stack replays a market day on a test clock — see [Sandbox and scenarios](@/sandbox.md).

{{ <screenshot view="overview" alt="Overview: the open alarm, the connection to flexpoold, the sandbox scenario, the next gate with the time remaining, and the portfolio's feed-in, consumption and stored energy." dark={true} lang="en" /> }}

## Container images

Each release publishes one image per daemon for x86-64 and ARM: `ghcr.io/hupe1980/flexpoold` with the
desk, and `ghcr.io/hupe1980/flexrtd`. They hold no shell, run as a non-root user and carry an SBOM and
build provenance. The demo day and desk without building anything:

```sh
docker run --rm -p 127.0.0.1:8380:8380 \
  -e FLEXPOOL_SANDBOX_SCENARIO=/usr/share/flexpool/scenarios/demo.toml \
  -e FLEXPOOL_PORTFOLIO_DIR=/usr/share/flexpool/portfolios/demo \
  -e FLEXPOOL_SANDBOX_ALLOW_REMOTE=true \
  -e FLEXPOOL_AUTH_TRUSTED_NETWORKS=172.16.0.0/12,192.168.0.0/16 \
  ghcr.io/hupe1980/flexpoold:latest
```

Inside a container the daemon listens on all interfaces, so it asks for trusted networks or API tokens.
The command trusts Docker's own networks and publishes the port on loopback only.

## From source

With Rust 1.100 and [`just`](https://just.systems):

```sh
just dev                 # flexpoold on 127.0.0.1:8380
just ci                  # the full gate
```

## Binaries

| Binary | What it does |
|---|---|
| `flexpoold` | The daemon: `flexpoold` (or `flexpoold serve`), `flexpoold check-config`, `flexpoold health` |
| `flexrtd` | The real-time core ([Real-time reserve](@/realtime.md)): `flexrtd` (or `flexrtd serve`), `flexrtd check-config`, `flexrtd keygen`, `flexrtd pair`, `flexrtd health` |
| `flexpool` | Offline tools: `portfolio check`, `portfolio summary`, `portfolio demo`, `scenario check`, `scenario run`, `prices url`, `prices import` ([real prices](@/sandbox.md#real-data)), `forecast day`, `forecast board` ([on real prices](@/forecast.md#on-real-prices)), `backtest` ([what each auction earned](@/book.md#expected-and-earned)), `alarms verify`, `alarms secret`, `token new`, `health` |

`just install` puts `flexpool` on your path. It reads files only and never starts a daemon.

## Configuration

Settings come from defaults, an optional TOML file and `FLEXPOOL_*` environment variables, in
that order. `check-config` lists every setting with its value and where it came from, and reports
every problem at once:

```sh
flexpoold check-config --config flexpoold.example.toml
FLEXPOOL_LOG_LEVEL=debug flexpoold check-config
```

Every secret setting can also come from a file: `FLEXPOOL_<NAME>_FILE`, e.g.
`FLEXPOOL_AUTH_TOKEN_HASHES_FILE=/run/secrets/tokens`, minus a trailing line break. Setting both
forms is refused; `check-config` names the source, never the value.

| Key | Default | Meaning |
|---|---|---|
| `http.listen` | `127.0.0.1:8380` | Listen address |
| `http.body_limit_bytes` | `1048576` | Maximum request body |
| `http.request_timeout_secs` | `30` | Maximum request duration |
| `http.header_read_timeout_secs` | `10` | Maximum time to read request headers |
| `http.max_in_flight` | `256` | Requests in flight before answering 503 |
| `shutdown.grace_secs` | `10` | Graceful shutdown window |
| `log.format` | `text` | `text` for people, `json` for log shipping (`LOG_FORMAT`) |
| `log.level` | `info` | Log filter (`RUST_LOG`) |
| `docs.base_url` | `https://hupe1980.github.io/flexpool` | Base of problem page links |
| `portfolio.dir` | — | Directory with `portfolio.toml` and `assets.csv` ([Portfolio](@/portfolio.md)) |
| `desk.dir` | — | The built desk to serve at `/` ([Desk](@/desk.md)) |
| `sandbox.scenario` | — | Scenario file to replay on a test clock ([Sandbox](@/sandbox.md)) |
| `sandbox.allow_remote` | `false` | Allow clock control when listening beyond loopback |
| `auth.trusted_networks` | `127.0.0.0/8,::1/128` | Peers that need no token (unless the request was forwarded) |
| `auth.token_hashes` | — | SHA-256 of accepted bearer tokens, comma-separated (secret) |
| `auth.proxy_user_header` | — | Identity header set by a trusted reverse proxy |
| `http.allowed_hosts` | `localhost,127.0.0.1,::1` | Host names answered to — add the public name behind a proxy (guards against DNS rebinding) |
| `ops.listen` | — | A second listener with only `/livez`, `/readyz` and `/metrics`, without authentication, e.g. `127.0.0.1:8381` ([Operations](#operations)) |
| `journal.path` | — | The journal: alarms, trading and what the market owes its receivers, kept across restarts; required with `flex.markets` or `erasure.webhooks` ([Alarms](@/alarms.md#the-journal)) |
| `alarms.webhooks` | — | Webhook URLs for paging, comma-separated ([Alarms](@/alarms.md#paging)) |
| `alarms.webhook_secret` | — | Standard Webhooks secret `whsec_…` (secret) |
| `alarms.webhook_priority` | `2` | Page priorities up to this number |
| `alarms.desk_url` | — | Desk URL for links in pages |
| `events.source` | — | CloudEvents `source`: a URI naming this deployment; required once events are sent ([Events](@/events.md)) |
| `events.inbound_secrets` | — | Secrets that may sign events sent to `POST /api/v1/events` (secret) |
| `flex.domain` | — | Our UFTP domain; empty: no offers ([Flexibility market](@/flexibility.md)) |
| `flex.markets` | — | Each grid operator's market, `domain=URL`, comma-separated: its offers and D-Prognoses go there and nowhere else ([Flexibility market](@/flexibility.md#one-market-per-grid-operator)) |
| `flex.market_secrets` | — | The secret each operator issued, `domain=whsec_…`, one per market (secret) |
| `flex.price_eur_per_mwh` | `150` | Offer price per MWh of offered flexibility |
| `flex.min_activation_factor` | `1` | Smallest share the grid operator may order |
| `erasure.consumer` | `flexpool` | Name in erasure confirmations ([Data protection](@/privacy.md)) |
| `erasure.pending_file` | — | Keeps erasures that wait for a person across restarts |
| `erasure.webhooks` | — | Where erasure confirmations go, comma-separated (empty: only recorded) |
| `erasure.webhook_secret` | — | Standard Webhooks secret signing them (secret) |
| `plan.round_trip_percent` | `88` | Battery round-trip efficiency, 50–100 % ([Plan](@/plan.md#settings)) |
| `plan.cycle_cost` | `0` | Cost per MWh discharged, 0–1,000 €/MWh |
| `plan.ida_min_gain_eur` | `50` | Least expected gain per pool for an intraday auction to be traded, € |
| `plan.reserve_n_minus_1` | `on` | Reserve per direction at most the group's power without its largest battery |
| `rt.signing_key` | — | Ed25519 key signing the plans `flexrtd` fetches (secret) ([Real-time reserve](@/realtime.md)) |
| `rt.core_public_key` | — | `flexrtd`'s public key; its reports must verify against it |
| `book.max_order_mw` | `0` | Pre-trade limit: largest order, MW (0: rated power) ([Book](@/book.md#limits)) |
| `book.max_day_buy_eur` | `0` | Pre-trade limit: largest worst-case purchase per day, € (0: none) |

Exit codes: `0` success · `1` unhealthy · `2` configuration problems · `3` the listen address is taken.

## Operations

- **Logs** go to stdout, `text` or `json`. `LOG_FORMAT` and `RUST_LOG` work as everywhere in the
  stack; `FLEXPOOL_LOG_FORMAT` and `FLEXPOOL_LOG_LEVEL` win over them.
- **Traces** leave over OTLP/HTTP only when `OTEL_EXPORTER_OTLP_ENDPOINT` is set (the other
  `OTEL_EXPORTER_OTLP_*` variables configure the exporter). Only two spans leave: a request
  (method, route template, status) and a webhook delivery (event type, receiver, status) —
  never a URL, a secret or a person. See [Events](@/events.md#tracing).
- **Probes and metrics**: `/healthz`, `/livez` and `/readyz` are open on the API port for the
  orchestrator; `/metrics` (Prometheus text) is authenticated like the API. `ops.listen` serves the
  probes and `/metrics` on a second address without authentication, for a scraper on a private
  network.
- **Before going live**, *Book › Trading controls* lists every control that does not act yet —
  no journal, no paging, no daily purchase limit — with the key that closes it
  ([Trading controls](@/controls.md)).
