+++
title = "flexpool"
description = "The open market-side virtual power plant. Forecast, plan, bid, dispatch and settle flexibility inside hard risk and grid limits — and explain every decision."
+++

flexpool turns batteries, renewable parks and flexible loads into what the markets buy:
day-ahead and intraday energy, balancing reserve, and Redispatch. It plans as a trading book under
risk limits, never overrides a grid operator's limit, and gives every asset owner a receipt that
shows what was committed, what was delivered, what it earned — and why.

## Principles

| | |
|---|---|
| **Explainable** | Every bid and setpoint answers "why?" from a stored record, in euros |
| **Exact** | Energy and money are exact decimals; business time is the Berlin quarter-hour |
| **Grid first** | Grid and safety limits are hard constraints, never bought back by a price |
| **Simulation first** | Every feature runs against replayed market days before a real one |
| **Open** | MIT OR Apache-2.0, open standards, part of an open utilities stack |

## Status

Pre-alpha. The foundation is in place: exact types, the quarter-hour calendar and the
`flexpoold` daemon with its health check and API description. No market is connected and no
asset is controlled yet. [Get started →](@/getting-started.md)
