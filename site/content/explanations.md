+++
title = "Explanations"
description = "Why an order is there, what if a setting were different, and Recompute, which rebuilds any release from its journal record alone."

[extra]
seo_title = "Explainable battery trading decisions · flexpool"
+++

flexpool keeps the facts every decision was made from.

## Why?

In *Plan*, every order has *Why?*. One paragraph, written from the server's facts:

> Buy 45.8 MW up to 83.41 €/MWh: the expected price is 25 €/MWh (80 % between −29 and 70 €/MWh).
> One stored MWh is worth 51 €/MWh later; even after 6 % lost in charging, buying now pays. The
> limit 83.41 €/MWh is the highest price any scenario considered possible — the pool does not buy
> above it. State of charge 43 % → 55 %. The pool's full power is used.

The desk writes it in the viewer's language from the same facts; in German it reads
*„Kauf 45,8 MW bis 83,41 €/MWh: Erwartet sind 25 €/MWh …"*.

Below it: the forecast quantiles, the scenario range the limit comes from, the water value, the
efficiencies, the plan it belongs to — and the market rules applied, each with its registered source.
The words are a template over the numbers; no model writes them.

The limits that can bind are named: the storage full (90 %) or empty (10 %), the pool's full power, and
the day's end at least as full as its start.

## What if …

Below the facts, *Why?* offers what-ifs, each changing one setting the operator controls, and only
when it can matter for the pool:

| Button | Offered when |
|---|---|
| *risk neutral*, *balanced*, *cautious* | always (the two the plan was not made with) |
| *without balancing reserve* | the pool holds balancing reserve |
| *without the order-size limit* | the limit caps the pool below its rated power |
| *without cycle cost* | a cycle cost is set |

A click solves that pool's plan again on the plan's own scenarios with only that change, and answers
in one sentence, two figures and a strip:

> With risk neutral, at 18:30 the pool would sell 44.67 MW instead of 45.82 MW; expected revenue
> +€76.

The figures are the expected revenue and the worst 10 % of the scenarios, plan → variant. The strip
has one bar per unit of the day: the variant minus the plan, above the line selling more or buying
less, with the asked unit outlined. The answer is in the URL (`why=` and `wi=`), so it can be sent to
a colleague.

On the *Zeitstrahl* the same what-ifs run on the real timeline: without a unit, the answer names
the quarter hour whose position changes most (`start` is optional; each pool's offered changes are
`what_ifs` in the plan).

A what-if releases, stores and journals nothing. *without balancing reserve* is the day's energy
revenue the held reserve costs, not the reserve's bid price.

## Recompute

A release is a decision record on the journal:

```text
day=2025-10-02 model=ensemble risk=balanced issued=2025-10-01T08:00:00Z round_trip=88 cycle_cost=0
max_order_mw=0 rules=sha256:… orders=74 mwh=469.8 buy_eur=35767 digest=sha256:1f5de802…
```

*Recompute* in *Book* recomputes the orders from that record alone — the forecast as it stood at the
recorded issue time, the settings of the time, the rules of the day — and compares the fingerprint of
the order set. *Identical* is a proof: the plan is deterministic. If something cannot be reproduced,
it says what: the rule pack changed since (`rules`), the forecast version is no longer available
(`forecast`), or the orders differ (`orders`). It never quietly uses today's inputs.

## API

```sh
curl -s 'localhost:8380/api/v1/plan/day-ahead/why?pool=nord&start=2025-10-02T16:30:00Z' | jq .what_ifs
curl -s 'localhost:8380/api/v1/plan/day-ahead/what-if?pool=nord&start=2025-10-02T16:30:00Z&change=risk:neutral'
curl -s 'localhost:8380/api/v1/plan/day-ahead/what-if?pool=nord&change=risk:neutral' | jq .at   # the largest change
curl -s 'localhost:8380/api/v1/book/day-ahead/replay?day=2025-10-02'     # ?seq= for an older record
```

All need the API authentication and share the planner's one-solve-at-a-time bound. A change that is
not offered for the pool is refused (`400`) with the offered ones. MCP: `explain_plan_step` and
`what_if_plan_step`, both read only.
