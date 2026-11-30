+++
title = "Forecast"
description = "Probabilistic day-ahead price forecasts: a fan of quantiles before the gate, scored honestly once prices are known, and a place for your own model."
+++

A trader decides before the day-ahead gate. flexpool shows what the price is expected to be at that
moment — not one line, but a fan: the band that should hold 8 of 10 prices and the one that should hold
half of them. Once prices are published, every forecast is scored against them, so you can see which
model to trust.

## In the desk

{{ <screenshot view="zeitstrahl" alt="Timeline: the day's prices as a step line inside the forecast's 50 % and 80 % bands, the gates as markers, the now line, and a table scoring three forecast models over 14 days." eager={true} lang="en" /> }}

*Zeitstrahl* (<kbd>g</kbd> <kbd>z</kbd>) draws the forecast for the replayed day as soon as there is
one — before the prices. After publication the prices are drawn over the fan, and one sentence says
how the forecast did that day:

> 80 % band held 93.8 % of prices · quantile score 4.18 €/MWh · skill +10 % vs naive-week

Below the chart, *Forecast quality over the last 14 days* compares every model on the same days.
Choose a model there or in the select; the choice is in the URL (`?model=naive-day`).

## Built-in models

| Model | Median | Role |
|---|---|---|
| `naive-week` | the price at the same Berlin time 7 days earlier | the **reference** every skill is measured against |
| `naive-day` | … 1 day earlier | |
| `blend` | the mean of the two | the default |

They are deliberately simple and explainable. What makes them useful is the band: each model's errors
over the last 28 days, per local hour of the day, set its quantiles (split-conformal; an hour with
fewer than 5 errors borrows all hours'). "Same time a day earlier" is meant in Berlin time, so a
daylight-saving change does not shift the day by an hour.

## Scored honestly

- **Only what was known.** Each past day is forecast as of its own day-ahead gate, from data published
  before it — the backtest cannot see the future.
- **Late is never scored.** A forecast issued after its day's gate is shown, marked *late*, and left
  out of every score. Once the gate has passed, the built-in shown is the one made at the gate.
- **The measures.** *Quantile score*: the mean pinball loss over all quantiles and quarters, €/MWh —
  smaller is better, and it rewards both a good median and an honest band. *Skill*: 1 − score ÷ the
  reference's score on the same days. *80 % / 50 %*: the share of prices inside each band — close to
  80 and 50 means the band is honest. *Median error*: the mean absolute error of the median.

## Your own model

Any model can join the comparison. Submit one `[q10, q25, q50, q75, q90]` per market time unit of the
day, in €/MWh:

```sh
curl -X POST http://127.0.0.1:8080/api/v1/forecasts/day-ahead \
  -H 'content-type: application/json' \
  -d '{"day":"2025-10-02","model":"my-gbm","quantiles":[[78.1,84.9,93.9,104.7,113.0], …]}'
```

- The **issue time is the server's** — a submission cannot claim to be older than it is.
- A name belongs to whoever submitted it first (proxy user or token); others are refused.
- Quantiles must be finite, non-decreasing and within the day's day-ahead price limits (a dated rule), one per unit of the day
  (92, 96 or 100 on a daylight-saving change). The first bad interval is named.
- Days within a week of today. Up to 20 external models are kept, each with its last 5 versions per
  day; the latest version issued before the gate is the one scored.

`GET /api/v1/forecasts/day-ahead?day=…&model=…` returns a forecast, `GET …/ladder?days=1…28` the
comparison. See the [API](@/api.md).

## Limits

The built-in models need a price history: in the sandbox the synthetic market generates 28 days before
the replayed day (`history_days`, up to 60). A scenario that replays price files has no history, and
the desk says *no forecast*. External forecasts are kept in memory; a restart forgets them.
