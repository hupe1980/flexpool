+++
title = "Imbalance"
description = "The deviation before the quarter ends: the running quarter projected from live values, the next hour from the batteries that do not follow, and what to trade back."
+++

A deviation found when its quarter has ended is already settled at the imbalance price. flexpool
watches the batteries against their setpoints every minute and says, while there is still time:
where the running quarter will end, who is off, and what to trade back in the next hour.

## In the desk

*Lieferung* in *Buch* opens each pool with **Jetzt**:

- **The running quarter** — projected from the energy measured so far and the latest power for the
  rest: *Laufende Viertelstunde 18:45: voraussichtlich −3,74 MWh*.
- **Who is off** — a battery whose latest good power is more than 10 % of its rating away from its
  setpoint (*bess-kiel-1 liefert 0 MW von 15 MW*), or one without values (*unknown*).
- **Trade back in the next hour** — per quarter the expected deviation and a proposal: **buy** what a
  missing discharge leaves short, **sell** what a missing charge leaves long, on the 0.1 MW step, with
  the day-ahead price as an indicative price.

## The assumptions

- **Persistence.** An impairment is assumed to last the next hour. It is the honest first forecast of
  an outage; the desk sees the batteries behind every proposal.
- **Unknown is not short.** A battery without values may well be delivering. Its setpoint is shown as
  unknown, never added to the shortfall, never proposed to be bought back — buying energy that arrives
  anyway creates the imbalance it means to fix.
- **Advice, not orders.** Proposals are paper; sending them follows with market access.

## The alarm, earlier

The [delivery deviation alarm](@/delivery.md#the-alarm) is raised from the projection as soon as the
running quarter is off by more than 10 % of the pool's battery power — in the demo at 18:46, one
minute after BESS Kiel trips, instead of at 19:00. One alarm per cause: no second "expected" alarm.

## API

The outlook is part of `GET /api/v1/book/day-ahead/delivery`: per pool `outlook` with `unit_start`,
`projected_deviation_mwh`, `unknown_mw`, `impaired[]` and `units[]` with `proposal`.
