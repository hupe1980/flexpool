+++
title = "Sandbox und Szenarien"
description = "Einen Markttag auf einer Testuhr nachspielen: eine Szenariodatei für Demo, Tests und Fehlerberichte."
+++

Ein **Szenario** beschreibt einen Markttag zum Nachspielen. Dieselbe Datei startet die Demo, treibt
einen Test und kann einem Fehlerbericht beiliegen.

```toml
name = "demo"
day  = "2025-10-02"

[market]
source = "synthetic"   # deterministisch für den Seed
seed   = 7

[clock]
start = "2025-10-01T10:00:00+02:00"   # optional: zwei Stunden vor dem Day-Ahead-Gate
```

```sh
flexpool scenario check scenarios/demo.toml   # alle Probleme auf einmal, mit Schlüssel
flexpool scenario run   scenarios/demo.toml   # spielt bis zum Ende, druckt eine Zusammenfassung
```

## Die Testuhr

Im Szenariomodus läuft `flexpoold` auf einer **Testuhr**, die nur vorwärts geht. Statt einen echten
Tag zu warten, springt man zum nächsten Gate:

```sh
curl -s -XPOST localhost:8380/api/v1/sandbox/clock/advance \
     -H 'content-type: application/json' -d '{"to":"next-gate"}'
```

Die Gates stammen aus den Regelpaketen, die am nachgespielten Liefertag gelten. Der synthetische
Markt erzeugt auch **IDA1-Preise** (Day-Ahead-Preis plus korreliertes Rauschen), veröffentlicht
20 Minuten nach dem IDA1-Gate (`ida1.publication`).

## Nichts aus der Zukunft

Marktdaten sind **bitemporal**: Jeder Preis kennt sein Intervall und den Zeitpunkt, ab dem er bekannt
war. Vor der Veröffentlichung antwortet die Preisabfrage mit
[`425 not-yet-known`](@/problems/not-yet-known.de.md) und nennt den Veröffentlichungszeitpunkt.

Ein synthetischer Markt erzeugt auch eine **Preishistorie**: `history_days` (Standard 28, höchstens
60) Tage vor dem nachgespielten Tag, jeder zu seiner eigenen Zeit veröffentlicht. Die
[Prognose](@/forecast.de.md) lernt daraus und wird daran zurückgetestet; nichts darin liegt nach der
Testuhr.

## Echte Daten

Eine Datendatei hat die Kopfzeile `start_utc,price_eur_mwh` und eine Zeile je Marktzeiteinheit.
Lücken, Dubletten und Preise außerhalb der harmonisierten Grenzen werden mit Zeilennummer abgelehnt —
nichts wird interpoliert. Dateien liegen im Verzeichnis des Szenarios und sind höchstens 16 MiB groß.

## Störungen

Mit Portfolio meldet jede Anlage [simulierte Telemetrie](@/telemetry.de.md#in-der-sandbox). Ein
Szenario kann Anlagen gezielt stören, um zu sehen, wie der Desk es sagt:

```toml
[[fault]]
asset = "home-nord-00008-ev"
kind  = "offline"                      # im Zeitfenster gar kein Wert
from  = "2025-10-01T11:30:00+02:00"
to    = "2025-10-01T13:30:00+02:00"

[[fault]]
asset = "pv-sued-1"
kind  = "stuck"                        # Wert und Zeit frieren ein: nach einer Minute veraltet
from  = "2025-10-01T12:05:00+02:00"
to    = "2025-10-01T15:00:00+02:00"

[[fault]]
asset = "bess-kiel-1"
kind  = "tripped"                      # erreichbar und meldend, aber 0 kW: eine Lieferlücke
from  = "2025-10-02T18:45:00+02:00"
to    = "2025-10-02T19:30:00+02:00"
```

Sind Gebote freigegeben und ausgeführt, folgen die Sandbox-Batterien dem gehandelten Fahrplan — siehe
[Lieferung](@/delivery.de.md).

`flexpool scenario check scenarios/demo.toml --portfolio portfolio/demo` prüft, dass jede Störung
eine Anlage des Portfolios nennt; sonst startet flexpoold nicht. Das Demo-Szenario enthält diese
beiden Störungen.

## Ein Netzbetreiber

Ein `[dso]`-Block lässt das Szenario einen Netzbetreiber spielen, der den Pool um Flexibilität
bittet, abruft, was Sie senden, und nach der Lieferung abrechnet; siehe
[Flexibilitätsmarkt](@/flexibility.de.md#in-der-sandbox-ausprobieren). `scenario check` prüft,
dass hinter seinem Engpasspunkt ein Speicher sitzt.

## Sicherheit

Die Sandbox-Routen gibt es nur mit gesetztem `sandbox.scenario`; jede Antwort trägt
`x-flexpool-sandbox: true`; außerhalb von Loopback nur mit ausdrücklichem `sandbox.allow_remote = true`.
