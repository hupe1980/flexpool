+++
title = "Trading controls"
description = "Every control between plan and market in one place, with the values the checks use right now, gaps first, a fingerprint recorded with each release, and a Markdown document for REMIT Art. 5a control documentation."
+++

What stops a wrong order? An auditor asks it, so does a new trader and so does the operator's
compliance officer. flexpool answers from the same settings and rules its checks use, not from a
document someone keeps up to date by hand.

## What REMIT asks

Regulation (EU) 2024/1106 added Article 5a to REMIT. A market participant that trades
wholesale energy products algorithmically must have effective systems and risk controls,
notify its national regulator and ACER, and describe them to the regulator on request: its trading
parameters and limits, its key controls and how they are tested. ACER explained in its open letter
of 30 July 2024 how it reads the article; it follows MiFID II Article 17.

**flexpool documents; it does not decide.** Whether its plan, which a person checks and releases, is
algorithmic trading under Art. 5a is for the operator and its regulator to say. The controls are
in force either way. This page is what the operator's documentation can draw on.

**Order reporting is the venue's.** Orders placed on an organised market place are reported to ACER
by that market place (Implementing Regulation 1348/2014, Art. 6(1)). flexpool therefore keeps no
order report of its own: the [journal](@/alarms.md#the-journal) records each release.

## In the desk

*Book* (<kbd>g</kbd> <kbd>b</kbd>) ends with **Trading controls**:

- **Gaps first** — a control that does not act names what closes it, e.g. *Set journal.path*.
- **The controls in force**, one click away, each with what it does, its settings as they are now,
  and the tests in this repository that prove it.
- **What the plan may choose from**: the forecast models, the risk settings and the fingerprint of
  the rule packs.
- **Download as Markdown** — the same, in the desk's language, ready for the operator's control
  documentation. Every value is a code span with pipes and backticks escaped, so no setting can
  break the table. The file is named after the fingerprint: `flexpool-controls-<8 hex>.md`.

## The controls

| Control | Area | Gap when |
|---|---|---|
| Plan parameters | Algorithm | — (`plan.round_trip_percent`, `plan.cycle_cost`, `plan.ida_min_gain_eur`) |
| Largest order | Pre-trade | — (`book.max_order_mw`; 0 caps at the pool's rated power) |
| Largest purchase of the day | Pre-trade | `book.max_day_buy_eur` is 0 |
| Price limits | Pre-trade | no rule pack covers the day (day-ahead and the IDA range) |
| Market time units | Pre-trade | no rule pack covers the day |
| Gate closure | Pre-trade | no rule pack covers the day (day-ahead and IDA1 gates) |
| Kill switch | Kill switch | — ([Book](@/book.md)) |
| Released by a person | Release | — (no agent has a tool to release; see [Agents](@/agents.md)) |
| Alarms | Monitoring | — ([Alarms](@/alarms.md)) |
| Paging | Monitoring | `alarms.webhooks` is empty |
| Journal | Records | `journal.path` is empty |
| Decision record | Records | — ([Recompute](@/explanations.md#recompute)) |
| Access | Access | — (`auth.*`, `http.allowed_hosts`) |

A secret is never shown: `auth.token_hashes` reads `configured` or `not set`, and so does a webhook
list.

## The fingerprint

The controls have one fingerprint: SHA-256 over each control's id, status and values and over
what the plan may choose from. It stays the same on every read until a setting or a rule
changes.

Each release records it in the journal (`controls=sha256:…`). *Recompute* compares it with the one in
force now: if they differ, *Controls changed since release* appears beside the verdict. That is no
failed recompute. The release stands as released, and the documentation of that day is the one the
fingerprint names.

## API

| Method | Path | Answer |
|---|---|---|
| `GET` | `/api/v1/book/controls?day=` | `{version, sandbox, day, fingerprint, algorithm, controls[]}`, gaps first; each control `{id, group, status, settings[], evidence[]}` |
| `GET` | `/api/v1/book/day-ahead/replay?day=` | also `controls_recorded`, `controls_current`, `controls_current_match` |

The MCP tool `get_trading_controls` reads the same (level `read`). An agent can explain the controls;
it cannot change one.

```sh
curl -s localhost:8380/api/v1/book/controls | jq '.controls[] | select(.status=="gap") | .id'
```
