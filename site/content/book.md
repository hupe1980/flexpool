+++
title = "Book"
description = "Between plan and market: pre-trade checks, the release with its digest on the journal, the kill switch, positions after the auction and the Fahrplan. Paper only."
+++

The plan says what would be good to do. The book is where a person decides it: the checks, the
release, the kill switch — and after the auction, what was bought and sold. Nothing goes to a market
yet; the release is the record a market connection will send.

## In the desk

{{ <screenshot view="buch" alt="Book during delivery: the release of 68 orders with its digest, positions after the auction per pool, and a battery trip in Pool Nord with buy proposals for the next hour." eager={true} lang="en" /> }}

*Buch* (<kbd>g</kbd> <kbd>b</kbd>):

- **Pre-trade checks** for the plan chosen in *Plan* (model and risk): largest order, largest purchase
  of the day, limits within the market's price limits, orders on the day's market time units, gate
  still open, trading not halted. Each with its number and limit.
- **Release** — one button, enabled only when every check passes. The release names who, when, the
  plan, the energy and the worst-case purchase, and a SHA-256 digest of the exact order set.
  *Nachrechnen* recomputes it from the journal record alone ([Begründung](@/begruendung.md)).
- **The kill switch** — *Handel anhalten*, always in reach, with a reason. A red banner appears on every
  view; released orders whose gate is still open are withdrawn; no release is possible until someone
  resumes, again with a reason. Withdrawn orders stay withdrawn.
- **After the auction** — per pool MWh bought and sold, the paper result and how many orders filled,
  and the **Fahrplan** as CSV. Without a release: *Nicht freigegeben — es wurde nichts gehandelt.*

Every release, withdrawal, halt and resume is a line on the [journal](@/alarms.md#the-journal) —
chained, verified at start, and listed under *Handel* in the *Übergabe*.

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
| `GET` | `/api/v1/book/halt` | `{halted, since, by, reason}` |
| `POST` | `/api/v1/book/halt` · `/api/v1/book/resume` | `{reason}` (1–500 characters) |
| `GET` | `/api/v1/book/day-ahead/delivery?day=` | Fahrplan against measured delivery per pool and quarter ([Delivery](@/delivery.md)) |
| `GET` | `/api/v1/book/day-ahead/schedule.csv?day=` | The Fahrplan: `pool,start_utc,end_utc,mw`, sell positive; `425` before publication |

```sh
curl -s -XPOST localhost:8080/api/v1/book/halt -H 'content-type: application/json' \
     -d '{"reason":"venue outage"}'
```

## The Fahrplan

One row per pool and market time unit with the filled MW — sold positive, bought negative — from the
released orders executed against the published prices. Text cells are quoted and a leading `=`, `+`,
`-`, `@` is neutralised, so the file is safe to open in a spreadsheet. The ENTSO-E scheduling document
belongs in mako's AS4 Fahrplan service; flexpool will hand its schedule over there.

## Delivery

During the delivery day *Buch* shows the Fahrplan against the batteries' measured power, the
deviation and its value — see [Delivery](@/delivery.md).
