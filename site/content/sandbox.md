+++
title = "Sandbox and scenarios"
description = "Replay a market day on a test clock, synthetic or from real ENTSO-E prices: one scenario file for demos, tests and bug reports."

[extra]
seo_title = "Replay an electricity market day · flexpool"
+++

A **scenario** describes one market day to replay. The same file starts the demo, drives a test and
can be attached to a bug report.

```toml
name = "demo"
day  = "2025-10-02"

[market]
source = "synthetic"   # deterministic for the seed
seed   = 7
# source = "file"      # or real prices from a CSV next to this file
# file   = "data/2025-10-02.csv"

[clock]
start = "2025-10-01T07:00:00+02:00"   # optional: an hour before the FCR gate
```

```sh
flexpool scenario check examples/scenarios/demo.toml   # every problem at once, with its key
flexpool scenario run   examples/scenarios/demo.toml   # replays to the end, prints a summary
```

`run` is deterministic: the same file prints the same summary on every machine.

## The test clock

In scenario mode `flexpoold` runs on a **test clock** that only moves forward. Jump to the next gate
instead of waiting a real day:

```sh
curl -s localhost:8380/api/v1/sandbox/clock
curl -s -XPOST localhost:8380/api/v1/sandbox/clock/advance \
     -H 'content-type: application/json' -d '{"to":"next-gate"}'
```

Gates come from the rule packs in force on the replayed day: the day-ahead gate (12:00 the day
before), the price publication, the three intraday auctions. A move returns every event it passed.

## Nothing from the future

Market data is **bitemporal**: each price knows the interval it is about and the instant it became
known. Asking for day-ahead prices before their publication answers
[`425 not-yet-known`](@/problems/not-yet-known.md) with the publication time — the same rule every
later decision is held to. The synthetic market also generates **intraday auction prices** (IDA1,
IDA2 and IDA3, each moving on from the one before), published 20 minutes after their gates, and
**FCR and aFRR capacity clearing prices** per 4-hour block for the day and the weeks before it,
each known only from its results' publication (`fcr.results` 08:30, `afrr.results` 09:30). The
demo day starts at 07:00, an hour before the FCR gate.

```sh
curl -s 'localhost:8380/api/v1/market/day-ahead/prices?day=2025-10-02'
```

The answer names the market time unit and the rule that set it: 15 minutes from delivery day
2025-10-01, hourly before. Replaying 2025-09-30 gives 24 prices.

A synthetic market also generates a **price history**: `history_days` (default 28, at most 60) days
before the replayed day, each published at its own time. The [forecast](@/forecast.md) learns from
it and is backtested on it; nothing in it lies after the test clock.

```toml
[market]
source       = "synthetic"
seed         = 7
history_days = 28
```

## Real data

Replay a real day from the [ENTSO-E Transparency Platform](https://transparency.entsoe.eu). flexpool
holds no platform token and sends no request: it prints the request, you send it with your token in
a header, and the document you get back is the scenario's data file.

```sh
flexpool prices url 2025-10-02              # the A44 request for DE-LU, and the curl line to send it
curl -sS -H "SECURITY_TOKEN: $ENTSOE_TOKEN" '…' -o 2025-10-02.xml
flexpool prices import 2025-10-02.xml --day 2025-10-02 -o 2025-10-02.csv
# ✓ 96 prices of 2025-10-02 (SDAC, 15 minutes), … → 2025-10-02.csv
```

```toml
[market]
source  = "file"
file    = "2025-10-02.xml"   # the document as downloaded, or the CSV import wrote
auction = "sdac"             # the coupling (default), or "exaa"; for a document only
```

- **One auction, never merged.** DE-LU and AT publish the day-ahead coupling (`sdac`) and a
  second auction (`exaa`) for the same quarter-hours. A scenario replays one of them; a document
  with two series for the same interval of the chosen auction is refused as a duplicate.
- **The day's rules decide.** The series must be at the day's market time unit (15 minutes from
  delivery day 2025-10-01, hourly before) and within the harmonised price limits in force; anything
  else is refused, naming what the document holds instead. Nothing is interpolated; a repeated
  price the platform leaves out (curve A03) is carried, as the standard says.
- **Bounded and strict.** The document is read by the [entsoe](https://docs.rs/entsoe) crate's
  bounded reader, which refuses a `DOCTYPE` and entities; an acknowledgement (no data, a refused
  query) is reported with the platform's text.

`import` writes the strict CSV, which you can read and diff: a header `start_utc,price_eur_mwh` and one
row per market time unit of the day, the start in RFC 3339 UTC. A hand-made CSV is checked the same
way, with line numbers. Files must sit inside the scenario's directory and be at most 16 MiB.
flexpool does not bundle real market data; the platform's terms ask you to name it as the source.

### Intraday auctions

Each intraday auction is a file of its own. Without one, the scenario replays a day without that
auction.

```sh
flexpool prices url 2025-10-02 --auction ida1   # likewise ida2, ida3; add --days for the history
flexpool prices import 2025-10-02-ida1.xml --day 2025-10-02 --auction ida1 -o ida1.csv
```

```toml
[market]
source = "file"
file   = "2025-10-02.csv"
ida1   = "ida1.csv"
ida2   = "ida2.csv"
ida3   = "ida3.csv"
```

A day that an auction's file leaves out is an auction that was cancelled; a day it holds in part is
refused. `flexpool scenario check` names the auctions it found.

### Days before the replayed day

A file may hold many days. The earlier ones become the [forecast](@/forecast.md)'s price history, so it
runs and is scored on real prices too; days after the replayed one are never read. The history is the
unbroken run of days up to the replayed day, at most 60; `flexpool scenario check` says how many it
found.

```sh
flexpool prices url 2025-10-02 --days 29        # the day and the 28 before it
flexpool prices import 2025-10-02.xml --day 2025-10-02 --days 29 -o 2025-10-02.csv
```

`history_days` is for synthetic markets only; with a file it is refused.

## Faults

With a portfolio, every asset reports [simulated telemetry](@/telemetry.md#in-the-sandbox). A
scenario can disturb assets on purpose, to see how the desk says it:

```toml
[[fault]]
asset = "home-nord-00008-ev"
kind  = "offline"                      # no value at all in the window
from  = "2025-10-01T11:30:00+02:00"
to    = "2025-10-01T13:30:00+02:00"

[[fault]]
asset = "pv-sued-1"
kind  = "stuck"                        # the value and its time freeze: stale after a minute
from  = "2025-10-01T12:05:00+02:00"
to    = "2025-10-01T15:00:00+02:00"

[[fault]]
asset = "bess-kiel-1"
kind  = "tripped"                      # online and reporting, but 0 kW: a delivery shortfall
from  = "2025-10-02T18:45:00+02:00"
to    = "2025-10-02T19:30:00+02:00"
```

Once orders are released and filled, the sandbox batteries follow the traded schedule — see
[Delivery](@/delivery.md).

`flexpool scenario check examples/scenarios/demo.toml --portfolio examples/portfolios/demo` checks that every fault
names an asset of the portfolio; flexpoold refuses to start otherwise. The demo scenario carries
these three faults.

The TSO's aFRR setpoint can go missing too. The [real-time core](@/realtime.md) then ramps the
group's reserve to 0 after 30 s:

```toml
[[tso_gap]]
group = "nord-rg1"                     # a reserve group of the portfolio
from  = "2025-10-02T20:10:00+02:00"
to    = "2025-10-02T20:10:45+02:00"
```

## A grid operator

A `[dso]` table lets the scenario play a grid operator that asks the pool for flexibility,
orders what you send and settles after delivery; see
[Flexibility market](@/flexibility.md#try-it-in-the-sandbox). `scenario check` confirms that a
battery sits behind its congestion point.

## Prequalification

With a reserve group in the portfolio, the sandbox rehearses the TSO's operating test for FCR and
aFRR on the simulated batteries, faults included; see [Prequalification](@/pq.md). Outside the
sandbox a rehearsal is refused.

## Safety

The sandbox routes exist only when `sandbox.scenario` is set, every response carries
`x-flexpool-sandbox: true`, and scenario mode refuses to listen beyond loopback unless
`sandbox.allow_remote = true` is set explicitly.
