+++
title = "Erste Schritte"
description = "flexpoold in drei Minuten mit Docker starten, danach aus dem Quellcode."
+++

## Mit Docker (drei Minuten)

```sh
git clone https://github.com/hupe1980/flexpool && cd flexpool
docker compose up -d --wait
curl -s localhost:8380/healthz
# {"status":"ok","version":"0.7.0","service":"flexpoold"}
```

Der Dienst lauscht nur auf `127.0.0.1:8380`. Jede Antwort trägt eine `x-request-id`; jeder Fehler
ist ein [Problem-Dokument](@/problems/_index.de.md), dessen `type` auf die erklärende Seite verweist.

```sh
curl -si localhost:8380/gibt-es-nicht
# HTTP/1.1 404 Not Found
# content-type: application/problem+json
docker compose down
```

Der Demo-Stack spielt einen Markttag auf einer Testuhr nach — siehe [Sandbox und Szenarien](@/sandbox.de.md).

{{ <screenshot view="overview" alt="Lage: die offene Meldung, die Verbindung zu flexpoold, das Sandbox-Szenario, das nächste Gate mit Restzeit und Einspeisung, Bezug und gespeicherte Energie des Portfolios." dark={true} lang="de" /> }}

## Aus dem Quellcode

Mit Rust 1.100 und [`just`](https://just.systems):

```sh
just run                 # flexpoold auf 127.0.0.1:8380
just ci                  # das vollständige Gate
```

## Zwei Programme

| Programm | Was es tut |
|---|---|
| `flexpoold` | Der Daemon: `flexpoold` (oder `flexpoold serve`), `flexpoold check-config`, `flexpoold health` |
| `flexpool` | Werkzeuge ohne Daemon: `portfolio check`, `portfolio demo`, `scenario check`, `scenario run`, `alarms verify`, `alarms secret`, `token new`, `health` |

`just install` legt `flexpool` in den Pfad. Es liest nur Dateien und startet nie den Daemon.

## Konfiguration

Einstellungen kommen aus Voreinstellungen, einer optionalen TOML-Datei und `FLEXPOOL_*`-Umgebungsvariablen,
in dieser Reihenfolge. `check-config` zeigt jede Einstellung mit Wert und Herkunft und meldet alle
Probleme auf einmal:

```sh
flexpoold check-config --config flexpoold.example.toml
FLEXPOOL_LOG_LEVEL=debug flexpoold check-config
```

Die Schlüssel und Voreinstellungen stehen auf der [englischen Seite](@/getting-started.md#configuration).

Exit-Codes: `0` Erfolg · `1` nicht gesund · `2` Konfigurationsprobleme · `3` Adresse belegt.

Ein entfernter Schlüssel wird mit dem abgelehnt, der ihn ersetzt: Aus `events.webhooks` wurden
`flex.markets` (je Netzbetreiber) und `erasure.webhooks`.

## Betrieb

- **Logs** gehen auf stdout, als `text` oder `json`. `LOG_FORMAT` und `RUST_LOG` wirken wie überall
  im Stack; `FLEXPOOL_LOG_FORMAT` und `FLEXPOOL_LOG_LEVEL` gehen vor.
- **Traces** verlassen den Prozess über OTLP/HTTP nur, wenn `OTEL_EXPORTER_OTLP_ENDPOINT` gesetzt
  ist (die übrigen `OTEL_EXPORTER_OTLP_*`-Variablen stellen den Exporter ein). Nur zwei Spans gehen
  hinaus: eine Anfrage (Methode, Routenmuster, Status) und eine Webhook-Zustellung (Ereignistyp,
  Empfänger, Status) — nie eine URL, ein Geheimnis oder eine Person. Siehe
  [Ereignisse](@/events.de.md#tracing).
- **Proben und Metriken**: `/healthz`, `/livez` und `/readyz` sind auf dem API-Port für den
  Orchestrator offen; `/metrics` (Prometheus-Text) ist wie die API authentifiziert. `ops.listen`
  bedient die Proben und `/metrics` auf einer zweiten Adresse ohne Authentifizierung, für einen
  Scraper im privaten Netz.
- **Vor dem Echtbetrieb** listet *Buch › Handelskontrollen* jede Kontrolle, die noch nicht greift —
  kein Journal, keine Benachrichtigung, keine Tageseinkaufsgrenze — mit dem Schlüssel, der sie schließt
  ([Handelskontrollen](@/controls.de.md)).
