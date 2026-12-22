+++
title = "Ereignisse"
description = "Jedes CloudEvent, das flexpool sendet und empfängt: Schemas, Einstufung, signierte Webhooks, Deduplizierung und Trace-Kontext."

[extra]
seo_title = "CloudEvents und signierte Webhooks · flexpool"
+++

flexpool spricht mit anderen Systemen über CloudEvents 1.0 im Structured Mode
(`application/cloudevents+json`), zugestellt als Standard Webhooks. Es folgt den
[Konventionen des Open Utility Stack](https://hupe1980.github.io/open-utility-stack/docs/conventions/),
sodass jedes System, das ihnen folgt, die Gegenseite übernehmen kann.

Empfänger in Rust nehmen den Katalog, den typisierten Alarm und den Umschlag aus
[`flexpool-events`](https://docs.rs/flexpool-events): `envelope::open_as::<Alarm>(&body)` öffnet einen
zugestellten Alarm oder nennt, was daran falsch ist ([Eigenen Dienst bauen](@/custom-service.de.md)).

## Was flexpool sendet

Jeder Typ ist einmal deklariert, mit Schema und Einstufung, und jeder Umschlag wird aus
dieser Deklaration gebaut: Ein nicht deklarierter Typ kann flexpool nicht verlassen.

| Typ | `dataschema` | `dataclassification` | `subject` |
|---|---|---|---|
| `de.flexpool.alarm.raised` | [`…/events/v1/de.flexpool.alarm.raised.json`](https://hupe1980.github.io/flexpool/schemas/events/v1/de.flexpool.alarm.raised.json) | `internal`; zu einer Einheit in einem Haushalt `confidential`, GDPR, `standard` | die Meldungs-ID |
| `de.flexpool.alarm.cleared` | [`…/events/v1/de.flexpool.alarm.cleared.json`](https://hupe1980.github.io/flexpool/schemas/events/v1/de.flexpool.alarm.cleared.json) | wie oben | die Meldungs-ID |
| `de.flexpool.flex.prognosis.sent` | `urn:open-utility-stack:flex-prognosis:1` | `confidential` | der Engpasspunkt |
| `de.flexpool.flex.offer.sent` | `urn:open-utility-stack:flex-offer:1` | `confidential` (Preise) | der Engpasspunkt |
| `de.flexpool.erasure.confirmed` | `urn:open-utility-stack:erasure:1:confirmation` | `confidential`, GDPR, `standard` | die Referenz der gelöschten Person |

flexpools eigene Schemas sind geschlossene JSON-Schemas (`additionalProperties: false`)
mit der Hauptversion im Pfad: Eine additive Änderung behält die URI, eine brechende bekommt
eine neue.

Jedes Ereignis trägt:

- **`source`**: eine URI, die die Installation benennt (`events.source`, etwa
  `https://estate.example/tenants/swm/flexpool`), sodass `source` + `id` eindeutig ist.
- **`partitionkey`**: gleich `subject`. Ereignisse mit gleichem Schlüssel sind geordnet.
- **`time`**: RFC 3339 in UTC, endend auf `Z`.
- **`correlationid` und `causationid`**: an jedem Ereignis, das ein anderes ausgelöst hat.
- **`authtype` und `authid`**: wer es ausgelöst hat: `service_account` und die `source` des
  anfragenden Netzbetreibers bei einem Angebot oder einer Löschbestätigung; bei einer Prognose, die
  eine Person gesendet hat, `api_key` und der Fingerabdruck des Tokens (`token:1a2b3c4d`) oder
  `user` und ein Pseudonym (`user:` und 16 Hex-Ziffern des SHA-256 der Identität) für einen
  Proxy-Benutzer. Ein Name, eine E-Mail-Adresse oder ein Geheimnis verlässt die Installation nie;
  das Angebot hält die Identität (`sent_by`), sodass sich das Pseudonym auflösen lässt. Ein Alarm, den die
  Alarmlogik auslöst, trägt keines von beiden.
- **`traceparent`**: die W3C-Spur, mit der die Kette begann. Sie wird nie je Hop
  umgeschrieben; jede HTTP-Zustellung sendet ihren eigenen Span dieser Spur im
  `traceparent`-Header.

Markt-Ereignisse (Prognosen, Angebote, Löschbestätigungen) hält das Journal fest, bevor sie
hinausgehen; sie erreichen jeden Empfänger Byte für Byte wie festgehalten, auch über Neustarts. Nach
einem Absturz kann ein Empfänger eines doppelt erhalten und dedupliziert nach `source` + `id`
([Flexibilitätsmarkt](@/flexibility.de.md#zugestellt-wie-festgehalten)). Meldungs-Pages sind
best effort.

## Was flexpool empfängt

`POST /api/v1/events` nimmt ein Ereignis im Structured Mode oder ein JSON-Array davon:

| `dataschema` | Was flexpool tut |
|---|---|
| `urn:open-utility-stack:flex-request:1` | entwirft ein Angebot ([Flexibilitätsmarkt](@/flexibility.de.md)) |
| `urn:open-utility-stack:flex-order:1` | verbucht die Bestellung gegen das bestellte Angebot |
| `urn:open-utility-stack:flex-settlement:1` | rechnet sie nach und hält das Ergebnis fest |
| `urn:open-utility-stack:erasure:1` | handelt danach ([Datenschutz](@/privacy.de.md)) |
| `urn:open-utility-stack:fahrplan-acceptance:1` | hält die Antwort des ÜNB auf einen Fahrplan fest ([Buch](@/book.de.md#was-aus-dem-fahrplan-wurde)) |

Die Regeln, in der Reihenfolge, in der flexpool sie anwendet:

1. **Signiert.** Der Body muss eine gültige Standard-Webhooks-Signatur durch eines der
   `events.inbound_secrets` tragen, höchstens fünf Minuten alt, und die Anfrage besteht die
   Authentifizierung des Daemons. Fehlt eines davon, lautet die Antwort `401`. Im
   Szenariomodus signiert der [Netzbetreiber der Sandbox](@/flexibility.de.md#in-der-sandbox-ausprobieren)
   mit einem eigenen Geheimnis, das nur für diesen Lauf existiert.
2. **Nach Vertrag, nicht nach Absender.** Ein Ereignis wird allein über sein `dataschema`
   ausgewählt, exakt verglichen, Fragment eingeschlossen. Sein `type` und sein Absender
   spielen keine Rolle.
3. **Eingestuft.** Ein Ereignis ohne `dataclassification` oder mit einem Wert, den flexpool
   nicht kennt, wird abgelehnt. Ebenso `dataregulation` ohne `datacategory`.
4. **Einmal.** Ereignisse werden über `source` + `id` dedupliziert. Eine Wiederholung wird
   mit `duplicate` beantwortet und ändert nichts; eine AS4-Quittung nach einer fachlichen Antwort
   mit `unchanged`.

Die Antwort sagt je Ereignis, was geschah (`accepted`, `duplicate`, `unchanged` oder `refused`, mit Grund).
Werden alle Ereignisse abgelehnt, lautet sie `400`, damit ein Absender einen schlechten Stapel
von einem guten unterscheiden kann.

```sh
curl -s localhost:8380/api/v1/events \
  -H 'content-type: application/cloudevents+json' \
  -H "webhook-id: $ID" -H "webhook-timestamp: $TS" -H "webhook-signature: $SIG" \
  --data @request.json
```

## Tracing

Jede HTTP-Anfrage behält das `traceparent` ihres Aufrufers oder beginnt eine Spur, und ihr
Log-Span nennt die Trace-ID. Jedes eingehende Ereignis wird in einem Span verarbeitet, der
nach den OpenTelemetry-Konventionen für Messaging und CloudEvents benannt ist
(`cloudevents.event_id`, `cloudevents.event_source`, `cloudevents.event_type`,
`cloudevents.event_subject`); das eigene `traceparent` des Ereignisses steht dort als Link.

### Export über OTLP

Ist `OTEL_EXPORTER_OTLP_ENDPOINT` gesetzt, exportiert flexpoold Spans über OTLP/HTTP (Protobuf) als
`service.name=flexpoold`; die übrigen `OTEL_EXPORTER_OTLP_*`-Variablen (Header, Timeout, der
Traces-Endpunkt) stellen den Exporter ein. Ohne sie gibt es keinen Exporter. Zwei Spans gehen
hinaus, und nur diese, mit Feldern, die dort gewählt werden, wo sie entstehen:

| Span | Felder |
|---|---|
| `request` | Methode, Routenmuster (`/api/v1/flex/offers/{id}/send`, nie der Pfad), Status |
| `delivery` | Ereignistyp, der Schlüssel des Empfängers (nie seine URL), Status, Versuch |

Elternteil ist jeweils die Spur, die flexpool ohnehin trägt: Anfrage-Span, die CloudEvents, zu denen
sie führt, und die Webhook-Zustellung teilen eine Trace-ID; das `traceparent` einer Zustellung nennt
ihren eigenen Span, sodass die Arbeit des Empfängers darunter hängt. Spans warten in einer begrenzten
Batch-Warteschlange: Ein langsamer Collector verliert Spans, verzögert aber nie eine Anfrage. Ein
unverschlüsselter `http://`-Endpunkt außerhalb dieses Hosts wird beim Start als Warnung geloggt.
