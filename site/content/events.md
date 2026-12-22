+++
title = "Events"
description = "Every CloudEvent flexpool sends and receives: schemas, data classification, signed webhooks, deduplication and trace context."

[extra]
seo_title = "CloudEvents and signed webhooks · flexpool"
+++

flexpool talks to other systems through CloudEvents 1.0 in structured mode
(`application/cloudevents+json`), delivered as Standard Webhooks. It follows the
[Open Utility Stack conventions](https://hupe1980.github.io/open-utility-stack/docs/conventions/),
so any system that follows them can take the other side.

Receivers in Rust take the catalogue, the typed alarm and the envelope from
[`flexpool-events`](https://docs.rs/flexpool-events): `envelope::open_as::<Alarm>(&body)` opens a
delivered alarm or names what is wrong with it ([Build your own service](@/custom-service.md)).

## What flexpool sends

Every type is declared once, with its schema and classification, and every envelope is
built from that declaration: an undeclared type cannot leave.

| Type | `dataschema` | `dataclassification` | `subject` |
|---|---|---|---|
| `de.flexpool.alarm.raised` | [`…/events/v1/de.flexpool.alarm.raised.json`](https://hupe1980.github.io/flexpool/schemas/events/v1/de.flexpool.alarm.raised.json) | `internal`; for a unit in a home `confidential`, GDPR, `standard` | the alarm id |
| `de.flexpool.alarm.cleared` | [`…/events/v1/de.flexpool.alarm.cleared.json`](https://hupe1980.github.io/flexpool/schemas/events/v1/de.flexpool.alarm.cleared.json) | as above | the alarm id |
| `de.flexpool.flex.prognosis.sent` | `urn:open-utility-stack:flex-prognosis:1` | `confidential` | the congestion point |
| `de.flexpool.flex.offer.sent` | `urn:open-utility-stack:flex-offer:1` | `confidential` (prices) | the congestion point |
| `de.flexpool.erasure.confirmed` | `urn:open-utility-stack:erasure:1:confirmation` | `confidential`, GDPR, `standard` | the erased person's reference |

flexpool's own schemas are closed JSON Schemas (`additionalProperties: false`) with the
major version in the path, so an additive change keeps the URI and a breaking one gets a
new URI.

Every event carries:

- **`source`**: a URI naming the deployment (`events.source`, such as
  `https://estate.example/tenants/swm/flexpool`), so `source` + `id` is unique.
- **`partitionkey`**: equal to `subject`. Events with the same key are ordered.
- **`time`**: RFC 3339 in UTC, ending in `Z`.
- **`correlationid` and `causationid`**: on every event another one caused.
- **`authtype` and `authid`**: who caused it: `service_account` and the requesting grid operator's
  `source` for an offer or an erasure confirmation; for a prognosis a person sent, `api_key` and the
  token's fingerprint (`token:1a2b3c4d`), or `user` and a pseudonym (`user:` and 16 hex digits of
  the identity's SHA-256) for a proxy user. A name, an e-mail address or a credential never leaves
  the installation; the offer keeps the identity (`sent_by`), so you can resolve the pseudonym. An alarm,
  which the alarm engine raises, carries neither.
- **`traceparent`**: the W3C trace that started the chain. It is never rewritten per hop;
  each HTTP delivery sends its own span of that trace in the `traceparent` header.

Market events (prognoses, offers, erasure confirmations) are recorded in the journal before they
leave and reach every receiver byte for byte as recorded, across restarts; a receiver may get one
twice after a crash and deduplicates on `source` + `id`
([Flexibility market](@/flexibility.md#delivered-exactly-as-recorded)). Alarm pages are best effort.

## What flexpool receives

`POST /api/v1/events` takes one structured event or a JSON array of them:

| `dataschema` | What flexpool does |
|---|---|
| `urn:open-utility-stack:flex-request:1` | drafts an offer ([Flexibility market](@/flexibility.md)) |
| `urn:open-utility-stack:flex-order:1` | records the order against the offer it orders |
| `urn:open-utility-stack:flex-settlement:1` | recomputes it and records a verdict |
| `urn:open-utility-stack:erasure:1` | acts on it ([Data protection](@/privacy.md)) |
| `urn:open-utility-stack:fahrplan-acceptance:1` | records the TSO's answer to a Fahrplan ([Book](@/book.md#what-came-of-the-fahrplan)) |

The rules, in the order flexpool applies them:

1. **Signed.** The body must carry a valid Standard Webhooks signature by one of
   `events.inbound_secrets`, made within five minutes, and the request passes the daemon's
   authentication. Without both, the answer is `401`. In scenario mode the
   [sandbox's grid operator](@/flexibility.md#try-it-in-the-sandbox) signs with a secret of
   its own that exists only for that run.
2. **By contract, not by sender.** An event is selected by its `dataschema` alone, compared
   exactly, fragment included. Its `type` and its sender do not matter.
3. **Classified.** An event without `dataclassification`, or with a value flexpool does not
   recognise, is refused. So is `dataregulation` without `datacategory`.
4. **Once.** Events are deduplicated on `source` + `id`. A repeat is answered `duplicate`
   and changes nothing; an AS4 receipt after a business answer is answered `unchanged`.

The answer lists what happened to each event (`accepted`, `duplicate`, `unchanged` or `refused`,
with a reason). When every event is refused, the answer is `400`, so a sender can tell a bad
batch from a good one.

```sh
curl -s localhost:8380/api/v1/events \
  -H 'content-type: application/cloudevents+json' \
  -H "webhook-id: $ID" -H "webhook-timestamp: $TS" -H "webhook-signature: $SIG" \
  --data @request.json
```

## Tracing

Every HTTP request keeps its caller's `traceparent`, or starts a trace, and its log span
names the trace id. Each inbound event is processed in a span named by the OpenTelemetry
semantic conventions for messaging and CloudEvents (`cloudevents.event_id`,
`cloudevents.event_source`, `cloudevents.event_type`, `cloudevents.event_subject`), with
the event's own `traceparent` recorded as its link.

### Export over OTLP

Set `OTEL_EXPORTER_OTLP_ENDPOINT` and flexpoold exports spans over OTLP/HTTP (protobuf) as
`service.name=flexpoold`; the other `OTEL_EXPORTER_OTLP_*` variables (headers, timeout, the
traces endpoint) configure the exporter. Without it no exporter exists. Two spans leave, and only
these, with fields chosen where they are made:

| Span | Fields |
|---|---|
| `request` | method, route template (`/api/v1/flex/offers/{id}/send`, never the path), status |
| `delivery` | event type, the receiver's key (never its URL), status, attempt |

Each one's parent is the trace flexpool already carries, so the request span, the CloudEvents it
leads to and the webhook delivery share one trace id; a delivery's `traceparent` names its own span,
so the receiver's work hangs under it. Spans wait in a bounded batch queue: a slow collector drops
spans, never delays a request. A plain `http://` endpoint off this host is logged as a warning at
start.
