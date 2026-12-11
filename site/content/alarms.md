+++
title = "Alarms"
description = "One alarm per cause by ISA-18.2 and EEMUA 191, acknowledged on a tamper-evident journal, handed over between shifts, paged as signed events."

[extra]
seo_title = "Alarm management by ISA-18.2 · flexpool"
+++

An alarm in flexpool is something an operator must act on. Every alarm type says what happened, what
it means if nobody acts, what to do, and how fast; everything else is an event in the history.

{{ <screenshot view="alarms" alt="Alarms: one medium alarm, 'Pool Nord: delivery deviates from the schedule', with the affected assets, the response time and the Acknowledge and Shelve buttons." eager={true} lang="en" /> }}

## Alarm types

The types and their numbers are dated rules in `rules/alarms.toml`, citing ISA-18.2 and EEMUA 191 —
reviewed like any other rule, not hidden in code.

| Alarm | Priority | Raised after | Cleared after |
|---|---|---|---|
| Pool with less than 90 % of its rated power reporting current values | ▲ high (respond within 15 min) | 2 min | 2 min |
| Connection down — one alarm for the connection, its assets as a count | ◆ medium (30 min) | 30 s | 60 s |
| Asset reports implausible values | ◆ medium (60 min) | 60 s | 60 s |
| Asset without data | ● low (4 h) | 5 min | 60 s |
| Asset reports stale values | ● low (4 h) | 5 min | 60 s |
| Pool delivery deviates from the schedule by more than 10 % of its battery power, or less than 90 % measured ([Delivery](@/delivery.md)) | ◆ medium (15 min) | the quarter hour | the first quarter hour back within both |
| The TSO's aFRR setpoint is missing for 30 s ([Real-time reserve](@/realtime.md)) | ▲ high (5 min) | at once | at once |
| The real-time core has no valid plan | ▲ high (15 min) | at once | at once |
| The real-time core is silent for 30 s while aFRR is held | ▲ high (5 min) | at once | at once |

A condition shorter than its delay raises nothing. An alarm is dated when its condition began plus
the delay — also when the sandbox clock jumps. Asset alarms behind a connection that is down are
suppressed: one cause, one alarm.

## Acknowledge, shelve, return

- **Acknowledge** — one tap. An acknowledged alarm leaves the list when its condition clears; one
  that clears unacknowledged waits as *returned, unacknowledged* until someone has seen it.
- **Shelve** — with a reason, for at most 8 hours (one shift). It comes back by itself when the time
  is up and the condition is still there.
- Every action records **who**: the authenticating proxy's user, `token:` with the token's
  fingerprint, or `local@` with the address.

## The journal

Every alarm raised and cleared, every acknowledgement, shelving, note and handover acceptance — and
every [trading event](@/book.md) (release, withdrawal, halt, resume) and every event the market
[owes a receiver](@/flexibility.md#delivered-exactly-as-recorded) — is a line in the journal, each
chained to the one before by SHA-256. It is flexpoold's system of record; there is no database. Set
`journal.path` to keep it in a file across restarts (required with `flex.markets` or
`erasure.webhooks`). A release survives a restart with it: flexpoold restores each recent day's
last release, its orders and its frozen routes, from the journal:

```sh
FLEXPOOL_JOURNAL_PATH=/var/lib/flexpool/journal.jsonl flexpoold
flexpool alarms verify /var/lib/flexpool/journal.jsonl   # ✓ 1,204 records, chain intact
```

An altered, removed, inserted or reordered line is named by `verify`, and flexpoold refuses to start
on it. In the sandbox the journal stays in memory.

## Handover

*Handover* (<kbd>g</kbd> <kbd>u</kbd>) is generated from the journal: active alarms, shelved ones with
their return time, what was raised and cleared during the shift, and the notes. The incoming operator
accepts it — on the record. It prints cleanly.

## Paging

High and medium alarms (configurable) are sent to webhooks as [CloudEvents 1.0](https://cloudevents.io)
signed per [Standard Webhooks](https://www.standardwebhooks.com) — what PagerDuty, Opsgenie or Teams
integrations accept. A failed delivery is retried after 5 s, 30 s, 2 min, 10 min, 30 min, 1 h, 2 h and
4 h; *Integrations* lists every delivery and can send one again. The sandbox never pages.

```sh
flexpool alarms secret            # prints a whsec_… secret for the receiver and the configuration
export FLEXPOOL_ALARMS_WEBHOOKS=https://events.pagerduty.example/hook
export FLEXPOOL_ALARMS_WEBHOOK_SECRET=whsec_…
export FLEXPOOL_ALARMS_DESK_URL=https://desk.example     # pages link to the alarm
```

```json
{
  "specversion": "1.0",
  "id": "630162f1bddfd5ef-17",
  "source": "flexpoold",
  "type": "de.flexpool.alarm.raised",
  "time": "2025-10-01T10:08:01Z",
  "subject": "alarm.pool-availability/sued",
  "datacontenttype": "application/json",
  "data": {
    "alarm": "alarm.pool-availability/sued",
    "priority": 1,
    "title": { "de": "Pool Süd: weniger als 90 % …", "en": "Pool Süd: less than 90 % …" },
    "action": { "de": "…", "en": "…" },
    "respond_minutes": 15,
    "since": "2025-10-01T10:08:01Z",
    "affected": 4,
    "link": "https://desk.example/?view=alarms&alarm=alarm.pool-availability/sued"
  }
}
```

Headers: `webhook-id` (the event id; deduplicate on it — retries keep it), `webhook-timestamp` and
`webhook-signature` (`v1,` + base64 HMAC-SHA256 of `id.timestamp.body`). Any Standard Webhooks
library verifies it. URLs must be HTTPS (HTTP only to loopback) and redirects are not followed.

## Measured

*Alarms* shows the alarm system against its philosophy over the last 24 hours: alarms per 10
minutes against the target of 1, the busiest 10 minutes and whether that was a flood (10 or more),
alarms standing longer than 24 hours, and the most frequent ones — chattering ones marked.

## API

| Method | Path | Answer |
|---|---|---|
| `GET` | `/api/v1/alarms` | Alarms by priority, shelved alarms, the latest records, KPIs |
| `POST` | `/api/v1/alarms/acknowledge` | `{"alarm": "…"}` |
| `POST` | `/api/v1/alarms/shelve` | `{"alarm": "…", "minutes": 60, "reason": "…"}` |
| `POST` | `/api/v1/alarms/unshelve` | `{"alarm": "…"}` |
| `GET` | `/api/v1/handover?hours=8` | The handover |
| `POST` | `/api/v1/handover/notes` | `{"text": "…"}` — 1–2,000 characters |
| `POST` | `/api/v1/handover/accept` | `{}` |
| `GET` | `/api/v1/journal?after=&limit=` | Records, oldest first |
| `GET` | `/api/v1/deliveries` | Webhooks and deliveries |
| `POST` | `/api/v1/deliveries/resend` | `{"id": 7}` |

Actions take JSON bodies only (anything else is `415`), so a web page elsewhere cannot silence an
alarm from the operator's browser. Remote clients need a [token](@/portfolio.md#who-may-read-it).
