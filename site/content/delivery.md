+++
title = "Delivery"
description = "Did each pool deliver what was traded? The Fahrplan against the batteries' measured power, quarter by quarter, the deviation and its value, and an alarm when a pool is off."
+++

A balance-responsible party pays for every quarter hour its balance group is out of balance. flexpool
puts the traded schedule next to what the batteries actually did — the quarter it happens, while an
intraday trade can still close the gap.

## In the desk

Once the auction is done, *Buch* (<kbd>g</kbd> <kbd>b</kbd>) gains *Lieferung*. Per pool:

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

## The alarm

*Pool …: Lieferung weicht vom Fahrplan ab* — priority 2, respond within 15 minutes — as soon as the
running quarter is projected off ([Imbalance](@/imbalance.md)), or when the last completed quarter is
off by more than 10 % of the pool's battery power, or less than 90 % of it was
measured while a schedule was due. It clears with the first quarter back within both, and waits
unacknowledged like every other alarm. The threshold is a dated rule in `rules/alarms.toml`.

## In the sandbox

Released and filled, the sandbox batteries follow the Fahrplan — pro rata by rated power, starting
half full, with the round-trip losses — so the whole chain plan → release → delivery runs on the test
clock. The demo scenario trips *BESS Kiel* during the evening discharge:

```toml
[[fault]]
asset = "bess-kiel-1"
kind  = "tripped"                      # online and reporting, but 0 kW
from  = "2025-10-02T18:45:00+02:00"
to    = "2025-10-02T19:30:00+02:00"
```

Release in *Buch*, advance the clock into the evening — at 18:46 *Jetzt* already names Kiel and proposes
what to buy back ([Imbalance](@/imbalance.md)) — (`n` or
`POST /api/v1/sandbox/clock/advance {"to":"2025-10-02T19:15:00+02:00"}`): Pool Nord is about 7.5 MWh
short and *Meldungen* has the alarm. With real devices flexpool only measures — it never sends a
setpoint.

## API

```sh
curl -s localhost:8080/api/v1/book/day-ahead/delivery | jq '.pools[] | {name, short_mwh, value_eur}'
```

Per pool and completed unit: `scheduled_mw`, `measured_mw`, `share`, `deviation_mwh`, `price`, and the
totals. `404` when nothing was traded, `425` before the prices are published.
