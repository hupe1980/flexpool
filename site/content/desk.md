+++
title = "Desk"
description = "The operator's surface for forecast, plan, book, flexibility and alarms: calm by default, loud on exception, in German and English."

[extra]
seo_title = "Operator desk for a virtual power plant · flexpool"
+++

`flexpoold` serves the desk at `/` when `desk.dir` names a built desk — the container image does this
by default, so `just demo` opens it at [localhost:8380](http://localhost:8380).

## Overview

{{ <screenshot view="overview" alt="Overview: the open alarm, the connection to flexpoold, the sandbox scenario, the next gate with the time remaining, the price now and the day's low and high, and the portfolio's feed-in, consumption and stored energy." dark={true} eager={true} lang="en" /> }}

What matters now, readable in five seconds: whether flexpoold is reachable, which mode it runs in,
the next gate and the time remaining, and the day-ahead day: the price now, the low and the high
with their times, the day as a step line, or when the prices will be published. Every value
shows its age; a value older than 15 seconds — or while flexpoold is unreachable — is drawn as
stale, never as current. If two polls in a row fail, a banner says since when the connection is lost.
With a portfolio, its tile says what the pool does now — feed-in, consumption, energy in storage —
and how many assets are in those totals; assets without data are one click away.

## Timeline

{{ <screenshot view="timeline" alt="Timeline: the day's prices inside the forecast's fan of central intervals, the gates as markers and the now line; below it Pool Nord's planned position with the headroom held for balancing, its state of charge and what-if buttons, on the same axis; a table scoring the forecast models." lang="en" /> }}

The replayed day on one time axis in Berlin time: the day-ahead prices as a step line, a dashed
marker at every gate, the now line at the test clock. Before publication the chart says when prices
will be known — flexpool never shows what was not yet known. The axis has 92 or 100 quarters on DST
days without gap or overlap. Under the prices lies the [forecast](@/forecast.md) fan — the 80, 60,
40 and 20 % intervals and the dashed median — drawn already before publication; after it, one sentence says how
the forecast did.

Under the prices, on the same axis and with the same cursor, lies one pool's **position**: what the
plan sells (up) and buys (down) each quarter hour, the state of charge in the hover; choose the pool
there (`?pool=`). Faint lines mark the rated power; where the pool holds balancing reserve, a band
at the edge shows the part promised to the grid operator, so the plan's position visibly stays in
what is left. Beneath, the planned state of charge between its 10 % and 90 % limits. Beside it the pool's *What if …* buttons, the same as in *Why?*: pressed, the
variant is drawn dashed over the plan, a lane of bars shows variant minus plan, and one sentence
names the quarter hour that changes most, the expected revenue and the worst 10 % (`?wi=`). A
what-if is a question, never a plan. Below: the forecast board, which compares every model over the last 14 days and says whether one is really better (choose one there;
`?model=` in the URL), and the prices and quantiles as a table — for screen readers and for copying.

## Plan

{{ <screenshot view="plan" alt="Plan for Pool Nord: revenue on paper against perfect foresight, the expected revenue with its range and worst 10 %, one sentence on the charge and discharge windows, and charts of price, power and state of charge." lang="en" /> }}

Per battery pool: expected revenue with its range and worst 10 %, one sentence why (charge and
discharge windows against the water value), three aligned charts — price, power, state of charge — and
the orders as a table. Risk and forecast model are in the URL; after publication each pool shows what
it earned against perfect foresight. See [Plan](@/plan.md).

## Book

{{ <screenshot view="book" alt="Book during delivery: the three intraday auctions released, each pool's position per auction, and a battery trip in Pool Nord with buy proposals for the next hour." lang="en" /> }}

The pre-trade checks of the chosen plan, the release with its digest, the kill switch (a red banner on
every view while halted) and, after the auction, positions per pool, where each Fahrplan goes, the CSV and the nomination; during delivery the Fahrplan
against what the batteries delivered ([Delivery](@/delivery.md)). See [Book](@/book.md).

## Flexibility

Requests from grid operators, one card each: the request, the draft offer with the share that
fits and why, the requested band against the offer per quarter hour, *Send offer …* with a
dialog that states what is committed, the order, and the verdict on the settlement with the
differing quarter hour marked. Erasures that wait for a person are listed on top. See
[Flexibility market](@/flexibility.md).

{{ <screenshot view="flex" alt="Flexibility: a request from 17:00 to 19:00, the offered 0.28 MW, the band chart, the offer sent and ordered, and the settlement disputed at ISP 72." lang="en" /> }}

## Prequalification

The TSO's operating test for FCR and aFRR, rehearsed on the sandbox: the form with the most the
storage allows, the verdict with the first failure in words, the double peak with each phase's
bands (click a phase to see it second by second), the nine phases, the storage checks and the
evidence. On top, the portfolio against the KRITIS thresholds. See [Prequalification](@/pq.md).

{{ <screenshot view="pq" alt="Prequalification: the KRITIS bar, the rehearsal form and a passed FCR rehearsal of 36 MW." lang="en" /> }}

## Assets

{{ <screenshot view="assets" alt="Assets: the two pools with their power and energy, and a searchable table of batteries, heat pumps, EV chargers and PV systems with the status of their latest value." lang="en" /> }}

The [portfolio](@/portfolio.md) as a list: totals per pool, filters for pool and kind, and one search
field for id, MaLo, SR-ID and TR-ID. Selecting an asset opens its detail — technical unit, reserve
group, owner, slices — and the URL names it, so a colleague can open the same asset. At its top the
detail shows the asset now: power with its direction, state of charge, the value's age and quality,
and the day so far as one bar per quarter hour. The list filters by quality too. Without a
portfolio the view says how to configure one.

## Alarms

{{ <screenshot view="alarms" alt="Alarms: one medium alarm, 'Pool Nord: delivery deviates from the schedule', with the affected assets, the response time and the Acknowledge and Shelve buttons." lang="en" /> }}

What needs attention, one cause at a time — highest priority first, priority as shape and word
(▲ high, ◆ medium, ● low), never colour alone. Acknowledging is one tap; details fold out with what to
do, the cause, the consequence and how fast to respond. Shelving asks for a reason and a duration
(at most one shift) and the alarm comes back by itself. In a flood, low alarms fold away. A strip
shows how the alarm system performs against its targets. The nav badge counts unacknowledged high
and medium alarms; *Sound on* plays a short tone for new ones (armed by the operator — browsers allow
no sound before a click). It works on a phone: a page links straight to its alarm. See
[Alarms](@/alarms.md).

## Handover

The shift handover, generated from the journal: active and shelved alarms, what was raised and
cleared during the shift, notes, and the incoming operator's acceptance. It prints.

## Integrations

{{ <screenshot view="integrations" alt="Integrations: the sandbox simulator, connected, with its recent fault messages, and the outgoing paging, which is not set up." lang="en" /> }}

Every connection to devices: protocol and address, connected or down and since when, the age of the
last value, counters and the last errors — so "is it the asset or the link?" has an answer without a
log file. A connection that is down leads the list. Below, *Outgoing* lists every page sent to a
webhook with its status and attempts, and sends one again. In the sandbox the simulator is the one
connection, and the scenario's faults are its messages. See [Telemetry](@/telemetry.md).

## Keyboard

| Keys | Action |
|---|---|
| <kbd>g</kbd> <kbd>l</kbd> | Overview |
| <kbd>g</kbd> <kbd>z</kbd> | Timeline |
| <kbd>g</kbd> <kbd>p</kbd> | Plan |
| <kbd>g</kbd> <kbd>b</kbd> | Book |
| <kbd>g</kbd> <kbd>f</kbd> | Flexibility |
| <kbd>g</kbd> <kbd>q</kbd> | Prequalification |
| <kbd>g</kbd> <kbd>a</kbd> | Assets |
| <kbd>g</kbd> <kbd>m</kbd> | Alarms |
| <kbd>g</kbd> <kbd>u</kbd> | Handover |
| <kbd>g</kbd> <kbd>i</kbd> | Integrations |
| <kbd>/</kbd> | Search assets |
| <kbd>n</kbd> | Next gate (sandbox) |
| <kbd>t</kbd> | Appearance: system → dark → light |
| <kbd>?</kbd> | Shortcut sheet |

Shortcuts never fire while a form control has focus, and the shortcut sheet can turn them off
(WCAG 2.1.4). Screen, day, language, filters and the selected asset are in the URL
(`/?view=assets&pool=nord&asset=bess-hamburg-1`), so every view can be linked.

## Develop

```sh
just dev-ui     # the desk on recorded fixtures — no backend, no Rust
just dev-desk   # against a local flexpoold (vite proxies /api)
just desk       # types, lint, guards, unit tests, build, size budget, token drift
just desk-e2e   # Playwright + axe in light and dark against real flexpoold processes
just screenshots  # the screenshots on this site, taken from the demo
```

The desk reads only the daemon's public API; its types are generated from the committed OpenAPI
document. It formats what flexpoold returns and decides nothing.

## Security

Desk responses carry a Content-Security-Policy that allows scripts only from the daemon itself and
forbids framing, plus `X-Frame-Options: DENY`, `X-Content-Type-Options: nosniff` and
`Referrer-Policy: no-referrer`. Text from the daemon is always rendered as text. The clock endpoint
accepts only JSON and no response grants cross-origin access, so another website open in the
browser cannot move the clock.
