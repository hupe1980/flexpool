+++
title = "Delivery"
description = "Did each pool deliver what was traded? The Fahrplan against measured power, quarter by quarter, with the deviation and its value."

[extra]
seo_title = "Schedule against measured battery power · flexpool"
+++

flexpool puts the traded schedule next to what the batteries did, quarter by quarter, while an
intraday trade can still close the gap.

## In the desk

Once the auction is done, *Book* (<kbd>g</kbd> <kbd>b</kbd>) gains *Delivery*. Per pool:

- **Delivered short** and **delivered long** so far, in MWh.
- **Valued at the day-ahead price** — an orientation only: the imbalance price (reBAP) is calculated
  and published by the transmission system operators after delivery.
- **Lowest measured share** — how much of the pool's battery power reported good values in its
  worst scheduled quarter.
- **Two aligned charts** — the Fahrplan against the measured power, and the deviation per quarter.
- **The notable quarters** as a table: off by more than 1 % of the pool's power, or not fully measured.

## How it is measured

For every completed quarter hour: the Fahrplan's MW (sell positive) against the sum of the pool's
batteries' mean power (feed-in positive). Only good measurements count. A battery that reports
nothing is neither zero nor delivered: the measured batteries are compared with *their* share of the
schedule, and the quarter says how much of the pool was measured. A gap in measurement is a reason
to look, not a number to settle.

**aFRR is part of the schedule.** The aFRR energy the [real-time core](@/realtime.md) reports as
accepted counts as scheduled: deviation = measured − Fahrplan − accepted aFRR, each at the measured
share. Delivery beyond the acceptance channel is deviation. Only verified, newer reports for known
reserve groups count. aFRR delivered in the running quarter is expected, never counted as
impairment or proposed for buy-back.

## The alarm

*Pool …: Lieferung weicht vom Fahrplan ab* — priority 2, respond within 15 minutes — as soon as the
running quarter is projected off ([Imbalance](@/imbalance.md)), or when the last completed quarter is
off by more than 10 % of the pool's battery power, or less than 90 % of it was
measured while a schedule was due. It clears with the first quarter back within both, and waits
unacknowledged like every other alarm. The threshold is a dated rule in `rules/alarms.toml`.

## In the sandbox

Released and filled, the sandbox batteries follow the Fahrplan — each its share of the
[shared battery](@/plan.md#what-the-batteries-can-carry), starting half full, with the round-trip
losses — so the whole chain plan → release → delivery runs on the test clock. The demo scenario trips *BESS Kiel* during the evening discharge:

```toml
[[fault]]
asset = "bess-kiel-1"
kind  = "tripped"                      # online and reporting, but 0 kW
from  = "2025-10-02T18:45:00+02:00"
to    = "2025-10-02T19:30:00+02:00"
```

A sandbox battery also delivers the aFRR the core reports as delivered, by its share of the reserve
group's rated power.

Release in *Book*, advance the clock into the evening — at 18:46 *Now* already names Kiel and proposes
what to buy back ([Imbalance](@/imbalance.md)) — (`n` or
`POST /api/v1/sandbox/clock/advance {"to":"2025-10-02T19:15:00+02:00"}`): Pool Nord is about 7.5 MWh
short and *Alarms* has the alarm. With real devices flexpool only measures — it never sends a
setpoint.

## API

```sh
curl -s localhost:8380/api/v1/book/day-ahead/delivery | jq '.pools[] | {name, short_mwh, value_eur}'
```

Per pool and completed unit: `scheduled_mw`, `measured_mw`, `share`, `deviation_mwh`, `price`, `afrr_mwh` (accepted aFRR,
`null` without a report), and the totals. `404` when nothing was traded, `425` before the prices are published.
