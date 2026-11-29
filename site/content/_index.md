+++
title = "flexpool"
description = "flexpool is an open-source virtual power plant for aggregators: forecast, plan, trade, deliver and settle the flexibility of batteries, homes and depots, and explain every decision."

[extra]
seo_title = "flexpool · Open-source virtual power plant for aggregators"
headline = "Flexibility you can explain."
lede = "flexpool pools batteries, homes and depots, plans them against day-ahead prices, offers their flexibility to grid operators and proves what was delivered. Every number is exact, every decision has a reason, and every step can be replayed."
demo_anchor = "with-docker-three-minutes"
terminal_label = "Running the demo"
terminal = """<span class="c">$</span> docker compose up -d --wait
<span class="c">$</span> curl -s localhost:8080/healthz
{"status":"ok","version":"0.2.0","service":"flexpoold"}
<span class="c">$</span> flexpool scenario run scenarios/demo.toml
day       2025-10-02
events
  2025-10-01 12:00 +02:00  gate closed  da.gate
  2025-10-01 12:57 +02:00  published    da.prices
  2025-10-01 15:00 +02:00  gate closed  ida1.gate
prices    96 intervals  mean 84.82 EUR/MWh"""
features_title = "What flexpool does"
flow_title = "From a forecast to a settled euro"
standards_title = "Built on open standards"
standards = ["UFTP 3.1 (Shapeshifter)", "CloudEvents 1.0", "Standard Webhooks", "OpenAPI 3.1", "Model Context Protocol", "W3C Trace Context", "RFC 9457 problem details", "SunSpec Modbus", "IEC 60870-5-104", "ISA-18.2 / EEMUA 191", "BDEW identifiers (MaLo, TR-ID)", "GDPR Art. 17"]

[[extra.features]]
title = "Portfolio as code"
text = "Owners, pools, technical units and assets in a TOML file and a CSV, checked line by line. Shared assets are split into slices; homes are marked as personal data."
link = "@/portfolio.md"

[[extra.features]]
title = "Read-only telemetry"
text = "SunSpec and IEC 60870-5-104 devices are read, never written to. Every value carries its quality, so a silent battery is unknown, never zero."
link = "@/telemetry.md"

[[extra.features]]
title = "Probabilistic forecasts"
text = "Day-ahead price quantiles before the gate, scored honestly once prices are known. Bring your own model and see it ranked."
link = "@/forecast.md"

[[extra.features]]
title = "A plan with a risk knob"
text = "Scenarios, a storage optimiser with CVaR, water values and protective limit orders per battery pool, compared with perfect foresight."
link = "@/plan.md"

[[extra.features]]
title = "A book with a kill switch"
text = "Pre-trade checks, a release journaled with its digest, positions, the Fahrplan as CSV, and one switch that withdraws every open order."
link = "@/book.md"

[[extra.features]]
title = "Delivery and imbalance"
text = "The Fahrplan against measured power, quarter by quarter, and the next hour's deviation projected while there is still time to trade it back."
link = "@/delivery.md"

[[extra.features]]
title = "Local flexibility market"
text = "Requests from grid operators become offers built from the units behind the congestion point. Every settlement is recomputed and its digest compared before it is accepted."
link = "@/flexibility.md"

[[extra.features]]
title = "Alarms that mean something"
text = "One alarm per cause, acknowledgement and shelving on a hash-chained journal, a shift handover, and paging through signed CloudEvents."
link = "@/alarms.md"

[[extra.features]]
title = "Agents, read-only"
text = "Fifteen MCP tools answer the desk's questions from the same API. Nothing an agent can call trades, offers or switches a device."
link = "@/agents.md"

[[extra.flow]]
title = "Forecast"
text = "price quantiles per quarter hour"

[[extra.flow]]
title = "Plan"
text = "a schedule per pool, inside hard limits"

[[extra.flow]]
title = "Trade"
text = "checked, released, journaled"

[[extra.flow]]
title = "Offer"
text = "flexibility to the grid operator"

[[extra.flow]]
title = "Deliver"
text = "measured, quarter by quarter"

[[extra.flow]]
title = "Settle"
text = "recomputed, digest compared"
+++

## Why flexpool

Aggregators sell what their customers' batteries, heat pumps and chargers could do
differently. Each step of that sale is a number someone else relies on: a forecast, a
bid, a schedule, a delivered megawatt, a settlement. flexpool computes every one of them
deterministically and keeps the inputs. Its answer to "why?" comes from the record, not
from memory:

- **Exact.** Energy and money are decimals, never floats. Business time is the Berlin
  quarter hour, including the 92- and 100-quarter days.
- **Grid first.** Grid and safety limits are hard constraints. No price buys them back.
- **Simulation first.** Every feature runs against replayed market days before a real one.
- **Explainable.** *Warum?* on every order, and *Nachrechnen* recomputes any release from
  its journal record alone.
- **Interoperable.** REST with OpenAPI, CloudEvents with published schemas, signed webhooks
  and MCP. Each one follows the [Open Utility Stack's](https://hupe1980.github.io/open-utility-stack/)
  conventions, so any platform that follows them can take the other side.

## Status

flexpool is pre-release software. The planning plane, the book, delivery, alarms, the
desk and the flexibility market run end to end on simulated and replayed data. Orders are
paper orders: no exchange is connected and no device is controlled.
[Get started](@/getting-started.md) in three minutes with Docker.
