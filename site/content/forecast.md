+++
title = "Forecast"
description = "Probabilistic day-ahead price forecasts: nine deciles before the gate, a median ensemble, your own model beside them, and a board on EnergyBench's terms that also scores each forecast by the bids it makes."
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

> 80 % interval held 81.3 % of prices · MAE 11.73 €/MWh · 32 % better than naive-week

Below the chart, *the forecast board* ranks every model over the last 14 days. Choose a model there
or in the select; the choice is in the URL (`?model=ensemble`).

## Models

Every model implements one trait, `Forecaster`, whether flexpool computes it or you submit it.

| Model | What it says | Role |
|---|---|---|
| `naive-week` | the price at the same Berlin time 7 days earlier | the **reference** of every relative score |
| `naive-day` | … 1 day earlier | |
| `blend` | the mean of the two | the plan's default |
| `climatology` | the deciles of the prices at the same Berlin time over the last 28 days | |
| `ensemble` | the median of every other model's forecast, decile by decile | |

The naive models are deliberately simple and explainable; their deciles come from each model's own
errors over the last 28 days per local hour (split-conformal; an hour with fewer than 5 errors borrows
all hours'). "Same time a day earlier" is meant in Berlin time, so a daylight-saving change does not
shift the day by an hour. None needs more than published prices, so the board always has an answer.

The **median ensemble** takes, for each quarter-hour and each decile, the median over its members.
Members are fixed by a rule, never by score: every built-in baseline and every submitted model with a
forecast for the day by the cut-off. Median ensembles rank highest on the public benchmark; a model of
yours has to beat it, not only the baselines.

## Scored on EnergyBench's terms

[EnergyBench](https://arxiv.org/abs/2611.07784) is a live, gate-aligned benchmark of day-ahead
forecasts for six European bidding zones. flexpool runs **its protocol offline** on its own price
history, for one zone; this is not an entry in the benchmark, and the desk says so.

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
  MAE, a tie split. A Bradley–Terry model fitted to all games gives each model a rating on the Elo
  scale (1000 is the geometric mean of all models), with a 95 % interval from 200 refits on days drawn
  with replacement. A rating from fewer races than min(12, a fifth of the most races) is marked
  *provisional*.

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
  submitter outvotes the four baselines in the ensemble's median; each keeps its last 5 versions per
  day, and the latest issued by the cut-off is the one scored and the one the ensemble takes.

`GET /api/v1/forecasts/day-ahead?day=…&model=…` returns a forecast, `GET …/ladder?days=1…28` the board.
Both are MCP tools (`get_price_forecast`, `get_forecast_board`). See the [API](@/api.md).

## Limits

The built-in models need a price history: in the sandbox the synthetic market generates 28 days before
the replayed day (`history_days`, up to 60). A scenario that replays price files has no history, and
the desk says *no forecast*. External forecasts are kept in memory; a restart forgets them. Weather
inputs, which cut errors most on the benchmark, enter through a submitted model.
