+++
title = "Plan"
description = "A day-ahead plan per battery pool: price scenarios, an optimiser with a risk setting, and the water value behind every order. Paper only."

[extra]
seo_title = "Day-ahead battery storage optimisation · flexpool"
+++

The forecast says what prices to expect. The plan says what to do about it: for every battery pool,
when to charge and discharge, how full the storage is through the day, what that should earn — and the
orders that would go to the day-ahead auction. Nothing is sent to a market: the plan is paper.

## In the desk

{{ <screenshot view="plan" alt="Plan for Pool Nord: revenue on paper against perfect foresight, the expected revenue with its range and worst 10 %, one sentence on the charge and discharge windows, and charts of price, power and state of charge." dark={true} eager={true} lang="en" /> }}

*Plan* (<kbd>g</kbd> <kbd>p</kbd>) shows each pool with batteries:

- **Figures** — expected revenue, the range 80 % of scenarios fall in, and the mean of the worst 10 %.
  After publication: what the orders earned on paper, the perfect-foresight revenue, and the share
  captured.
- **One sentence why** — *Charges 02:45–04:45, 12:00–14:00 at an expected 60 €/MWh, discharges
  07:15–09:00 and 18:30–20:00 at 128 €/MWh. Water value 98 €/MWh: what one stored MWh is worth.*
- **Three aligned charts** — expected (and published) price, charge and discharge power, state of
  charge.
- **The orders** as a table: quarter hour, side, MW, limit, expected price, water value; after
  publication the price and whether each was filled — and *Why?* on each ([Explanations](@/explanations.md)).

The risk (*neutral*, *balanced*, *cautious*) and the forecast model are in the URL
(`?view=plan&risk=cautious&model=naive-week`). Above the pools, *Last 14 days* compares every
forecast model by the bids it would have made: how much of perfect foresight the same planning earned
on each model's forecast over the past fortnight, best first, the current model marked. Choosing a
row plans on that model. This is the forecast's effect on the bid, beside its error on the
[forecast board](@/forecast.md#scored-on-energybench-s-terms).
Results on real prices are on the [forecast page](@/forecast.md#on-real-prices).

## How it is made

1. **Scenarios.** 200 price paths for the day from the forecast's nine deciles — each quarter hour's
   distribution exactly as forecast, and the quarters correlated as the forecast's own errors have been
   (a Gaussian copula; the correlation is shown with the plan).
2. **The optimiser.** One linear programme per pool — its batteries summed to one storage — maximises
   (1 − β) × expected revenue + β × the mean of the worst 10 % of scenarios (CVaR). β is 0 for
   *neutral*, 0.5 for *balanced*, 0.9 for *cautious*. Hard limits, never traded for money: rated
   power (charge plus discharge), 10–90 % of usable energy, round-trip losses, start at half full and
   end at least as full. Solved by [Clarabel](https://clarabel.org), an interior-point solver.
3. **The water value** — what one more stored MWh is worth at each moment — comes straight from the
   optimiser (the dual of the energy balance). Charging pays where the price is below it, discharging
   where above: that is the reason sentence.
4. **The orders.** One per quarter hour with a planned flow, for the net volume (0.1 MW, rounded toward
   zero), with a **protective limit**: buy up to the highest price any scenario thought possible, sell
   down to the lowest. Volume and price steps are dated market rules.
5. **Committed at the gate.** Before 12:00 the plan follows the latest forecast; from the gate on, the
   plan made at the gate is the one shown and judged.
6. **Judged on paper.** Once prices are published, each order is filled if the price meets its limit
   (the storage's limits still hold), and the result is compared with the best schedule had the prices
   been known. Energy left above or below the start is valued at the day's mean price.

Protective limits kept 94 % of perfect foresight over 8 market histories × 14 days, against 41–46 %
for limits at the water value and 95–96 % for price-taking, without ever buying a price spike blind.

## Settings

| Setting | Default | Meaning |
|---|---|---|
| `plan.round_trip_percent` | `88` | Round-trip efficiency at the grid connection, 50–100 % |
| `plan.cycle_cost` | `0` | Cost of discharging one MWh (wear, warranty), 0–1,000 €/MWh |
| `plan.ida_min_gain_eur` | `50` | Least expected gain per pool for an intraday auction to be traded, 0–100,000 € ([Intraday auctions](@/book.md#intraday-auctions)) |
| `plan.reserve_n_minus_1` | `on` | Reserve per direction at most the reserve group's power without its largest battery |

The settings in force are shown under the plan.

## API

```sh
curl -s 'localhost:8380/api/v1/plan/day-ahead?risk=cautious&model=ridge'
curl -s 'localhost:8380/api/v1/plan/day-ahead/backtest?risk=balanced'
```

Identical requests are served from a cache (`x-flexpool-cache: hit`); one plan is solved at a time.
An unknown risk is a `400`, an unknown model or a day without forecast a `404`. See the [API](@/api.md).

## Limits

Day-ahead and the three intraday auctions, per pool, batteries only; a pool's units are dispatched together. One day at a
time: the storage starts half full and ends at least as full. No continuous intraday trading, no linked
orders, no split per unit.
