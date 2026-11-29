+++
title = "Desk"
description = "The operator's surface: Lage, Zeitstrahl, Anlagen, Meldungen, Übergabe and Integrationen — calm by default, loud on exception, in German and English."
+++

`flexpoold` serves the desk at `/` when `desk.dir` names a built desk — the container image does this
by default, so `docker compose up` opens it at [localhost:8080](http://localhost:8080).

## Lage

What matters now, readable in five seconds: whether flexpoold is reachable, which mode it runs in,
the next gate and the time remaining, and whether the day-ahead prices are known yet. Every value
shows its age; a value older than 15 seconds — or while flexpoold is unreachable — is drawn as
stale, never as current. If two polls in a row fail, a banner says since when the connection is lost.
With a portfolio, its tile says what the pool does now — feed-in, consumption, energy in storage —
and how many assets are in those totals; assets without data are one click away.

## Zeitstrahl

The replayed day on one time axis in Berlin time: the day-ahead prices as a step line, a dashed
marker at every gate, the now line at the test clock. Before publication the chart says when prices
will be known — flexpool never shows what was not yet known. The axis has 92 or 100 quarters on DST
days without gap or overlap. Under the prices lies the [forecast](@/forecast.md) fan — the 80 % and
50 % bands and the dashed median — drawn already before publication; after it, one sentence says how
the forecast did. Below: the forecast quality of every model over the last 14 days (choose one there;
`?model=` in the URL), and the prices and quantiles as a table — for screen readers and for copying.

## Plan

Per battery pool: expected revenue with its range and worst 10 %, one sentence why (charge and
discharge windows against the water value), three aligned charts — price, power, state of charge — and
the orders as a table. Risk and forecast model are in the URL; after publication each pool shows what
it earned against perfect foresight. See [Plan](@/plan.md).

## Buch

The pre-trade checks of the chosen plan, the release with its digest, the kill switch (a red banner on
every view while halted) and, after the auction, positions per pool and the Fahrplan as CSV; during delivery the Fahrplan
against what the batteries delivered ([Delivery](@/delivery.md)). See [Book](@/book.md).

## Anlagen

The [portfolio](@/portfolio.md) as a list: totals per pool, filters for pool and kind, and one search
field for id, MaLo, SR-ID and TR-ID. Selecting an asset opens its detail — technical unit, reserve
group, owner, slices — and the URL names it, so a colleague can open the same asset. At its top the
detail shows the asset now: power with its direction, state of charge, the value's age and quality,
and the day so far as one bar per quarter hour. The list filters by quality too. Without a
portfolio the view says how to configure one.

## Meldungen

What needs attention, one cause at a time — highest priority first, priority as shape and word
(▲ high, ◆ medium, ● low), never colour alone. Acknowledging is one tap; details fold out with what to
do, the cause, the consequence and how fast to respond. Shelving asks for a reason and a duration
(at most one shift) and the alarm comes back by itself. In a flood, low alarms fold away. A strip
shows how the alarm system performs against its targets. The nav badge counts unacknowledged high
and medium alarms; *Ton an* plays a short tone for new ones (armed by the operator — browsers allow
no sound before a click). It works on a phone: a page links straight to its alarm. See
[Alarms](@/alarms.md).

## Übergabe

The shift handover, generated from the journal: active and shelved alarms, what was raised and
cleared during the shift, notes, and the incoming operator's acceptance. It prints.

## Integrationen

Every connection to devices: protocol and address, connected or down and since when, the age of the
last value, counters and the last errors — so "is it the asset or the link?" has an answer without a
log file. A connection that is down leads the list. Below, *Ausgehend* lists every page sent to a
webhook with its status and attempts, and sends one again. In the sandbox the simulator is the one
connection, and the scenario's faults are its messages. See [Telemetry](@/telemetry.md).

## Keyboard

| Keys | Action |
|---|---|
| <kbd>g</kbd> <kbd>l</kbd> | Lage |
| <kbd>g</kbd> <kbd>z</kbd> | Zeitstrahl |
| <kbd>g</kbd> <kbd>p</kbd> | Plan |
| <kbd>g</kbd> <kbd>b</kbd> | Buch |
| <kbd>g</kbd> <kbd>a</kbd> | Anlagen |
| <kbd>g</kbd> <kbd>m</kbd> | Meldungen |
| <kbd>g</kbd> <kbd>u</kbd> | Übergabe |
| <kbd>g</kbd> <kbd>i</kbd> | Integrationen |
| <kbd>/</kbd> | Search assets |
| <kbd>n</kbd> | Next gate (sandbox) |
| <kbd>t</kbd> | Appearance: system → dark → light |
| <kbd>?</kbd> | Shortcut sheet |

Shortcuts never fire while a form control has focus, and the shortcut sheet can turn them off
(WCAG 2.1.4). Screen, day, language, filters and the selected asset are in the URL
(`/?view=anlagen&pool=nord&asset=bess-hamburg-1`), so every view can be linked.

## Develop

```sh
just dev-ui     # the desk on recorded fixtures — no backend, no Rust
just dev-desk   # against a local flexpoold (vite proxies /api)
just desk       # types, lint, guards, unit tests, build, size budget, token drift
just desk-e2e   # Playwright + axe in light and dark against real flexpoold processes
```

The desk reads only the daemon's public API; its types are generated from the committed OpenAPI
document. It computes nothing that decides — it formats what flexpoold returns. Design tokens come from
mako's desk, extended for operations: alarm priorities, data quality, modes and a muted palette for
chart series.

## Security

Desk responses carry a Content-Security-Policy that allows scripts only from the daemon itself and
forbids framing, plus `X-Frame-Options: DENY`, `X-Content-Type-Options: nosniff` and
`Referrer-Policy: no-referrer`. Text from the daemon is always rendered as text. The clock endpoint
accepts only JSON and no response grants cross-origin access, so another website open in the
browser cannot move the clock.
