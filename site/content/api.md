+++
title = "API"
description = "flexpoold's REST API by topic: portfolio, telemetry, forecast, plan, book, flexibility and events, described in OpenAPI 3.1."

[extra]
seo_title = "REST API reference · flexpool"
+++

The machine-readable description is served by every daemon at `/api/v1/openapi.json`
(OpenAPI 3.1) and committed in the repository as `schemas/openapi/flexpoold.json`.

| Method | Path | Answer |
|---|---|---|
| `GET` | `/healthz` | `{"status":"ok","version":"…","service":"flexpoold"}` |
| `GET` | `/api/v1/openapi.json` | The OpenAPI 3.1 document |

## Sandbox (scenario mode only)

| Method | Path | Answer |
|---|---|---|
| `GET` | `/api/v1/sandbox/clock` | The test clock: `now`, scenario, day, next event, end |
| `POST` | `/api/v1/sandbox/clock/advance` | `{"to":"next-gate"}` or an RFC 3339 instant → `now` and the events passed |
| `GET` | `/api/v1/market/day-ahead/prices?day=` | Day-ahead prices as known at the test clock, with time unit and rule — or [`425 not-yet-known`](@/problems/not-yet-known.md) |

See [Sandbox and scenarios](@/sandbox.md).

## Portfolio

Present when `portfolio.dir` is set — see [Portfolio](@/portfolio.md). Peers outside
`auth.trusted_networks` need a bearer token, or get [`401 unauthorized`](@/problems/unauthorized.md).

| Method | Path | Answer |
|---|---|---|
| `GET` | `/api/v1/portfolio` | Pools with asset counts, kinds, MW and MWh, reserve groups; totals |
| `GET` | `/api/v1/assets?pool=&kind=&q=&after=&limit=` | A page of assets (`limit` ≤ 500, `q` ≤ 64 characters, matching id, MaLo, SR-ID or TR-ID) and the cursor `next` |
| `GET` | `/api/v1/assets/{id}` | One asset with its technical unit, reserve group, pool, owner and slices |

Without a portfolio these answer [`404 not-found`](@/problems/not-found.md) and say why.

## Telemetry

Present with a portfolio — see [Telemetry](@/telemetry.md#api). In scenario mode every answer is
as of the test clock.

| Method | Path | Answer |
|---|---|---|
| `GET` | `/api/v1/telemetry` | Feed-in, consumption, net, stored energy and assets by quality, per pool and in total |
| `GET` | `/api/v1/assets/{id}/telemetry?day=` | Latest values, the day's quarter hours up to now, the last 15 minutes |
| `GET` | `/api/v1/connections` | Connections with state, last value, counters and last errors |

Asset rows carry their `quality` now, and `/api/v1/assets?quality=` filters by it.

## Alarms

Present with a portfolio — see [Alarms](@/alarms.md#api): alarms, acknowledge, shelve, handover,
notes, the journal and paging deliveries. Actions take JSON bodies only.

## Forecast

See [Forecast](@/forecast.md).

| Method | Path | Answer |
|---|---|---|
| `GET` | `/api/v1/forecasts/day-ahead?day=&model=` | A day's quantile forecast (`ensemble` by default), with `issued_at`, `gate` and `late` |
| `POST` | `/api/v1/forecasts/day-ahead` | Submit your model's forecast; the issue time is the server's |
| `GET` | `/api/v1/forecasts/day-ahead/board?days=` | Every model scored on the last 1–28 days with known prices, with intervals, tests against the reference and the best set |

## Plan

See [Plan](@/plan.md). Paper only.

| Method | Path | Answer |
|---|---|---|
| `GET` | `/api/v1/plan/day-ahead?day=&model=&risk=` | Per battery pool: schedule, state of charge, water values, protective limit orders, revenue across scenarios; `committed` from the gate on; `result` per pool once prices are published |
| `GET` | `/api/v1/plan/day-ahead/backtest?model=&risk=` | The last 14 days with prices, each planned at its gate: paper, perfect foresight, capture per pool |
| `GET` | `/api/v1/plan/intraday/backtest?day=&model=&risk=` | Per [intraday auction](@/book.md#expected-and-earned), the last 14 days on paper: expected and earned |
| `GET` | `/api/v1/plan/day-ahead/why?pool=&start=` | The facts and binding limits behind one unit ([Explanations](@/explanations.md)) |
| `GET` | `/api/v1/plan/day-ahead/what-if?pool=&change=[&start=]` | The pool re-solved with one changed setting; without `start`, `at` is the largest change ([Explanations](@/explanations.md)) |

## Book

See [Book](@/book.md): pre-trade checks, the day-ahead, balancing and intraday releases, replays, the
kill switch, positions, the Fahrplan CSV, the nomination and the trading controls under
`/api/v1/book/…`. Actions take JSON only.

## Prequalification and real time

See [Prequalification](@/pq.md#api) (`/api/v1/pq/…`) and [Real-time reserve](@/realtime.md#api)
(`/api/v1/rt/…`).

## Events and the flexibility market

See [Events](@/events.md) and [Flexibility market](@/flexibility.md).

| Method | Path | What |
|---|---|---|
| `POST` | `/api/v1/events` | Signed CloudEvents, one or a batch: flexibility requests, orders and settlements, erasures |
| `GET` | `/api/v1/flex/requests` | Received requests and the offer drafted for each |
| `GET` | `/api/v1/flex/offers` | Drafts and sent offers, with their split per battery |
| `POST` | `/api/v1/flex/offers/{id}/send` | Send a draft (a person's decision) |
| `GET` | `/api/v1/flex/orders` | Received orders |
| `GET` | `/api/v1/flex/settlements` | Settlements and the verdict on each |
| `GET` | `/api/v1/flex/deliveries` | What the market sent, per receiver: pending, delivered or failed — rebuilt from the journal after a restart |
| `POST` | `/api/v1/flex/deliveries/resend` | Send a failed delivery again, same id and bytes (a person's decision) |
| `GET` | `/api/v1/erasures` | Erasures and where each stands ([Data protection](@/privacy.md)) |

## MCP

`POST /mcp` serves the read operations that declare `x-mcp` as Model Context Protocol tools.
See [Agents and MCP](@/agents.md).

## Errors

Every error is `application/problem+json` (RFC 9457) with a stable `code` and the request id:

```json
{
  "type": "https://hupe1980.github.io/flexpool/problems/not-found/",
  "title": "Not found",
  "status": 404,
  "code": "not-found",
  "request_id": "01JF…"
}
```

The `request_id` is also in the `x-request-id` header and in the daemon's logs, so an operator can
find the matching log line. Internal detail is never returned. [All codes →](@/problems/_index.md)

## Limits

| Limit | Default | Answer when exceeded |
|---|---|---|
| Request body | 1 MiB | 413 [`payload-too-large`](@/problems/payload-too-large.md) |
| Request duration | 30 s | 408 [`timeout`](@/problems/timeout.md) |
| Requests in flight | 256 | 503 [`overloaded`](@/problems/overloaded.md) |
| Request headers | 16 KiB, read within 10 s | connection closed |
