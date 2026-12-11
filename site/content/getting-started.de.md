+++
title = "Erste Schritte"
description = "flexpoold und den Leitstand in drei Minuten mit Docker starten oder aus dem Quellcode bauen."

[extra]
seo_title = "Virtuelles Kraftwerk lokal starten · flexpool"
+++

## Mit Docker (drei Minuten)

```sh
git clone https://github.com/hupe1980/flexpool && cd flexpool
just demo                 # docker compose -f deploy/compose.yaml up -d --build --wait
curl -s localhost:8380/healthz
# {"status":"ok","version":"0.11.0","service":"flexpoold"}
```

Der Stack startet beide Dienste: `flexpoold` auf `127.0.0.1:8380` und den Echtzeitkern `flexrtd`
als Gruppe aus drei auf `127.0.0.1:8390`–`8392` ([Regelleistung in Echtzeit](@/realtime.de.md)), nur auf Loopback.
Jede Antwort trägt eine `x-request-id`; jeder Fehler
ist ein [Problem-Dokument](@/problems/_index.de.md), dessen `type` auf die erklärende Seite verweist.

```sh
curl -si localhost:8380/gibt-es-nicht
# HTTP/1.1 404 Not Found
# content-type: application/problem+json
just demo-down            # docker compose -f deploy/compose.yaml down; -v vergisst auch die Schlüssel der Leitung
```

Der Demo-Stack spielt einen Markttag auf einer Testuhr nach — siehe [Sandbox und Szenarien](@/sandbox.de.md).

{{ <screenshot view="overview" alt="Lage: die offene Meldung, die Verbindung zu flexpoold, das Sandbox-Szenario, das nächste Gate mit Restzeit und Einspeisung, Bezug und gespeicherte Energie des Portfolios." dark={true} lang="de" /> }}

## Container-Images

Jedes Release veröffentlicht ein Image je Daemon für x86-64 und ARM: `ghcr.io/hupe1980/flexpoold` mit
dem Leitstand und `ghcr.io/hupe1980/flexrtd`. Sie enthalten keine Shell, laufen ohne Root-Rechte und
bringen eine SBOM und den Herkunftsnachweis des Builds mit. Demo-Tag und Leitstand, ohne etwas zu bauen:

```sh
docker run --rm -p 127.0.0.1:8380:8380 \
  -e FLEXPOOL_SANDBOX_SCENARIO=/usr/share/flexpool/scenarios/demo.toml \
  -e FLEXPOOL_PORTFOLIO_DIR=/usr/share/flexpool/portfolios/demo \
  -e FLEXPOOL_SANDBOX_ALLOW_REMOTE=true \
  -e FLEXPOOL_AUTH_TRUSTED_NETWORKS=172.16.0.0/12,192.168.0.0/16 \
  ghcr.io/hupe1980/flexpoold:latest
```

Im Container lauscht der Daemon auf allen Schnittstellen und verlangt deshalb vertraute Netze oder
API-Tokens. Der Befehl vertraut Dockers eigenen Netzen und veröffentlicht den Port nur auf Loopback.

## Aus dem Quellcode

Mit Rust 1.100 und [`just`](https://just.systems):

```sh
just dev                 # flexpoold auf 127.0.0.1:8380
just ci                  # das vollständige Gate
```

## Programme

| Programm | Was es tut |
|---|---|
| `flexpoold` | Der Daemon: `flexpoold` (oder `flexpoold serve`), `flexpoold check-config`, `flexpoold health` |
| `flexrtd` | Der Echtzeitkern ([Regelleistung in Echtzeit](@/realtime.de.md)): `flexrtd` (oder `flexrtd serve`), `flexrtd check-config`, `flexrtd keygen`, `flexrtd pair`, `flexrtd health` |
| `flexpool` | Werkzeuge ohne Daemon: `portfolio check`, `portfolio summary`, `portfolio demo`, `scenario check`, `scenario run`, `prices url`, `prices import` ([echte Preise](@/sandbox.de.md#echte-daten)), `forecast day`, `forecast board` ([auf echten Preisen](@/forecast.de.md#auf-echten-preisen)), `backtest` ([was jede Auktion verdient hat](@/book.de.md#erwartet-und-verdient)), `alarms verify`, `alarms secret`, `token new`, `health` |

`just install` legt `flexpool` in den Pfad. Es liest nur Dateien und startet nie einen Daemon.

## Konfiguration

Einstellungen kommen aus Voreinstellungen, einer optionalen TOML-Datei und `FLEXPOOL_*`-Umgebungsvariablen,
in dieser Reihenfolge. `check-config` zeigt jede Einstellung mit Wert und Herkunft und meldet alle
Probleme auf einmal:

```sh
flexpoold check-config --config flexpoold.example.toml
FLEXPOOL_LOG_LEVEL=debug flexpoold check-config
```

Jedes Geheimnis kann auch aus einer Datei kommen: `FLEXPOOL_<NAME>_FILE`, z. B.
`FLEXPOOL_AUTH_TOKEN_HASHES_FILE=/run/secrets/tokens`, ohne abschließenden Zeilenumbruch. Beide
Formen zugleich werden abgelehnt; `check-config` nennt die Herkunft, nie den Wert.

Die Schlüssel und Voreinstellungen stehen auf der [englischen Seite](@/getting-started.md#configuration).

Exit-Codes: `0` Erfolg · `1` nicht gesund · `2` Konfigurationsprobleme · `3` Adresse belegt.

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
