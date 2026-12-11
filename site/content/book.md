+++
title = "Book"
description = "Between plan and market: pre-trade checks, a release a person makes, the kill switch, positions after the auction and the Fahrplan. Paper only."

[extra]
seo_title = "Pre-trade checks, release and kill switch · flexpool"
+++

The plan says what would be good to do. The book is where a person decides it: the checks, the
release, the kill switch — and after the auction, what was bought and sold. Nothing goes to a market: the
release is a journaled record.

## In the desk

{{ <screenshot view="book" alt="Book during delivery: the awarded balancing reserve folded to one line, the day-ahead release of 76 orders with its digest, positions after the auction per pool, and a battery trip in Pool Nord with buy proposals for the next hour." eager={true} lang="en" /> }}

*Book* (<kbd>g</kbd> <kbd>b</kbd>):

- **Balancing reserve** — before the day-ahead, the FCR and aFRR capacity bids per pool and
  4-hour block: MW, capacity price, how often that price would have been awarded, the aFRR energy
  price, and per block how much of the power allowed per direction is committed. After the results
  each bid shows its award ([Balancing](#balancing-fcr-and-afrr)).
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
| `POST` | `/api/v1/book/balancing/release` | `{day, model, risk}` → the bids whose gate is open released, or [`409 conflict`](@/problems/conflict.md) naming an earlier release, the halt, both gates passed or the failing check |
| `GET` | `/api/v1/book/balancing/replay?day=` | The balancing release recomputed from its journal record: `identical` and both digests |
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

## Balancing: FCR and aFRR

The capacity auctions close before the day-ahead: FCR at 08:00, aFRR at 09:00 the day before, in
six 4-hour products. Every pool with a [reserve group](@/portfolio.md) of batteries offers from the
same storage plan as its energy:

- **Chosen with the energy plan.** The optimiser weighs each MW of reserve against the mean past
  clearing price, in whole MW. The power for the reserve is kept free in its direction, and its
  energy is kept in store as the TSOs' prequalification conditions ask: 20 minutes of FCR power
  on each side of the charge (their equations 3.7 and 3.8), 60 minutes of aFRR power.
- **Priced from what it costs.** What one more MW of reserve costs the energy plan is the bid's
  floor. FCR is pay-as-cleared, so it bids that cost. aFRR is pay-as-bid, so it bids the price that
  earned most against past clearing prices. The aFRR energy price comes from the block's water
  values.
- **Secured.** Per direction at most the reserve group's power without its largest battery (N-1),
  and FCR at most 80 % of the batteries' power. A group with one battery offers nothing under N-1,
  and the card says so.
- **Released once, by a person.** *Release bids* covers the families whose gate is still open,
  after every check. The journal line `released-balancing` carries every input a replay needs. A
  halt before a gate withdraws that family.
- **Held in the day-ahead.** Until the results, the day-ahead plan keeps all released reserve free.
  After them it keeps only the awarded MW. The day-ahead release records the reserve it kept
  (`reserve.<pool>=…`), so its replay holds the same.

| Setting | Default | Meaning |
|---|---|---|
| `plan.reserve_n_minus_1` | `on` | Reserve per direction at most the group's power without its largest battery |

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

The ESS sender is `sender`, the receiver `tso`, the area `control_area`, the AS4 recipient
`tso_mp_id`. Both files come from the same quarters, so `sell_kw − buy_kw` is the CSV's MW in kW. A
pool with `"route": null` cannot be nominated.

### A nomination that cannot drift

The release freezes each pool's [route](@/portfolio.md) (sender, balance group, counterparty, area,
TSO) and journals it with its SHA-256 (`routes=sha256:…`). A later portfolio edit applies from the
next release: *Book* marks the pool *Route changed since release*, and positions carry it as
`next_route`.

| Field | Means |
|---|---|
| `revision` | SHA-256 over the day, its quarters and per pool the id, the frozen route and both series. Equal on every read of one release: mako treats an equal revision as a retry and sends a new one when it changes |
| `release.digest` | The order set's SHA-256, as recorded at release |

With `journal.path`, a release survives a restart: orders and routes are restored from the record
and checked against their digests, so the nomination keeps its revision.

## Delivery

During the delivery day *Book* shows the Fahrplan against the batteries' measured power, the
deviation and its value — see [Delivery](@/delivery.md).

## Real-time reserve

With `rt.core_public_key` set, *Book* also shows what the real-time core `flexrtd` does with the
awarded aFRR, second by second, as its signed reports say. It is read only — see
[Real-time reserve](@/realtime.md).
