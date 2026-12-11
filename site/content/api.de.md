+++
title = "API"
description = "Die REST-API von flexpoold nach Themen: Portfolio, Telemetrie, Prognose, Plan, Buch, Flexibilität und Ereignisse, beschrieben in OpenAPI 3.1."

[extra]
seo_title = "REST-API-Referenz · flexpool"
+++

Die maschinenlesbare Beschreibung liefert jeder Dienst unter `/api/v1/openapi.json` (OpenAPI 3.1);
im Repository liegt sie als `schemas/openapi/flexpoold.json`.

| Methode | Pfad | Antwort |
|---|---|---|
| `GET` | `/healthz` | `{"status":"ok","version":"…","service":"flexpoold"}` |
| `GET` | `/api/v1/openapi.json` | Das OpenAPI-3.1-Dokument |

## Sandbox (nur im Szenariomodus)

| Methode | Pfad | Antwort |
|---|---|---|
| `GET` | `/api/v1/sandbox/clock` | Die Testuhr |
| `POST` | `/api/v1/sandbox/clock/advance` | `{"to":"next-gate"}` oder ein RFC-3339-Zeitpunkt |
| `GET` | `/api/v1/market/day-ahead/prices?day=` | Day-Ahead-Preise zum Stand der Testuhr — oder [`425 not-yet-known`](@/problems/not-yet-known.de.md) |

Siehe [Sandbox und Szenarien](@/sandbox.de.md).

## Portfolio

Vorhanden, wenn `portfolio.dir` gesetzt ist — siehe [Portfolio](@/portfolio.de.md). Gegenstellen
außerhalb von `auth.trusted_networks` brauchen ein Bearer-Token, sonst
[`401 unauthorized`](@/problems/unauthorized.de.md).

| Methode | Pfad | Antwort |
|---|---|---|
| `GET` | `/api/v1/portfolio` | Pools mit Anlagenzahl, Arten, MW und MWh, Reservegruppen; Summen |
| `GET` | `/api/v1/assets?pool=&kind=&q=&after=&limit=` | Eine Seite Anlagen (`limit` ≤ 500, `q` ≤ 64 Zeichen, trifft ID, MaLo, SR-ID oder TR-ID) und der Cursor `next` |
| `GET` | `/api/v1/assets/{id}` | Eine Anlage mit technischer Einheit, Reservegruppe, Pool, Eigentümer und Anteilen |

Ohne Portfolio antworten sie mit [`404 not-found`](@/problems/not-found.de.md) und sagen, warum.

## Telemetrie

Vorhanden mit Portfolio — siehe [Telemetrie](@/telemetry.de.md#api). Im Szenariomodus gilt jede
Antwort zur Testuhr.

| Methode | Pfad | Antwort |
|---|---|---|
| `GET` | `/api/v1/telemetry` | Einspeisung, Bezug, Saldo, gespeicherte Energie und Anlagen nach Qualität, je Pool und gesamt |
| `GET` | `/api/v1/assets/{id}/telemetry?day=` | Letzte Werte, die Viertelstunden des Tages bis jetzt, die letzten 15 Minuten |
| `GET` | `/api/v1/connections` | Verbindungen mit Zustand, letztem Wert, Zählern und letzten Meldungen |

Anlagenzeilen tragen ihre aktuelle `quality`, und `/api/v1/assets?quality=` filtert danach.

## Meldungen

Vorhanden mit Portfolio — siehe [Meldungen](@/alarms.de.md#api): Meldungen, Quittieren,
Zurückstellen, Übergabe, Notizen, das Journal und Paging-Zustellungen. Handlungen nehmen nur JSON an.

## Prognose

Siehe [Prognose](@/forecast.de.md).

| Methode | Pfad | Antwort |
|---|---|---|
| `GET` | `/api/v1/forecasts/day-ahead?day=&model=` | Die Quantilprognose eines Tages (Standard `ensemble`), mit `issued_at`, `gate` und `late` |
| `POST` | `/api/v1/forecasts/day-ahead` | Die Prognose des eigenen Modells einreichen; die Erstellungszeit ist die des Servers |
| `GET` | `/api/v1/forecasts/day-ahead/board?days=` | Alle Modelle, bewertet an den letzten 1–28 Tagen mit bekannten Preisen, mit Intervallen, Tests gegen die Referenz und der besten Gruppe |

## Plan

Siehe [Plan](@/plan.de.md). Nur auf Papier.

| Methode | Pfad | Antwort |
|---|---|---|
| `GET` | `/api/v1/plan/day-ahead?day=&model=&risk=` | Je Batteriepool: Fahrplan, Ladezustand, Wasserwerte, Gebote mit Schutzlimit, Erlös über die Szenarien; `committed` ab dem Gate; `result` je Pool nach der Veröffentlichung |
| `GET` | `/api/v1/plan/day-ahead/backtest?model=&risk=` | Die letzten 14 Tage mit Preisen, jeder zu seinem Gate geplant: Papier, perfekte Voraussicht, Anteil je Pool |
| `GET` | `/api/v1/plan/intraday/backtest?day=&model=&risk=` | Je [Intraday-Auktion](@/book.de.md#erwartet-und-verdient) die letzten 14 Tage auf Papier: erwartet und verdient |
| `GET` | `/api/v1/plan/day-ahead/why?pool=&start=` | Die Fakten und bindenden Grenzen hinter einer Einheit ([Erklärungen](@/explanations.de.md)) |
| `GET` | `/api/v1/plan/day-ahead/what-if?pool=&change=[&start=]` | Der Pool mit einer geänderten Einstellung neu gelöst; ohne `start` ist `at` die größte Änderung ([Erklärungen](@/explanations.de.md)) |

## Buch

Siehe [Buch](@/book.de.md): Vorhandelsprüfungen, die Day-Ahead-, Regelleistungs- und Intraday-Freigaben,
Nachrechnen, Kill-Switch, Positionen, der Fahrplan als CSV, die Nominierung und die
Handelskontrollen unter `/api/v1/book/…`. Handlungen nehmen nur JSON an.

## Präqualifikation und Echtzeit

Siehe [Präqualifikation](@/pq.de.md#api) (`/api/v1/pq/…`) und
[Regelleistung in Echtzeit](@/realtime.de.md#api) (`/api/v1/rt/…`).

## Ereignisse und Flexibilitätsmarkt

Siehe [Ereignisse](@/events.de.md) und [Flexibilitätsmarkt](@/flexibility.de.md).

| Methode | Pfad | Was |
|---|---|---|
| `POST` | `/api/v1/events` | Signierte CloudEvents, einzeln oder als Stapel: Flexibilitätsanfragen, Bestellungen, Abrechnungen, Löschungen |
| `GET` | `/api/v1/flex/requests` | Eingegangene Anfragen und der Entwurf zu jeder |
| `GET` | `/api/v1/flex/offers` | Entwürfe und versendete Angebote, mit Aufteilung je Speicher |
| `POST` | `/api/v1/flex/offers/{id}/send` | Einen Entwurf versenden (Entscheidung eines Menschen) |
| `GET` | `/api/v1/flex/orders` | Eingegangene Bestellungen |
| `GET` | `/api/v1/flex/settlements` | Abrechnungen und das Ergebnis zu jeder |
| `GET` | `/api/v1/flex/deliveries` | Was der Markt versandt hat, je Empfänger: wartend, zugestellt oder fehlgeschlagen — nach einem Neustart aus dem Journal |
| `POST` | `/api/v1/flex/deliveries/resend` | Eine fehlgeschlagene Zustellung erneut senden, gleiche ID und Bytes (Entscheidung eines Menschen) |
| `GET` | `/api/v1/erasures` | Löschungen und ihr Stand ([Datenschutz](@/privacy.de.md)) |

## MCP

`POST /mcp` stellt die lesenden Operationen mit `x-mcp` als Werkzeuge des Model Context Protocol
bereit. Siehe [Agenten und MCP](@/agents.de.md).

## Fehler

Jeder Fehler ist `application/problem+json` (RFC 9457) mit stabilem `code` und der Request-ID. Die
`request_id` steht auch im Header `x-request-id` und in den Logs des Dienstes. Interne Details werden
nie zurückgegeben. [Alle Codes →](@/problems/_index.de.md)

## Grenzen

| Grenze | Voreinstellung | Antwort bei Überschreitung |
|---|---|---|
| Request-Body | 1 MiB | 413 [`payload-too-large`](@/problems/payload-too-large.de.md) |
| Request-Dauer | 30 s | 408 [`timeout`](@/problems/timeout.de.md) |
| Gleichzeitige Requests | 256 | 503 [`overloaded`](@/problems/overloaded.de.md) |
| Request-Header | 16 KiB, gelesen in 10 s | Verbindung wird geschlossen |
