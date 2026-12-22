+++
title = "Book"
description = "Between plan and market: pre-trade checks, a release a person makes, the three intraday auctions, the kill switch, the Fahrplan and the TSO's answer to it. Paper only."

[extra]
seo_title = "Intraday auctions, pre-trade checks, kill switch · flexpool"
+++

The plan says what would be good to do. The book is where a person decides it: the checks, the
release, the kill switch — and after the auction, what was bought and sold. Nothing goes to a market: the
release is a journaled record.

## In the desk

{{ <screenshot view="book" alt="Book during delivery: the three intraday auctions released, each pool's position per auction, and a battery trip in Pool Nord with buy proposals for the next hour." eager={true} lang="en" /> }}

*Book* (<kbd>g</kbd> <kbd>b</kbd>):

- **Balancing reserve** — before the day-ahead, the FCR and aFRR capacity bids per pool and
  4-hour block: MW, capacity price, how often that price would have been awarded, the aFRR energy
  price, and per block how much of the power allowed per direction is committed. After the results
  each bid shows its award ([Balancing](#balancing-fcr-and-afrr)).
- **Pre-trade checks** for the plan chosen in *Plan* (model and risk): largest order, largest purchase
  of the day, limits within the market's price limits, orders on the day's market time units, the
  batteries can follow the plan ([Plan](@/plan.md#what-the-batteries-can-carry)), gate still open,
  trading not halted. Each with its number and limit.
- **Release** — one button, enabled only when every check passes. The release names who, when, the
  plan, the energy and the worst-case purchase, and a SHA-256 digest of the exact order set.
  *Recompute* recomputes it from the journal record alone ([Explanations](@/explanations.md)).
- **The kill switch** — *Halt trading*, always in reach, with a reason. A red banner appears on every
  view; released orders whose gate is still open are withdrawn; no release is possible until someone
  resumes, again with a reason. Withdrawn orders stay withdrawn.
- **After the auction** — per pool MWh bought and sold, the paper result and how many orders filled,
  the **Fahrplan** as CSV and the **nomination** as JSON, and per pool where its Fahrplan goes.
  Without a release: *Not released — nothing was traded.*
- **Intraday auctions** — IDA1, IDA2 and IDA3 side by side with their gates, opened on the one that is
  open: per pool the change worth trading, its expected gain with P10–P90, the checks on the position
  after it, the release, and what that auction earned on the last 14 days
  ([Intraday auctions](#intraday-auctions)). After each auction's results the positions show its part.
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
| `POST` | `/api/v1/book/intraday/release` | `{auction, day}` (`ida1`, `ida2`, `ida3`) → that auction's change released, or [`409 conflict`](@/problems/conflict.md) naming the missing day-ahead release, an earlier release for it, the halt, the gate or the failing check |
| `GET` | `/api/v1/plan/intraday/backtest?day=&model=&risk=` | Per auction over the last 14 days on paper: expected and earned, days won and lost, cancellations |
| `GET` | `/api/v1/book/halt` | `{halted, since, by, reason}` |
| `POST` | `/api/v1/book/halt` · `/api/v1/book/resume` | `{reason}` (1–500 characters) |
| `GET` | `/api/v1/book/day-ahead/delivery?day=` | Fahrplan against measured delivery per pool and quarter ([Delivery](@/delivery.md)) |
| `GET` | `/api/v1/book/day-ahead/schedule.csv?day=` | The Fahrplan: `pool,start_utc,end_utc,mw` per quarter hour, sell positive; `425` before publication |
| `GET` | `/api/v1/book/day-ahead/nomination?day=` | The nomination for mako: per pool the route and whole kW per quarter and direction |
| `GET` | `/api/v1/book/day-ahead/acceptance?day=` | What came of the Fahrplan per Bilanzkreis: delivered, rejected or accepted, with every confirmed difference |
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

## Intraday auctions

Europe's three coupled intraday auctions (SIDC) trade quarter hours after the day-ahead. In each of
them every pool is re-planned against the results of the auction before, starting from the position
it holds:

{{ <screenshot view="intraday" alt="The intraday auctions in Book: IDA1 released, IDA2 open with the change and expected gain per pool, the checks on the position after it and the last 14 days' result, IDA3 waiting." lang="en" /> }}

| Auction | Gate | Trades | Decided on the results of |
|---|---|---|---|
| IDA1 | 15:00 the day before | the whole day | the day-ahead |
| IDA2 | 22:00 the day before | the whole day | IDA1 |
| IDA3 | 10:00 on the day | 12:00–24:00 | IDA2 |

- **Only the change.** The orders are the difference between the re-plan and the position before it.
  Units the auction does not trade stay as they are.
- **Only when it pays.** A pool whose expected gain is below `plan.ida_min_gain_eur` keeps its
  position.
- **Deterministic.** Decided as of the results before it, so every read is the same plan.
- **Checked after the change.** Net order size per quarter, purchases across every auction, the
  intraday price range (±9,999 €/MWh), the auction's gate, the halt.
- **Released by a person, once per auction.** The journal lines `released-ida1`, `released-ida2` and
  `released-ida3` name the position each starts from, and *Recompute* checks every one. A halt
  withdraws each release whose gate is still open.
- **A cancelled auction trades nothing.** The position before it stands, and the next auction starts
  from the latest results there are.

After each auction's results, Fahrplan, nomination and delivery follow every auction so far.

| Setting | Default | Meaning |
|---|---|---|
| `plan.ida_min_gain_eur` | `50` | Least expected gain per pool for an intraday auction to be traded, € (0–100,000) |

### Expected and earned

A re-plan picks the quarter hours that look best, and part of what makes them look best is noise. Its
expected gain is therefore optimistic. Under each auction the desk shows the last 14 days on paper:
what the re-plans expected and what they earned.

`flexpool backtest` answers the same question for any battery and any stretch of prices, offline:

```sh
flexpool backtest da.csv --ida1 ida1.csv --ida2 ida2.csv --ida3 ida3.csv \
  --days 365 --power 20 --energy 40 --cycle-cost 10
```

A 20 MW, 40 MWh battery on Slovak prices ([OKTE](https://www.okte.sk)), 365 days to 10 December 2026:

| Auction | Earned, €/day | Without the best and worst 2 % of days | Expected, €/day | Days won–lost |
|---|---|---|---|---|
| Day-ahead | 3,558 ± 294 | 3,423 | – | 351–10 |
| IDA1 | +1,247 ± 159 | +1,196 | 1,746 | 321–26 |
| IDA2 | +432 ± 143 | +364 | 855 | 205–120 |
| IDA3 | +1,732 ± 1,071 | +637 | 3,938 | 202–87 |

The ranges are 95 % intervals. Every order fills at the auction's price and moves no market, which is
optimistic in a small zone; a few extreme days carry IDA3's mean.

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

The ESS sender is the pool's Bilanzkreis (`sender`, always equal to `balance_group`), the receiver
`tso`, the area `control_area`, the AS4 recipient `tso_mp_id`; `submitter`, when named, is who
transmits over AS4. Both files come from the same quarters, so `sell_kw − buy_kw` is the CSV's MW in kW. A
pool with `"route": null` cannot be nominated.

### A nomination that cannot drift

The release freezes each pool's [route](@/portfolio.md) (balance group, counterparty, area,
TSO, its MP-ID and the submitter) and journals it with its SHA-256 (`routes=sha256:…`). A later portfolio edit applies from the
next release: *Book* marks the pool *Route changed since release*, and positions carry it as
`next_route`.

| Field | Means |
|---|---|
| `revision` | SHA-256 over the day, its quarters and per pool the id, the frozen route and both series. Equal on every read of one release: mako treats an equal revision as a retry and sends a new one when it changes |
| `release.digest` | The order set's SHA-256, as recorded at release |

With `journal.path`, a release survives a restart: orders and routes are restored from the record
and checked against their digests, so the nomination keeps its revision.

### What came of the Fahrplan

mako reports the TSO's answers back as CloudEvents on `POST /api/v1/events`
(`dataschema` `urn:open-utility-stack:fahrplan-acceptance:1`, signed with Standard Webhooks), one per
Bilanzkreis and ESS document version:

| Stage | Evidence | Means |
|---|---|---|
| `delivered` | AS4 receipt | The TSO's gateway has the document — never a business answer |
| `rejected` | ACK A17 (final), ANO A16 | Refused, with the TSO's reasons |
| `accepted` | CNF A07, A08 (final) | Confirmed; each quarter compared with what was nominated |

An answer must name a revision flexpool handed over, its release digest, Bilanzkreis and submitter,
one ESS document id per day and Bilanzkreis, and a version that grows with the revision; anything
else is refused naming the field. Every answer is journaled before it counts. An answer to a
superseded revision is kept and never changes the current state. *Book* shows the state per
Bilanzkreis — open, delivered, rejected, accepted, accepted with differences — and MCP reads it as
`get_fahrplan_acceptance`. A synthetic case with expected results: [`examples/fahrplan-acceptance`](https://github.com/hupe1980/flexpool/tree/main/examples/fahrplan-acceptance).

## Delivery

During the delivery day *Book* shows the Fahrplan against the batteries' measured power, the
deviation and its value — see [Delivery](@/delivery.md).

## Real-time reserve

With `rt.core_public_key` set, *Book* also shows what the real-time core `flexrtd` does with the
awarded aFRR, second by second, as its signed reports say. It is read only — see
[Real-time reserve](@/realtime.md).
