+++
title = "Book"
description = "Between plan and market: pre-trade checks, the release with its digest on the journal, the kill switch, positions after the auction and the Fahrplan. Paper only."
+++

The plan says what would be good to do. The book is where a person decides it: the checks, the
release, the kill switch — and after the auction, what was bought and sold. Nothing goes to a market
yet; the release is the record a market connection will send.

## In the desk

{{ <screenshot view="book" alt="Book during delivery: the release of 68 orders with its digest, positions after the auction per pool, and a battery trip in Pool Nord with buy proposals for the next hour." eager={true} lang="en" /> }}

*Book* (<kbd>g</kbd> <kbd>b</kbd>):

- **Pre-trade checks** for the plan chosen in *Plan* (model and risk): largest order, largest purchase
  of the day, limits within the market's price limits, orders on the day's market time units, gate
  still open, trading not halted. Each with its number and limit.
- **Release** — one button, enabled only when every check passes. The release names who, when, the
  plan, the energy and the worst-case purchase, and a SHA-256 digest of the exact order set.
  *Recompute* recomputes it from the journal record alone ([Explanations](@/explanations.md)).
- **The kill switch** — *Halt trading*, always in reach, with a reason. A red banner appears on every
  view; released orders whose gate is still open are withdrawn; no release is possible until someone
  resumes, again with a reason. Withdrawn orders stay withdrawn.
- **After the auction** — per pool MWh bought and sold, the paper result and how many orders filled,
  the **Fahrplan** as CSV and the **nomination** as JSON, and per pool where its Fahrplan goes.
  Without a release: *Nicht freigegeben — es wurde nichts gehandelt.*
- **IDA1** — after the day-ahead results, the plan is solved again against them and offered as a
  correction for the first intraday auction (gate 15:00 the day before): per pool the change, its
  expected gain with P10–P90, the checks on the position after it, and *Release IDA1 orders*
  ([IDA1](#ida1-the-first-intraday-auction)). After its results each position shows the day-ahead
  and the IDA1 part.
- **Trading controls** — every control between plan and market with its values now, gaps first,
  and a Markdown download for the control documentation ([Trading controls](@/controls.md)).

Every release, withdrawal, halt and resume is a line on the [journal](@/alarms.md#the-journal) —
chained, verified at start, and listed under *Trading* in the *Handover*.

## Limits

| Setting | Default | Meaning |
|---|---|---|
| `book.max_order_mw` | `0` | Largest order in MW; 0 means the pool's rated power. Also a hard power limit of the plan, so the plan never proposes what the book would refuse. |
| `book.max_day_buy_eur` | `0` | Largest worst-case purchase of a day: Σ buy MW × limit price × hours, €. 0 means none. |

Out-of-range values stop the daemon at start. Checks run on the server in the same critical section
that records the release — the desk's preview is a courtesy, not the control.

## API

| Method | Path | Answer |
|---|---|---|
| `GET` | `/api/v1/book/day-ahead?day=&model=&risk=` | Halt state, checks for that plan, the release, positions after publication |
| `POST` | `/api/v1/book/day-ahead/release` | `{day, model, risk}` → released, or [`409 conflict`](@/problems/conflict.md) naming the halt, the gate or the failing check |
| `POST` | `/api/v1/book/intraday/release` | `{day}` → the IDA1 change released, or [`409 conflict`](@/problems/conflict.md) naming the missing day-ahead release, an earlier IDA1 release, the halt, the gate or the failing check |
| `GET` | `/api/v1/book/halt` | `{halted, since, by, reason}` |
| `POST` | `/api/v1/book/halt` · `/api/v1/book/resume` | `{reason}` (1–500 characters) |
| `GET` | `/api/v1/book/day-ahead/delivery?day=` | Fahrplan against measured delivery per pool and quarter ([Delivery](@/delivery.md)) |
| `GET` | `/api/v1/book/day-ahead/schedule.csv?day=` | The Fahrplan: `pool,start_utc,end_utc,mw` per quarter hour, sell positive; `425` before publication |
| `GET` | `/api/v1/book/day-ahead/nomination?day=` | The nomination for mako: per pool the route and whole kW per quarter and direction |
| `GET` | `/api/v1/book/controls?day=` | Every control with its values now, gaps first, and their fingerprint ([Trading controls](@/controls.md)) |

```sh
curl -s -XPOST localhost:8380/api/v1/book/halt -H 'content-type: application/json' \
     -d '{"reason":"venue outage"}'
```

## IDA1: the first intraday auction

IDA1 closes at 15:00 the day before. After the day-ahead results, each pool is re-planned against
them and the IDA1 price scenarios, starting from its released position:

- **Only the change.** The orders are the difference between re-plan and day-ahead position.
- **Only when it pays.** A pool whose expected gain is below `plan.ida_min_gain_eur` keeps its
  position.
- **Deterministic.** Decided as of the day-ahead publication, so every read is the same plan.
- **Checked after the change.** Net order size per quarter, day-ahead plus IDA1 purchases, the IDA
  price range (±9,999 €/MWh), the IDA1 gate, the halt.
- **Released once, by a person.** The journal line `released-ida1` names the day-ahead digest it
  corrects; a halt before 15:00 withdraws it. After the IDA1 results, Fahrplan, nomination and
  delivery follow both auctions.

| Setting | Default | Meaning |
|---|---|---|
| `plan.ida_min_gain_eur` | `50` | Least expected gain per pool for an IDA1 change, € (0–100,000) |

## The Fahrplan

The CSV has one row per pool and quarter hour of the Berlin day (92, 96 or 100) with the filled MW —
sold positive, bought negative — from the released orders executed against the published prices; an
hourly product fills its four quarters. Text cells are quoted and a leading `=`, `+`, `-`, `@` is
neutralised, so the file is safe to open in a spreadsheet.

The **nomination** is what mako turns into the ENTSO-E schedule (ESS) and sends to the TSO over AS4;
flexpool sends nothing itself. Per pool it carries the route frozen at release and two series of
whole kW, never negative:

| Series | Out party | In party |
|---|---|---|
| `sell_kw` | `balance_group` (the pool) | `counterparty` |
| `buy_kw` | `counterparty` | `balance_group` |

The ESS sender is `balance_group`, the receiver `tso`, the area `control_area`, the AS4 recipient
`tso_mp_id`. Both files come from the same quarters, so `sell_kw − buy_kw` is the CSV's MW in kW. A
pool with `"route": null` cannot be nominated.

### A nomination that cannot drift

What mako sends must not change under it. So the release **freezes each pool's
[route](@/portfolio.md)** — balance group, counterparty, area, TSO — and the journal record carries
them with their SHA-256 (`routes=sha256:…`). A portfolio edited after the release changes the next
release, never this one: *Book* marks such a pool *Route changed since release* and shows the new
route as the one *From the next release*; the positions carry it as `next_route`.

| Field | Means |
|---|---|
| `revision` | SHA-256 over the day, its quarters and per pool the id, the frozen route and both series. Equal on every read of one release: mako treats an equal revision as a retry and sends a new one when it changes |
| `release.digest` | The order set's SHA-256, as recorded at release |

A release survives a restart: with `journal.path`, flexpoold restores the last release of every
recent day from the journal on the first read — the orders re-planned from the record and checked
against its digest, the routes taken from the record and checked against their fingerprint — so the
nomination after a restart has the same revision as before it. *Recompute*
([Explanations](@/explanations.md)) also reports whether today's portfolio still has the recorded
routes; that does not change its verdict on the orders.

## Delivery

During the delivery day *Book* shows the Fahrplan against the batteries' measured power, the
deviation and its value — see [Delivery](@/delivery.md).
