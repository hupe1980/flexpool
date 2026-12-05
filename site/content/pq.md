+++
title = "Prequalification"
description = "Rehearse the TSO's operating test for FCR and aFRR on the sandbox: nine phases judged by the PQ conditions, the double peak with its bands, evidence recomputed from the journal, and the portfolio against the KRITIS thresholds."
+++

Before a reserve group may bid FCR or aFRR, the TSO watches it run a programme: nine phases of
15 minutes, reserve held and then delivered both ways. A group that fails waits for a new date.
flexpool runs the same programme on the sandbox first. It judges the result by the PQ conditions and
keeps the evidence on the record.

**A rehearsal, not the test.** It runs on the sandbox's simulated group and never reaches a device.
The daemon refuses it outside the sandbox. The real operating test is run with the TSO.

## In the desk

{{ <screenshot view="pq" alt="Prequalification: the KRITIS bar with the portfolio's 85.5 MW against the 36 MW and 104 MW thresholds, the form to start a rehearsal, and a passed FCR rehearsal of 36 MW with both directions prequalifiable." lang="en" /> }}

*Prequalification* (<kbd>g</kbd> <kbd>q</kbd>):

- **KRITIS** at the top: the portfolio's installed net capacity against both thresholds, and what
  follows ([below](#kritis)).
- **Start a rehearsal.** Pick the reserve group, FCR or aFRR and the power to prove. The form starts
  at the most the [storage rules](#storage) allow. The start is optional. Set it to the time of a
  scenario fault to see the group fail. In the demo the Kiel battery trips from 18:45 to 19:30 on 2 October, so a rehearsal starting at 18:30 loses it in both positive activations.
- **The verdict** says the first failure in words, for example *Proven 23.995 MW of the 36 MW
  claimed*. Below it is the prequalifiable power per direction. The direction that fell short is
  marked.
- **The double peak**: setpoint (dashed) and actual reserve per second, each phase's allowed and
  acceptable band, failed phases tinted. Click a phase to see it second by second, with the end of
  its power change period marked. Point at the chart for the values at that second.
- **The nine phases** in a table: mean, power change period (FCR) or reaction time (aFRR), and how
  many seconds fell in each band.
- **Storage** checks and the **evidence** downloads.
- **Rehearsals**, newest first. Each one is a journal entry and shows in the [handover](@/alarms.md).

## The operating test

The PQ conditions (version 1.05 of 5 July 2024) set the programme and the judgement. flexpool
reads every value from the dated rule pack `pq.toml`, citing the conditions.

| | FCR | aFRR |
|---|---|---|
| Programme | R, A+, R, A+, R, A−, R, A−, R, 900 s each (`pq.phase`) | the same |
| Setpoint | −P · Δf / 200 mHz, Δf = ∓200 mHz (`pq.fcr.deviation`) | ±P |
| Power change period | until the setpoint is first reached, at most 30 s (`pq.fcr.power-change`) | 300 s (`pq.afrr.power-change`), reaction within 30 s (`pq.afrr.reaction`) |
| Values judged | transient period up to 90 s (`pq.fcr.transient`), then stationary | stationary period |
| Bands around the phase mean, share of P_pq | transient ±20 % / ±30 %, stationary ±10 % / ±20 % | ±5 % / ±10 % |
| Passes when | at least 95 % allowed (`pq.allowed-share`), none outside the acceptable band, over-fulfilment in the power change period at most 30 % | the same, without over-fulfilment |

**Prequalifiable power**, per direction, is the smallest activation mean minus the largest
reservation mean. A rehearsal fails when it is below 99 % of the power claimed.

**The response** is the sandbox's: each battery takes its share by rated power, with a dead time of
1–2 s, a first-order ramp, noise of ±1 % and its state of charge. The scenario's faults act on it:
a tripped or offline battery delivers nothing, and a stuck reading freezes. Everything follows from
the scenario's seed, so the same rehearsal gives the same seconds.

## Storage

| Check | Rule | Required |
|---|---|---|
| FCR power | `fcr.battery-share` (eq. 3.9) | rated power at least 1.25 × P |
| FCR energy | `pq.fcr.energy` (3.1.5) | at least 55 min × P |
| aFRR energy | `afrr.endurance`, `pq.afrr.pq-energy` (2.7.1) | at least 2 × max(60 min × P, 15 min × P_pq) |

The form's maximum follows from the same rules: the demo's *RG Nord 1* (45 MW, 90 MWh) may claim
36 MW of FCR and 45 MW of aFRR.

## Evidence

- **Seconds (CSV)**, one row per second: `time_utc, phase, period, setpoint_mw,
  operating_point_mw, actual_mw, reserve_mw, frequency_hz, status`, and one column per technical
  unit. The units are the ones the portfolio names, never an asset.
- **Report (Markdown)**: inputs, programme, the result per phase and direction, the storage checks
  and the fingerprints.

The journal records only the inputs, the fingerprints of the rules, the scenario and the group, and
the CSV's digest. Each download recomputes the seconds and serves them only when the digest matches.
The CSV's `ETag` is that digest. When an input has changed since, the answer is
[`409 conflict`](@/problems/conflict.md) naming it, for example *the rules changed since*.

**What it does not keep.** The sandbox journal is in memory, so a rehearsal lasts as long as its
sandbox runs. The PQ conditions ask for six weeks of 1-second data from real activations. That
archive is kept by the [real-time core](@/realtime.md), one file per reserve group and day.

## KRITIS

An aggregator is a *Digitaler Energiedienst* under the BSI-KritisV (Annex 1, Part 3, No. 1.1.2). It
is a critical infrastructure from **104 MW** of installed net capacity, or from **36 MW** once
prequalified for FCR. A successful FCR prequalification can therefore make the operator a KRITIS
operator. The obligations that follow:

- Registration with the BSI.
- An ISMS under the IT security catalogue, § 5c EnWG.
- Reporting of significant incidents.

The desk shows this from the dated rules `kritis.threshold` and `kritis.threshold-fcr`. The
capacity it counts is every asset's rated power. A reserve group counts as prequalified for FCR when
the portfolio declares it.

The real-time plane, `flexrtd`, is the critical core in its own zone (no desk, no MCP, no internet
egress), joined to `flexpoold` by one signed conduit that `flexrtd` opens. See
[Real-time reserve](@/realtime.md).

## API

| Method | Path | Answer |
|---|---|---|
| `GET` | `/api/v1/pq/groups` | Reserve groups with their maximum FCR and aFRR, and `kritis` |
| `GET` | `/api/v1/pq/rehearsals` | The rehearsals, newest first (MCP `list_pq_rehearsals`) |
| `POST` | `/api/v1/pq/rehearsals` | `{group, product, mw, start?}` → `201` with the result. Sandbox only; outside it [`409 conflict`](@/problems/conflict.md). No MCP tool |
| `GET` | `/api/v1/pq/rehearsals/{seq}` | One rehearsal with its phases and seconds |
| `GET` | `/api/v1/pq/rehearsals/{seq}/evidence.csv` | The seconds, recomputed; `ETag` is the digest |
| `GET` | `/api/v1/pq/rehearsals/{seq}/report.md` | The report, recomputed |
