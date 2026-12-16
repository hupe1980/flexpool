+++
title = "Heat"
description = "One heat site, a CHP or a heat pump with a tank and a peak boiler, planned against day-ahead prices, and what the tank saves against running without it. Paper only."

[extra]
seo_title = "CHP and heat pump scheduling with heat storage · flexpool"
+++

A heat network has to meet its heat demand every hour. With a tank, it can choose *when* to make the
heat: a CHP runs when power is dear and sells it, a heat pump runs when power is cheap. flexpool plans
one such site for a day against the day's prices, twice: once with the tank and once without it. The
difference is what the tank is worth that day. Nothing is sent to a market or a device: the plan is paper.

## In the desk

*Plan* (<kbd>g</kbd> <kbd>p</kbd>) shows the heat site below the battery pools when `heat.site` is set:

- **Three figures**: the cost with the tank, the cost without it, and what the tank saves (or, on a
  day without price differences, what its standing loss costs).
- **One sentence why**: *The CHP runs when power is dear: at 99 €/MWh on average, against 84 €/MWh
  for the day. The tank holds the heat until it is needed.*
- **Three aligned charts**: the price planned on; the unit's and the boiler's heat as bars with the
  demand as a line; the tank's level.
- **A check line**: *Demand met in every interval · tank 3.3 to 11.2 MWh, ends at 6 MWh (start 6 MWh)*.
- **The hours** as a table: price, demand, unit, boiler, tank and load.

Before the day-ahead prices are published the plan uses the mean of the chosen forecast model.
After publication it uses the published prices.

## The site file

```toml
id     = "nahwaerme-nord"
name   = "Nahwärme Nord"
demand = "nahwaerme-nord.csv"     # beside this file

[chp]                             # or [heat_pump]
electric_mw      = 2.0
heat_mw          = 2.2
fuel_mw          = 4.8
fuel_eur_per_mwh = 45.0

[tank]
energy_mwh           = 12.0
loss_percent_per_day = 2.0
start_mwh            = 6.0        # the day ends with at least as much

[boiler]                          # optional
heat_mw     = 4.0
eur_per_mwh = 52.0
```

A heat pump is `[heat_pump]` with `electric_mw` and `cop` (1 to 15). Every value is range-checked.
A CHP's fuel must be at least its power plus its heat. An unknown key is refused. Each problem names its
line and field. `flexpool heat check <site>` checks a file without planning it.

The demand file sits beside the site file: `start_utc,heat_mw`, hourly or every quarter hour, with an
optional third column `cop` for a heat pump whose COP follows the weather. Hourly demand on a
quarter-hour market is repeated; quarter hours on an hourly market are averaged. A day the file does
not cover is refused by name. The example in `examples/heat/` is synthetic: about 120 houses in
September and October 2025.

## How it is planned

One linear program per plan, solved with Clarabel:

- **Variables** per market time unit: the unit's load (0 to 1), the boiler's heat (0 to its rating) and
  the tank's level (0 to its size).
- **Balance**: the tank's level is the previous level, less its standing loss, plus what the unit and
  the boiler make, less the demand.
- **Day end**: the tank ends at least as full as it started, so a plan cannot borrow from tomorrow.
- **Cost**: fuel, boiler heat, and power bought or sold at the day's price.

The plan without the tank is the same program with a tank of zero. Every plan is then re-simulated
independently: balance, tank limits, load and boiler limits and the day end. A plan that fails this
check is never shown. A demand the unit and the boiler cannot cover together is refused before any
solve, naming the first interval and how many MW are missing. So is a day that leaves too little
spare heat to refill the tank to its start after its standing loss, naming the MWh missing.

**Not modelled**: a CHP's minimum load and start costs, ramp limits, an emergency cooler, the
temperature layers of the tank, and grid fees on a heat pump's power. The plan is continuous between
zero and full load.

## Command line

```sh
flexpool heat check examples/heat/nahwaerme-nord.toml
flexpool heat plan  examples/heat/nahwaerme-nord.toml --scenario examples/scenarios/demo.toml
flexpool heat plan  examples/heat/nahwaerme-nord.toml --prices a44.xml --day 2025-10-02 --json
```

`plan` prints the cost with and without the tank, what the tank saves, and one row per hour with a load
bar. `--prices` reads a CSV (`start_utc,price_eur_mwh`) or an ENTSO-E A44 document.

## API and agents

`GET /api/v1/plan/heat?day=2025-10-02&model=ensemble` returns the plan with both costs, the saving and
every interval. Plans are cached and solved one at a time with the battery plans (`x-flexpool-cache`).
The MCP tool `get_heat_plan` reads it ([Agents](@/agents.md)). No tool changes it.

| Status | When |
|---|---|
| 404 [`not-found`](@/problems/not-found.md) | no `heat.site`, no demand or no prices for the day |
| 409 [`conflict`](@/problems/conflict.md) | the site cannot meet the day's demand or refill its tank: the interval or the tank and the shortfall are named |
| 500 [`internal`](@/problems/internal.md) | the solver found no plan that passes the check |
