+++
title = "Forecast"
description = "Probabilistic day-ahead price forecasts before the gate, your own model beside them, and a board that says which differences are real."

[extra]
seo_title = "Day-ahead electricity price forecasts · flexpool"
+++

A trader decides before the day-ahead gate. flexpool shows what the price is expected to be at that
moment: not one line, but a fan of nine deciles, from the band that should hold 8 of 10 prices down to
the median. Once prices are published every forecast is scored against them, on the terms of the
public benchmark for European day-ahead forecasts, and by the bids it would have made.

## In the desk

{{ <screenshot view="timeline" alt="Timeline: the day's prices as a step line inside the forecast's fan of central intervals, the gates as markers, the now line, and the forecast board scoring every model over 14 days." eager={true} lang="en" /> }}

*Timeline* (<kbd>g</kbd> <kbd>z</kbd>) draws the forecast for the replayed day as soon as there is
one, before the prices. The fan shows the 80, 60, 40 and 20 % central intervals, darker towards the
median. After publication the prices are drawn over it, and one sentence says how the forecast did:

> 80 % interval held 95.8 % of prices · MAE 11.21 €/MWh · 49 % better than naive-week

Below the chart, *the forecast board* compares every model over the last 14 days and says in one
sentence whether one of them is the most accurate or the days cannot tell them apart. Choose a model
there or in the select; the choice is in the URL (`?model=ridge`).

## Models

Five models are built in, and an ensemble combines them. None needs more than published prices.

| Model | What it says | Role |
|---|---|---|
| `naive-week` | the price at the same Berlin time 7 days earlier | the **reference** of every relative score |
| `naive-day` | … 1 day earlier | |
| `blend` | the mean of the two | |
| `climatology` | the deciles of the prices at the same Berlin time over the last 28 days | |
| `ridge` | a weighted mean of the last days, corrected by how yesterday and the same weekday a week ago differed from it | the lowest error on real prices |
| `ensemble` | the median of every model's forecast, decile by decile | the default; the best bids on real prices |

**`ridge`** starts from a weighted mean of the last days at the same local time, then corrects it with a
ridge regression on four numbers: yesterday's and last week's distance from that mean, yesterday's
level, and how yesterday ended. **The deciles** of the naive models and `ridge` come from each model's
own past errors per local hour (split-conformal). **`ensemble`** takes every built-in and every
submitted model with a forecast by the cut-off; members are fixed by that rule, never by score. A
model you submit therefore also moves the default plan.

"Same time a day earlier" means Berlin time, so a clock change does not shift the day. The statistics
come from [probcast](https://docs.rs/probcast).

## On real prices

1 April to 10 December 2026, each day forecast from the prices known before its gate. *Error* is the
MAE relative to `naive-week` (lower is better). *Bids* is the share of perfect foresight that a
30 MW / 60 MWh battery earns on paper when planned on that forecast.

| Zone | Error: `ridge` | `ensemble` | `blend` | Bids: `ridge` | `ensemble` | `blend` |
|---|---|---|---|---|---|---|
| DE-LU | **0.618** | 0.656 | 0.734 | 78.7 % | **81.4 %** | 77.2 % |
| BE | **0.648** | 0.662 | 0.742 | 73.9 % | **75.5 %** | 71.5 % |
| DK1 | **0.609** | 0.652 | 0.724 | 76.1 % | **78.4 %** | 74.2 % |
| DK2 | **0.607** | 0.654 | 0.732 | 75.5 % | **77.5 %** | 73.5 % |
| FR | **0.581** | 0.615 | 0.695 | 73.9 % | **74.4 %** | 70.9 % |
| NL | **0.652** | 0.670 | 0.747 | 76.6 % | **79.3 %** | 75.5 % |

`ridge` has the lowest error, `ensemble` makes the best bids: in every zone better than `blend`
(Diebold–Mariano p < 0.001). `ridge`'s constants were chosen on earlier days; early tests of other
model forms did show DE-LU results from this period. Models with weather inputs do better still.

`ridge-weather` adds the delivery day's load, wind and solar forecasts to `ridge`, each as its
deviation from its own 28-day profile: `flexpool forecast day prices.csv --model ridge-weather`
reads them as the columns `load_mw,wind_ms,solar_wm2`, the day to forecast with an empty price.

Prices: [Energy-Charts](https://www.energy-charts.info) (Fraunhofer ISE),
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/); flexpool does not ship them. Try it on your
own, without a daemon:

```sh
flexpool forecast board prices.csv --days 254   # every model compared, in the terminal
flexpool forecast day prices.csv                # tomorrow's nine deciles as CSV
```

Both read the CSV that `flexpool prices import` writes ([real data](@/sandbox.md#real-data)).

## Scored on EnergyBench's terms

[EnergyBench](https://arxiv.org/abs/2611.07784) is a public, live benchmark of day-ahead forecasts for
six European bidding zones. flexpool runs **its protocol offline** on its own price history, for one
zone; the board is not a place in the benchmark, and the desk says so. To enter a model there, send it
by pull request: [a ready entry for `ridge`](https://github.com/hupe1980/flexpool/tree/main/examples/energybench)
shows how.

- **The cut-off.** Each day is forecast 30 minutes before its day-ahead gate (11:30 Berlin time), from
  the prices published by then. A forecast issued later is shown, marked *late*, and never scored.
  After the cut-off the built-in shown is the one made at the cut-off.
- **The scores.** Of the median: *MAE*, *RMSE* and *bias* (mean error, positive when the forecast was
  too high). Of the whole distribution: *WIS*, the weighted interval score over the nine deciles (twice
  their mean pinball loss), the 80 % interval's *Winkler score* (its width plus ten times every miss)
  and *coverage* (close to 80 % means the interval is honest).
- **Relative scores.** *rel. MAE*, *rel. RMSE* and *rel. WIS* divide a model's sum by `naive-week`'s
  over the days both were scored: a ratio of sums, not a mean of daily ratios. Below 1 beats the
  reference. The board is ordered by rel. MAE.
- **Elo.** Each day is a race; each pair of models scored that day plays one game, won by the lower
  MAE, a tie split. A Bradley–Terry model fitted to all games gives each model a rating (1000 is the
  average of all models) with a 95 % interval. A rating from few races is marked *provisional*.

### Which differences are real

Fourteen days are few, and the top of a table is often luck. So the board adds what the days can and
cannot show:

- **The interval.** The line beside rel. MAE is its 95 % interval over the days scored. A line that
  crosses 1 has not shown that the model beats the reference.
- ***p* against the reference.** The Diebold–Mariano test on the daily errors: how likely a difference
  this large is by chance.
- **The best set.** A filled dot marks the 90 % model confidence set: the models these days cannot tell
  from the most accurate one. With several in it, none is the best yet, and the sentence above the
  table says so. A model not scored on every day is not in the comparison.
- **Calibration.** The mean gap between each decile and the share of prices below it; 0 is right.

## The forecast's effect on the bid

A forecast with a lower error can still make worse bids. *Plan*'s backtest
(`GET /api/v1/plan/day-ahead/backtest`) therefore plans each of the last 14 days on **every** model's
forecast, as of the gate, with the same scenarios, optimiser and risk setting as the real plan,
executes the orders on paper against the published prices and compares them with perfect foresight.
*Capture* (paper ÷ perfect) is the forecast's effect on the bid, best first; the plan's current model
is marked. See [Plan](@/plan.md).

## Your own model

Any model can join the board and the ensemble. Submit nine deciles `[q10, q20, …, q90]` per market time
unit of the day, in €/MWh:

```sh
curl -X POST http://127.0.0.1:8380/api/v1/forecasts/day-ahead \
  -H 'content-type: application/json' \
  -d '{"day":"2025-10-02","model":"my-gbm","quantiles":[[78.1,81.0,84.9,89.2,93.9,98.8,104.7,108.0,113.0], …]}'
```

- The **issue time is the server's**: a submission cannot claim to be older than it is.
- A name belongs to whoever submitted it first (proxy user or token); others are refused.
- Nine deciles per unit, finite, non-decreasing and within the day's day-ahead price limits (a dated
  rule), one row per unit of the day (92, 96 or 100 on a daylight-saving change). The first bad
  interval is named.
- Days within a week of today. Up to 20 external models are kept, at most 3 per submitter, so no
  submitter outvotes the five built-in models in the ensemble's median; each keeps its last 5 versions per
  day, and the latest issued by the cut-off is the one scored and the one the ensemble takes.

`GET /api/v1/forecasts/day-ahead?day=…&model=…` returns a forecast, `GET …/board?days=1…28` the board.
Both are MCP tools (`get_price_forecast`, `get_forecast_board`). See the [API](@/api.md).

## Limits

The built-in models learn from prices alone. In the sandbox the synthetic market generates 28 days
before the replayed day (`history_days`, up to 60); a price file brings its own earlier days, and
`ridge` reads the last 28 and needs at least 11 of them, yesterday and the same weekday last week
included. A model without the days it needs has *no forecast*, and the desk says so. External forecasts are kept in memory; a restart forgets them.
In the daemon, weather enters through a submitted model; `ridge-weather` runs in the CLI.
