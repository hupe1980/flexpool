+++
title = "Flexibility market"
description = "How flexpool answers a grid operator: a request becomes an offer built from the batteries behind the congestion point, a person sends it, and every settlement is recomputed before it is accepted."
+++

A distribution grid operator (DSO) that expects congestion asks aggregators for
flexibility: less consumption, or more, in certain quarter hours behind one congestion
point. flexpool is the aggregator. It speaks UFTP 3.1 (the USEF Flex Trading Protocol,
used by LF Energy Shapeshifter) as the Open Utility Stack profiles it:

| Document | Direction | What it says |
|---|---|---|
| `flex-request@1` | DSO → flexpool | which ISPs need a deviation, and how much |
| `flex-prognosis@1` | flexpool → DSO | the power flexpool expects at the congestion point all day: the baseline |
| `flex-offer@1` | flexpool → DSO | what flexpool can deliver, at what price |
| `flex-order@1` | DSO → flexpool | which option the DSO buys, and what share of it |
| `flex-settlement@1` | DSO → flexpool | what was delivered, per ISP, and what it is worth |

An ISP (imbalance settlement period) is one quarter hour, numbered from 1 per day: a
normal day has 96, the spring day 92, the autumn day 100. Power is in whole watts, and
**positive means consumption**: an offer of −250 000 W is 250 kW less consumption (or more
feed-in) at the congestion point.

## In the desk

*Flexibility* (`g f`) shows each request as a conversation: request, draft, sent, order,
settlement. Each card has the requested band against the offered deviation per quarter hour,
the share that fits and why, and the verdict on the settlement with the differing quarter
hour marked.

{{ <screenshot view="flex" alt="Flexibility: a request for 0.2 to 0.6 MW less consumption from 17:00 to 19:00, the offered 0.28 MW (47 % of what was asked, the batteries hold no more), the band chart, the offer sent and ordered, and the settlement disputed at ISP 72." dark={true} lang="en" /> }}

## Where the units are

Each asset that takes part names the congestion point it sits behind, as a UFTP entity
address, in the optional `congestion_point` column of `assets.csv`:

```csv
id,kind,technical_unit,owner,rated_kw,energy_kwh,malo,sr_id,tr_id,congestion_point
home-nord-00000-bat,battery,homes-nord,haushalte,8,5.8,50000000063,,,ea1.2026-11.netz-nord.example:cp-hh-nord
```

An entity address is `ean.<18 digits>` or `ea1.<yyyy-mm>.<domain>:<id>`. Today flexpool
offers from batteries; other kinds stay out until the planner hands over a schedule for
them.

## From a request to an offer

A request arrives as a signed CloudEvent (see [Events](@/events.md)). flexpool builds the
offer at once, deterministically, and keeps it as a **draft**:

1. **Units.** Every battery behind the congestion point becomes an energy envelope for the
   request's day: from −rated (discharge) to +rated (charge), never below empty or above
   full, starting half full. The state of charge at a future quarter hour is not known, so
   the offer does not pretend to know it.
2. **Headroom.** The envelopes are summed into the pool's envelope (`flexibility::pool::aggregate`),
   and its headroom says how far the pool may move from its plan in each ISP.
3. **Target.** In each ISP the request marks `requested`, the offer takes the deviation inside
   the requested band and inside the headroom, as far from zero as both allow. A requested
   band has one direction (UFTP § 3.8.2); a band across zero is refused with the ISP named.
   ISPs marked `available` are not offered.
4. **Split.** The pool deviation is split across the batteries in proportion to their
   headroom, each capped by the power its stored energy sustains over the offered quarter
   hours, and the split is proven with `flexibility::pool::check_split`. When the batteries
   hold too little, flexpool offers the largest share that fits, in 64ths, in whole kilowatts
   rounded toward zero. A quarter hour whose share falls short of the band is left out, never
   offered short, and the finished offer is checked against the bands.
5. **Price.** The offered energy at `flex.price_eur_per_mwh`, rounded once to the cent.

The offer names its baseline as `dprognosis@1`: the pool's plan is the D-Prognosis the
settlement is measured against. When a person sends the offer, flexpool first sends that plan
as `flex-prognosis@1` for the whole day from ISP 1, so the operator has it before any order.
A plan already sent for the congestion point and day is not sent again; a changed one goes out
as the next `revision`.

```sh
curl -s localhost:8380/api/v1/flex/requests     # requests, and the offer drafted for each
curl -s localhost:8380/api/v1/flex/offers       # drafts and sent offers, with their split per battery
```

## A person sends the offer

An offer commits a price, so it is a person's decision, not an agent's:

```sh
curl -s -X POST localhost:8380/api/v1/flex/offers/<message-id>/send
```

flexpoold refuses to send an offer twice, after its request expired, or once a higher
revision replaced the request. A revision is the same operator's request for the same
congestion point and day: its draft replaces the old one, an offer already sent stays bound to
the revision it answered, and a revision that is not higher is refused. The offer leaves for the
[market of its grid operator](#one-market-per-grid-operator) as `flex-offer@1`, signed with
Standard Webhooks. It carries the
request's chain as `correlationid` and `causationid`, and the trace that started the
chain as `traceparent`.

## One market per grid operator

An offer names its price, so it goes to the grid operator who asked for it and to no one else.
Each operator's market is configured by its UFTP domain, with the secret that operator issued:

```toml
[flex]
markets        = "netz-nord.example=https://market.netz-nord.example/api/v1/events"
market_secrets = "netz-nord.example=whsec_…"
```

The offer and the D-Prognosis go to the market whose domain is the document's recipient — for fms,
`fmsd market` at `POST /api/v1/events` — signed with that market's secret. A document for an
operator without a market is refused with `409` before anything is recorded, naming the domain and
the keys to set; the offer stays a draft. *Flexibility* knows before anyone clicks: a draft for such
an operator shows those keys instead of *Send offer*, and every line under *Sent* names the market
it went to (`recipient` and `market_configured` on an offer, `audience` and `operator` on a
delivery). `check-config` refuses a market without a secret, a
secret without a market, two markets sharing one URL or one secret, and a domain that is not a
UFTP domain. Erasure confirmations have their own receivers (`erasure.webhooks`), and pages theirs
(`alarms.webhooks`): no receiver sees an event that is not for it.

## Delivered exactly as recorded

What leaves for a grid operator or an energy manager — the D-Prognosis, the offer, an erasure
confirmation — is recorded in the [journal](@/alarms.md#the-journal) before it leaves: its id, its
type, the SHA-256 of its exact bytes and the receivers, each named by a key derived from its URL
(never the URL: it may carry a credential). The bytes wait in `outbox/` beside the journal until
every receiver has them; each answer is a journal record too.

- **A restart loses nothing.** flexpoold queues every event the journal still owes, with the
  spooled bytes, and refuses to send bytes whose SHA-256 differs from the record.
- **Nothing is sent twice under one id.** An offer recorded as sent is refused after a restart
  (`409`); a D-Prognosis whose revision is recorded goes out as the next revision.
- **Nothing is dropped.** With 1,000 deliveries waiting, sending is refused (`503`) and the offer
  stays a draft.
- **A failure is loud.** After the last of eight retries (about 7.7 hours) the delivery is recorded
  as failed. *Flexibility* counts failures by its title and lists every delivery under
  *Sent*; *Send again* records the event as owed again and sends the same bytes:

```sh
curl -s localhost:8380/api/v1/flex/deliveries
curl -s -X POST localhost:8380/api/v1/flex/deliveries/resend -d '{"id": 7}' -H 'content-type: application/json'
```

The journal never holds the bytes: an erasure confirmation names a person, and the journal is never
rewritten. Once delivered, the spool file is gone. `flex.markets` and `erasure.webhooks` therefore
need `journal.path`; without it flexpoold does not start.

## Orders

An order must name an offer flexpool sent and one of its options. A second order with the
same `client_reference` and different content is refused. The order is **unscaled**, exactly
as on the wire: its power and price are the option's, and the activation factor is applied
once, at settlement.

## Settlements are recomputed, never trusted

Each `flex-settlement@1` is deduplicated on `source` + `id`; its `id` must be
`<market.message_id>/<client_reference>`, because one UFTP message settles several orders.
flexpool then settles the same order itself with `flexibility::settle` (UFTP 3.1 § 2.6),
against the prognosis it sent (the one the order names, or the highest revision sent before the
order) and its own measurements. It maps the result to the profile with
the operator's message id and penalty, and compares `settlement_digest`:

| Verdict | Meaning |
|---|---|
| `agreed` | Both sides computed the same document; the digests match |
| `disputed` | It names what differs first: the baseline method, the first ISP whose baseline, actual or ordered power differs, the first ISP whose delivered power or deficiency does not follow from the operator's own figures, or a money field |
| `unverifiable` | flexpool cannot recompute it (a quarter hour without complete measurements, a baseline other than its D-Prognosis, an order it never offered) and holds it, never accepts it on trust |

Delivered power carries the order's sign; deficiency is a non-negative magnitude. The
digest is SHA-256 over the RFC 8785 canonical JSON of the document without its
`settlement_digest`.

```sh
curl -s localhost:8380/api/v1/flex/settlements
```

## Try it in the sandbox

A scenario can play the grid operator. The demo has one:

```toml
[dso]
congestion_point = "ea1.2026-11.netz-nord.example:cp-hh-nord"
request_at       = "2025-10-01T16:00:00+02:00"
isps             = [69, 76]      # 17:00–19:00
min_kw           = -600          # 200 to 600 kW less consumption
max_kw           = -200
dispute_isp      = 72            # settle this quarter hour differently
```

At `request_at` the request arrives; once you send the offer, the operator orders it; an hour
after the last ordered quarter hour it settles from measured power. Its events are signed with
a secret that exists only in scenario mode and go through the same checks as a real
operator's. The sandbox does not steer the batteries to the offer (flexpool only reads
devices), so the settlement shows the whole offer as deficiency.

## Settings

| Key | Default | Meaning |
|---|---|---|
| `flex.domain` | — | Our UFTP domain, the sender of offers (empty: no offers) |
| `flex.price_eur_per_mwh` | `150` | Offer price per MWh of offered flexibility |
| `flex.min_activation_factor` | `1` | The smallest share the operator may order, 0 to 1 |
| `flex.markets` | — | Each operator's market, `domain=URL`, comma-separated; needs `journal.path` |
| `flex.market_secrets` | — | The secret each operator issued, `domain=whsec_…` |
| `events.inbound_secrets` | — | Secrets that may sign events sent to flexpool |

Requests, drafts and verdicts are held in memory, the newest 500 of each kind: a restart forgets
them. What was sent is in the journal.
