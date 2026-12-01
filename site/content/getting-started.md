+++
title = "Getting started"
description = "Run flexpoold in three minutes with Docker, then from source."
+++

## With Docker (three minutes)

```sh
git clone https://github.com/hupe1980/flexpool && cd flexpool
docker compose up -d --wait
curl -s localhost:8380/healthz
# {"status":"ok","version":"0.5.0","service":"flexpoold"}
```

The daemon listens on `127.0.0.1:8380` only. Every response carries an `x-request-id`; every error
is a [problem document](@/problems/_index.md) whose `type` links to the page that explains it.

```sh
curl -si localhost:8380/does-not-exist
# HTTP/1.1 404 Not Found
# content-type: application/problem+json
# {"type":".../problems/not-found/","title":"Not found","status":404,"code":"not-found",...}
docker compose down
```

The demo stack replays a market day on a test clock — see [Sandbox and scenarios](@/sandbox.md).

{{ <screenshot view="overview" alt="Overview: the open alarm, the connection to flexpoold, the sandbox scenario, the next gate with the time remaining, and the portfolio's feed-in, consumption and stored energy." dark={true} lang="en" /> }}

## From source

With Rust 1.100 and [`just`](https://just.systems):

```sh
just run                 # flexpoold on 127.0.0.1:8380
just ci                  # the full gate
```

## Two binaries

| Binary | What it does |
|---|---|
| `flexpoold` | The daemon: `flexpoold` (or `flexpoold serve`), `flexpoold check-config`, `flexpoold health` |
| `flexpool` | Offline tools: `portfolio check`, `portfolio demo`, `scenario check`, `scenario run`, `alarms verify`, `alarms secret`, `token new`, `health` |

`just install` puts `flexpool` on your path. It reads files only and never starts the daemon.

## Configuration

Settings come from defaults, an optional TOML file and `FLEXPOOL_*` environment variables, in
that order. `check-config` lists every setting with its value and where it came from, and reports
every problem at once:

```sh
flexpoold check-config --config flexpoold.example.toml
FLEXPOOL_LOG_LEVEL=debug flexpoold check-config
```

| Key | Default | Meaning |
|---|---|---|
| `http.listen` | `127.0.0.1:8380` | Listen address |
| `http.body_limit_bytes` | `1048576` | Maximum request body |
| `http.request_timeout_secs` | `30` | Maximum request duration |
| `http.header_read_timeout_secs` | `10` | Maximum time to read request headers |
| `http.max_in_flight` | `256` | Requests in flight before answering 503 |
| `shutdown.grace_secs` | `10` | Graceful shutdown window |
| `log.format` | `pretty` | `pretty` or `json` |
| `log.level` | `info` | Log filter |
| `docs.base_url` | `https://hupe1980.github.io/flexpool` | Base of problem page links |
| `portfolio.dir` | — | Directory with `portfolio.toml` and `assets.csv` ([Portfolio](@/portfolio.md)) |
| `desk.dir` | — | The built desk to serve at `/` ([Desk](@/desk.md)) |
| `sandbox.scenario` | — | Scenario file to replay on a test clock ([Sandbox](@/sandbox.md)) |
| `sandbox.allow_remote` | `false` | Allow clock control when listening beyond loopback |
| `auth.trusted_networks` | `127.0.0.0/8,::1/128` | Peers that need no token (unless the request was forwarded) |
| `auth.token_hashes` | — | SHA-256 of accepted bearer tokens, comma-separated (secret) |
| `auth.proxy_user_header` | — | Identity header set by a trusted reverse proxy |
| `http.allowed_hosts` | `localhost,127.0.0.1,::1` | Host names answered to — add the public name behind a proxy (guards against DNS rebinding) |
| `journal.path` | — | The journal: alarms, trading and what the market owes its receivers, kept across restarts; required with `events.webhooks` ([Alarms](@/alarms.md#the-journal)) |
| `alarms.webhooks` | — | Webhook URLs for paging, comma-separated ([Alarms](@/alarms.md#paging)) |
| `alarms.webhook_secret` | — | Standard Webhooks secret `whsec_…` (secret) |
| `alarms.webhook_priority` | `2` | Page priorities up to this number |
| `alarms.desk_url` | — | Desk URL for links in pages |
| `events.source` | — | CloudEvents `source`: a URI naming this deployment; required once events are sent ([Events](@/events.md)) |
| `events.webhooks` | — | Webhook URLs for market events (prognoses, offers, erasure confirmations), comma-separated; delivered from the journal ([Flexibility market](@/flexibility.md#delivered-exactly-as-recorded)) |
| `events.webhook_secret` | — | Standard Webhooks secret signing them (secret) |
| `events.inbound_secrets` | — | Secrets that may sign events sent to `POST /api/v1/events` (secret) |
| `flex.domain` | — | Our UFTP domain; empty: no offers ([Flexibility market](@/flexibility.md)) |
| `flex.price_eur_per_mwh` | `150` | Offer price per MWh of offered flexibility |
| `flex.min_activation_factor` | `1` | Smallest share the grid operator may order |
| `erasure.consumer` | `flexpool` | Name in erasure confirmations ([Data protection](@/privacy.md)) |
| `erasure.pending_file` | — | Keeps erasures that wait for a person across restarts |
| `plan.round_trip_percent` | `88` | Battery round-trip efficiency, 50–100 % ([Plan](@/plan.md#settings)) |
| `plan.cycle_cost` | `0` | Cost per MWh discharged, 0–1,000 €/MWh |
| `book.max_order_mw` | `0` | Pre-trade limit: largest order, MW (0: rated power) ([Book](@/book.md#limits)) |
| `book.max_day_buy_eur` | `0` | Pre-trade limit: largest worst-case purchase per day, € (0: none) |

Exit codes: `0` success · `1` unhealthy · `2` configuration problems · `3` the listen address is taken.
