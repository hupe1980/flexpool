+++
title = "Eigenen Dienst bauen"
description = "Einen eigenen Dienst auf flexpool-service und flexpool-events bauen: dieselbe Konfiguration, Proben, Problemdokumente und Ereignisse."

[extra]
seo_title = "Eigenen Energie-Dienst in Rust bauen · flexpool"
+++

flexpools Daemons sind die Referenzimplementierung: Betreibe sie, wie sie sind, oder baue einen
eigenen Dienst auf den veröffentlichten Crates und bleibe austauschbar, indem du dieselben
Verträge sprichst. Zwei Crates lassen deinen Dienst in flexpool sitzen, als wäre er einer der
eigenen:

| Crate | Was es dir gibt |
|---|---|
| [`flexpool-service`](https://docs.rs/flexpool-service) | Die Daemon-Hülle: Konfiguration aus Vorgaben, einer TOML-Datei und `FLEXPOOL_*`-Variablen (Geheimnisse auch aus `FLEXPOOL_<NAME>_FILE`), jedes Problem auf einmal gemeldet; ein gehärteter HTTP-Server mit Grenzen, geordnetem Herunterfahren, Request-IDs und W3C Trace Context; Bearer-Tokens, vertrauenswürdige Netze und Proxy-Identität; Problemdokumente nach RFC 9457; Prometheus-Metriken; Logs und eine Positivliste von OpenTelemetry-Spans. |
| [`flexpool-events`](https://docs.rs/flexpool-events) | Die CloudEvents, die flexpool sendet: jeder Typ mit Schema-URI und Klassifizierung, der typisierte Alarm und (Feature `envelope`) das Bauen und Öffnen von Ereignissen, bei dem alles, worauf sich ein Empfänger verlässt, ein Pflichtargument ist. |

Auch die Fach-Crates (`flexpool-core`, `flexpool-forecast`, `flexpool-plan`, …) sind
veröffentlicht: Ein eigener Prognosedienst kann denselben Kalender, dieselben Bewertungen und
denselben Benchmark verwenden.

## Ein Dienst in sechzig Zeilen

Das Beispiel `heartbeat` ist ein vollständiger Dienst: flexpools Einstellungen und eine eigene,
eine Route, `/livez` und `/metrics`.

```sh
cargo run -p flexpool-service --example heartbeat
curl -s localhost:8399/api/v1/heartbeat      # {"caller":"local@127.0.0.1","name":"heartbeat"}
curl -s localhost:8399/nope                  # ein Problemdokument mit Request-ID
FLEXPOOL_HEARTBEAT_NAME=depot-1 cargo run -p flexpool-service --example heartbeat
```

In einem eigenen Projekt kopierst du [`examples/heartbeat.rs`](https://github.com/hupe1980/flexpool/blob/main/crates/flexpool-service/examples/heartbeat.rs) nach `src/main.rs`, mit diesen Abhängigkeiten:

```toml
[dependencies]
flexpool-service = "0.10"
axum       = { version = "0.8", features = ["json"] }
tokio      = { version = "1", features = ["macros", "rt-multi-thread"] }
serde_json = "1"
tracing    = "0.1"
```

Seine Teile, in der Reihenfolge, in der es sie nutzt:

1. **Einstellungen.** `config::SERVICE_SCHEMA` enthält flexpools eigene (`http.*`, `log.*`,
   `auth.*`, `docs.base_url`, `shutdown.grace_secs`). Füge deine als `Setting`s hinzu;
   `config::resolve` liest Vorgaben, die Datei aus `FLEXPOOL_CONFIG` und die Umgebung und gibt
   jedes Problem zurück, jeweils mit Schlüssel und Quelle. `service_problems` verweigert einen
   Listener jenseits von Loopback ohne Tokens oder vertrauenswürdige Netze.
2. **Logs und Spans.** `telemetry::init` loggt als Text oder JSON (`log.format`) und exportiert
   Spans per OTLP nur, wenn `OTEL_EXPORTER_OTLP_ENDPOINT` gesetzt ist.
3. **Der Router.** Schreibe axum-Handler; den Aufrufer liefert `Extension<Identity>`; eine
   Ablehnung ist `ClientError::new(ErrorCode::…, detail)` und wird zum Problemdokument.
4. **Härtung.** `http::harden` legt Größen- und Zeitgrenzen, Lastabwurf, Authentifizierung,
   Request-IDs, Trace-Kontext, Panic-Behandlung, Problemdokumente und Metriken um deinen Router.
5. **Betrieb.** `http::serve` lässt Verbindungen bei Strg-C oder SIGTERM innerhalb von
   `shutdown.grace_secs` auslaufen.

## flexpools Ereignisse senden und empfangen

```toml
[dependencies]
flexpool-events = { version = "0.10", features = ["envelope"] }
```

```rust
use flexpool_events::alarm::Alarm;
use flexpool_events::envelope;

// Im Webhook-Handler, nachdem die Standard-Webhooks-Signatur geprüft ist:
let alarm: Alarm = envelope::open_as(&body)?;
println!("{} P{}: {}", alarm.alarm, alarm.priority, alarm.title.de);
```

`open_as` verweigert ein Ereignis eines anderen Typs, ein anderes `dataschema` als das des Typs,
ein fehlendes `time`, `subject`, `partitionkey` oder `dataclassification`, eine Klassifizierung
unter der des Typs und Daten, die nicht zur geschlossenen Nutzlast passen. Jede Ablehnung nennt
das Attribut.

Um ein Ereignis eines flexpool-Typs zu senden, nimmt `Envelope::new` den Typ, die Nutzlast, das
Subjekt (zugleich der Partitionsschlüssel) und `Required`: `source`, `id`, `time`, die Kette
(`correlationid`, `causationid`) und den Akteur, die beiden letzten nur dann `None`, wenn die Uhr
den Lauf gestartet hat. Die Klassifizierung des Typs ist eine Untergrenze: `in_home()` hebt einen
Alarm über eine Einheit in einem Haushalt auf `confidential`, GDPR, `standard`, und nichts senkt
sie. Ein eigener Typ geht über `Envelope::declared` mit eigenem Schema und eigener Untergrenze.
[Ereignisse](@/events.de.md) listet jeden Typ mit seinem Schema.

## Austauschbar bleiben

- Sprich die Verträge, nicht die Crates: Empfänger wählen nach `dataschema`, nie nach deinem
  `type` oder deinem Namen, so kann ein eigener Dienst für flexpools einspringen.
- Halte `source` als URI deiner Installation und `id` darin eindeutig; Empfänger deduplizieren
  über das Paar.
- Signiere jeden Webhook mit einem `whsec_`-Geheimnis pro Empfänger (Standard Webhooks) und
  stelle jede zustandsändernde Route hinter Authentifizierung.
