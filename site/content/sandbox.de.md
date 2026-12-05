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
start = "2025-10-01T07:00:00+02:00"   # optional: eine Stunde vor dem FCR-Gate
```

```sh
flexpool scenario check examples/scenarios/demo.toml   # alle Probleme auf einmal, mit Schlüssel
flexpool scenario run   examples/scenarios/demo.toml   # spielt bis zum Ende, druckt eine Zusammenfassung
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
20 Minuten nach dem IDA1-Gate (`ida1.publication`), und **FCR- und aFRR-Leistungsgrenzpreise** je
4-Stunden-Block für den Tag und die Wochen davor, jeweils erst ab der Veröffentlichung ihrer
Ergebnisse bekannt (`fcr.results` 08:30, `afrr.results` 09:30). Der Demo-Tag beginnt um 07:00, eine
Stunde vor dem FCR-Gate.

## Nichts aus der Zukunft

Marktdaten sind **bitemporal**: Jeder Preis kennt sein Intervall und den Zeitpunkt, ab dem er bekannt
war. Vor der Veröffentlichung antwortet die Preisabfrage mit
[`425 not-yet-known`](@/problems/not-yet-known.de.md) und nennt den Veröffentlichungszeitpunkt.

Ein synthetischer Markt erzeugt auch eine **Preishistorie**: `history_days` (Standard 28, höchstens
60) Tage vor dem nachgespielten Tag, jeder zu seiner eigenen Zeit veröffentlicht. Die
[Prognose](@/forecast.de.md) lernt daraus und wird daran zurückgetestet; nichts darin liegt nach der
Testuhr.

## Echte Daten

Die Marktzeiteinheit ist 15 Minuten ab Liefertag 2025-10-01, davor eine Stunde; der 2025-09-30
ergibt 24 Preise.

Eine Datendatei hat die Kopfzeile `start_utc,price_eur_mwh` und eine Zeile je Marktzeiteinheit, der
Beginn in RFC 3339 UTC. Lücken, Dubletten, versetzte Beginne und Preise außerhalb der harmonisierten Grenzen werden mit Zeilennummer abgelehnt —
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

`flexpool scenario check examples/scenarios/demo.toml --portfolio examples/portfolios/demo` prüft, dass jede Störung
eine Anlage des Portfolios nennt; sonst startet flexpoold nicht. Das Demo-Szenario enthält diese
drei Störungen.

Auch der aFRR-Sollwert des ÜNB kann ausbleiben. Der [Echtzeitkern](@/realtime.de.md) fährt die Reserve
der Gruppe dann nach 30 s auf 0:

```toml
[[tso_gap]]
group = "nord-rg1"                     # eine Regelreservegruppe des Portfolios
from  = "2025-10-02T20:10:00+02:00"
to    = "2025-10-02T20:10:45+02:00"
```

## Ein Netzbetreiber

Ein `[dso]`-Block lässt das Szenario einen Netzbetreiber spielen, der den Pool um Flexibilität
bittet, abruft, was Sie senden, und nach der Lieferung abrechnet; siehe
[Flexibilitätsmarkt](@/flexibility.de.md#in-der-sandbox-ausprobieren). `scenario check` prüft,
dass hinter seinem Engpasspunkt ein Speicher sitzt.

## Präqualifikation

Mit einer Regelreservegruppe im Portfolio probt die Sandbox den Betriebstest des ÜNB für FCR und
aFRR an den simulierten Batterien, Störungen eingeschlossen; siehe [Präqualifikation](@/pq.de.md).
Außerhalb der Sandbox wird ein Probelauf abgelehnt.

## Sicherheit

Die Sandbox-Routen gibt es nur mit gesetztem `sandbox.scenario`; jede Antwort trägt
`x-flexpool-sandbox: true`; außerhalb von Loopback nur mit ausdrücklichem `sandbox.allow_remote = true`.
