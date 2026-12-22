+++
title = "flexpool"
description = "Open-source virtual power plant for aggregators: forecast, plan, trade and deliver the flexibility of batteries, homes and depots, and explain every decision."

[extra]
seo_title = "flexpool · Open-source virtual power plant for aggregators"
headline = "Flexibility you can explain."
lede = "flexpool pools batteries, homes and depots, plans them for the day-ahead and intraday auctions, offers their flexibility to grid operators and proves what was delivered. Every number is exact, every decision has a reason, and every step can be replayed."
reference = "The services are the reference implementation: run them as they are, or build your own on the published crates (flexpool-service, flexpool-events) and stay interchangeable by speaking the same contracts."
demo_anchor = "with-docker-three-minutes"
terminal_label = "Running the demo"
terminal = """<span class="c">$</span> just demo
<span class="c">$</span> curl -s localhost:8380/healthz
{"status":"ok","version":"0.13.0","service":"flexpoold"}
<span class="c">$</span> flexpool scenario run examples/scenarios/demo.toml
day       2025-10-02
events
  2025-10-01 08:00 +02:00  gate closed  fcr.gate
  2025-10-01 09:00 +02:00  gate closed  afrr.gate
  2025-10-01 12:00 +02:00  gate closed  da.gate
  2025-10-01 12:57 +02:00  published    da.prices
  2025-10-01 15:00 +02:00  gate closed  ida1.gate
  2025-10-01 15:20 +02:00  published    ida1.prices
  …
prices    96 intervals  mean 84.82 EUR/MWh"""
desk_title = "The operator desk"
desk_text = "Calm by default, loud on exception. Every value shows its age, every order has a reason, and nothing reaches a market until a person releases it."
desk_alt = "The flexpool desk's Plan view: for Pool Nord the expected revenue with its range, one sentence on when the batteries charge and discharge, and aligned charts of price, power and state of charge over the day."
features_title = "What flexpool does"
flow_title = "From a forecast to a settled euro"
standards_title = "Built on open standards"
faq_title = "Questions and answers"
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
text = "Nine day-ahead price deciles before the gate, scored by their error and by the bids they make; with load, wind and solar forecasts if you have them. Bring your own model and see whether it is better or just lucky."
link = "@/forecast.md"

[[extra.features]]
title = "A plan with a risk knob"
text = "Scenarios, a storage optimiser with CVaR, water values and protective limit orders per battery pool, balancing reserve chosen in the same model, corrected in each of the three intraday auctions. A pool is planned only as far as every battery can follow."
link = "@/plan.md"

[[extra.features]]
title = "Heat with a tank"
text = "A CHP or heat pump with its heat storage and peak boiler, scheduled against day-ahead prices with the demand met every hour, and what the tank saves against running without it."
link = "@/heat.md"

[[extra.features]]
title = "A book with a kill switch"
text = "Pre-trade checks, a release journaled with its digest, positions, the Fahrplan nomination for mako and the TSO's answer to it, and one switch that withdraws every open order."
link = "@/book.md"

[[extra.features]]
title = "Prequalification, rehearsed"
text = "The TSO's operating test for FCR and aFRR, run on the sandbox and judged by the PQ conditions: the double peak with its bands, evidence recomputed from the journal, and the portfolio against the KRITIS thresholds."
link = "@/pq.md"

[[extra.features]]
title = "Delivery and imbalance"
text = "The Fahrplan against measured power, quarter by quarter, and the next hour's deviation projected while there is still time to trade it back."
link = "@/delivery.md"

[[extra.features]]
title = "Local flexibility market"
text = "Requests from grid operators become offers built from the units behind the congestion point, delivered exactly as recorded, also across restarts. Every settlement is recomputed before it is accepted."
link = "@/flexibility.md"

[[extra.features]]
title = "Alarms that mean something"
text = "One alarm per cause, acknowledgement and shelving on a hash-chained journal, a shift handover, and paging through signed CloudEvents."
link = "@/alarms.md"

[[extra.features]]
title = "Agents, read-only"
text = "Read-only MCP tools answer the desk's questions from the same API. Nothing an agent can call trades, offers or switches a device."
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

[[extra.shots]]
view = "book"
title = "Book and delivery"
text = "The release with its digest, positions after the auctions, and the Fahrplan against measured power, with what to trade back."
alt = "The Book view during delivery: the three intraday auctions released, each pool's position per auction, and a battery trip in Pool Nord with buy proposals for the next hour."

[[extra.shots]]
view = "timeline"
title = "Timeline"
text = "Day-ahead prices and their forecast fan on one Berlin-time axis, a pool's planned position, reserve headroom and state of charge beneath them with what-ifs on the same timeline, and every model scored over the last 14 days."
alt = "The Timeline view: the day's prices inside the forecast's fan of central intervals with the gates as markers, below it Pool Nord's planned position on the same axis with what-if buttons, and a table scoring the forecast models."

[[extra.shots]]
view = "flex"
title = "Flexibility"
text = "A grid operator's request answered from the batteries behind the congestion point, sent by a person, and the settlement recomputed before it counts."
alt = "The Flexibility view: a request for 0.2 to 0.6 MW less consumption, the offered 0.28 MW against the band, the offer sent and ordered, and the settlement disputed at ISP 72."

[[extra.faq]]
q = "What is flexpool?"
a = "An open-source virtual power plant for aggregators. It pools batteries, homes and depots, plans them for the day-ahead and intraday auctions, offers their flexibility to grid operators and proves what was delivered."

[[extra.faq]]
q = "Can flexpool trade on an exchange or control a battery?"
a = "No. Orders are paper orders, no exchange is connected, and devices are only read. Everything runs on simulated and replayed market days."

[[extra.faq]]
q = "Does an AI make the decisions?"
a = "No. Forecasts, plans, orders and offers are computed by deterministic code, and a person releases them. AI agents can read and explain them through a read-only MCP server."

[[extra.faq]]
q = "Can I use real market prices and my own forecast?"
a = "Yes. flexpool replays day-ahead and intraday auction prices from the ENTSO-E Transparency Platform, and any forecast sent to its API is scored beside the built-in models."

[[extra.faq]]
q = "What does a battery earn in the day-ahead and intraday auctions?"
a = "On paper, a 20 MW, 40 MWh battery on Slovak prices earned €3,558 a day in the day-ahead auction and €1,247 more in the first intraday auction, over the 365 days to 10 December 2026. The command flexpool backtest computes it for your battery and your prices."

[[extra.faq]]
q = "How does flexpool make sure a pool can deliver what it bids?"
a = "It plans each pool as one shared battery that every member can follow, each counting at most its own power and energy, and a pre-trade check proves the split before any order is released. A pool short by 0.1 MW or more is not released."

[[extra.faq]]
q = "Can flexpool schedule a CHP or a heat pump with heat storage?"
a = "Yes, one heat site: a CHP or heat pump with its tank and peak boiler, planned against day-ahead prices so the demand is met every hour. It shows the cost with and without the tank, and what the tank saves."

[[extra.faq]]
q = "Which markets does it cover?"
a = "German day-ahead (SDAC), the three intraday auctions (IDA1, IDA2, IDA3), FCR and aFRR capacity, and local flexibility markets over UFTP."

[[extra.faq]]
q = "How does flexpool know whether the TSO accepted its Fahrplan?"
a = "mako, which submits the Fahrplan, reports the TSO's answer per Bilanzkreis: an AS4 receipt (delivered, never accepted), a rejection with reasons (ACK, ANO) or a confirmation (CNF). flexpool checks it against the revision it handed over and shows every quarter the TSO confirmed differently."

[[extra.faq]]
q = "What does it cost and how is it licensed?"
a = "It is free, under MIT or Apache-2.0 at your option. It is written in Rust and starts with Docker in three minutes."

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
- **Explainable.** *Why?* on every order, and *Recompute* replays any release from its
  journal record alone.
- **Interoperable.** REST with OpenAPI, CloudEvents with published schemas, signed webhooks
  and MCP. Each one follows the [Open Utility Stack's](https://hupe1980.github.io/open-utility-stack/)
  conventions, so any platform that follows them can take the other side.

## Status

flexpool is pre-release software. The planning plane, the book, delivery, alarms, the
desk and the flexibility market run end to end on simulated and replayed data. Orders are
paper orders: no exchange is connected and no device is controlled.
[Get started](@/getting-started.md) in three minutes with Docker.
