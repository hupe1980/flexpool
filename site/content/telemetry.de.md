+++
title = "Telemetrie"
description = "Was jede Anlage gerade tut, simuliert oder von SunSpec- und IEC-60870-5-104-Geräten gelesen: nur lesend, mit Qualität an jedem Wert."

[extra]
seo_title = "Speicher-Telemetrie über SunSpec und IEC 104 · flexpool"
+++

flexpool kennt von jeder Anlage die **Leistung** (kW; Einspeisung und Entladung positiv, Bezug und
Ladung negativ) und bei Speichern den **Ladezustand** (%). Jeder Wert trägt eine Qualität, und jede
Summe sagt, wie viele Anlagen sie enthält.

## Qualität

| Qualität | Bedeutung | In Summen |
|---|---|---|
| aktuell | frisch und plausibel | ja |
| veraltet | älter als 3 × Abfrageintervall (mindestens 10 s; 60 s in der Sandbox) oder vom Gerät als fraglich markiert | nein |
| unplausibel | Leistung über 1,1 × Nennleistung, Ladezustand außerhalb 0–100 % oder vom Gerät als ungültig markiert | nein |
| ohne Daten | keine Verbindung oder noch kein Wert | nein |

Werte veralten von selbst: Niemand muss sie neu schreiben, damit der Desk ihnen nicht mehr traut.
Der Desk zeigt Qualität als Wort und Symbol, nie nur als Farbe.

## In der Sandbox

Im Szenariomodus meldet jede Anlage des Portfolios simulierte Werte auf der Testuhr — PV folgt der
Sonne und gemeinsamen Wolken, Speicher laden mittags und entladen abends, Wärmepumpen und Wallboxen
beziehen Leistung. Die Werte sind eine reine Funktion von Anlage, Seed des Szenarios und Zeit: Ein
zweimal nachgespielter Tag liefert dieselbe Telemetrie, und nichts nach der Testuhr wird je gezeigt.
Szenariodateien können Anlagen stören — siehe [Sandbox und Szenarien](@/sandbox.de.md#storungen).

## Echte Geräte

Geräte stehen in `edge.toml` neben `portfolio.toml`. `flexpool portfolio check` prüft sie mit dem
Portfolio und nennt jeden Fehler mit Zeile; eine fehlerhafte Datei hält den Daemon an.

```toml
[[sunspec]]                     # SunSpec über Modbus TCP: Leistung (Modell 101–103 oder 701), Ladezustand (802, 124 oder 713)
id = "bess-hamburg-1-inverter"
asset = "bess-hamburg-1"
host = "10.20.0.11"
port = 502
unit = 1
poll_secs = 5

[[iec104]]                      # ein Parkregler über IEC 60870-5-104
id = "park-nord-rtu"
host = "10.30.0.5"
port = 2404
common_address = 1
poll_secs = 60                  # Intervall der Generalabfrage
points = [
  { ioa = 3001, asset = "pv-nord-1", quantity = "power", scale = 1000.0 },   # MW → kW
]
```

Ein vollständiges Beispiel liegt in `examples/portfolios/edge/`. flexpoold liest Geräte nur ohne Szenario; in
der Sandbox steht der Simulator für jedes Gerät.

- **Nur lesend.** SunSpec-Geräte werden nur gelesen (Modbus-Funktionscode 3); IEC-104-Stationen
  erhalten nur Start der Datenübertragung, Verbindungstests und Generalabfragen. Es gibt keinen
  Codepfad, der ein Register schreibt oder einen Befehl sendet.
- **Höflich beim Wiederverbinden.** Nach einem Fehler wartet jede Verbindung 1 s, dann 2, 4 … bis
  60 s, mit Zufallsanteil — ein gestörtes Gateway wird nie bestürmt, ein Gerät bremst kein anderes.
- **Begrenzt.** Je Anlage hält der Daemon die letzten Werte, 15 Minuten jüngste Werte und zwei Tage
  Viertelstundenmittel; Werte für nicht deklarierte IEC-104-Adressen werden gezählt und verworfen.
  Nach einem Neustart ist der Verlauf weg.
- **Ehrliche Zeit.** IEC-104-Zeitstempel kennen keine Zeitzone; maßgeblich ist der Empfangszeitpunkt.

Die Desk-Ansicht *Integrationen* (<kbd>g</kbd> <kbd>i</kbd>) zeigt jede Verbindung: Zustand und seit
wann, Alter des letzten Werts, Zähler und die letzten zehn Meldungen.

## API

| Methode | Pfad | Antwort |
|---|---|---|
| `GET` | `/api/v1/telemetry` | Je Pool und gesamt: Einspeisung, Bezug, Saldo, gespeicherte Energie, Anlagen nach Qualität |
| `GET` | `/api/v1/assets/{id}/telemetry?day=` | Letzte Werte mit Qualität und Alter, die Viertelstunden des Tages bis jetzt, die letzten 15 Minuten |
| `GET` | `/api/v1/connections` | Jede Verbindung mit Zustand, letztem Wert, Zählern und letzten Meldungen |
| `GET` | `/api/v1/assets?quality=offline` | Die Anlagenliste nach aktueller Qualität gefiltert |

Entfernte Clients brauchen ein Token wie beim [Portfolio](@/portfolio.de.md#wer-es-lesen-darf):
Lastgänge von Haushalten sind personenbezogene Daten.
