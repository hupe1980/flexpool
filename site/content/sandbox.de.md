+++
title = "Sandbox und Szenarien"
description = "Einen Markttag auf einer Testuhr nachspielen, synthetisch oder mit echten ENTSO-E-Preisen: eine Datei für Demo, Tests und Fehlerberichte."

[extra]
seo_title = "Einen Strommarkttag nachspielen · flexpool"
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
Markt erzeugt auch **Preise der Intraday-Auktionen** (IDA1, IDA2 und IDA3, jede von der davor
ausgehend), veröffentlicht 20 Minuten nach ihrem Gate, und **FCR- und aFRR-Leistungsgrenzpreise** je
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

Spiele einen echten Tag von der [ENTSO-E Transparency Platform](https://transparency.entsoe.eu) ab.
flexpool hält kein Token der Plattform und schickt keine Anfrage: Es druckt die Anfrage, du schickst
sie mit deinem Token im Header, und das Dokument, das zurückkommt, ist die Datendatei des Szenarios.

```sh
flexpool prices url 2025-10-02              # die A44-Anfrage für DE-LU und die curl-Zeile dazu
curl -sS -H "SECURITY_TOKEN: $ENTSOE_TOKEN" '…' -o 2025-10-02.xml
flexpool prices import 2025-10-02.xml --day 2025-10-02 -o 2025-10-02.csv
# ✓ 96 prices of 2025-10-02 (SDAC, 15 minutes), … → 2025-10-02.csv
```

```toml
[market]
source  = "file"
file    = "2025-10-02.xml"   # das Dokument wie heruntergeladen oder die CSV von import
auction = "sdac"             # die Kopplung (Vorgabe) oder "exaa"; nur für ein Dokument
```

- **Eine Auktion, nie vermischt.** DE-LU und AT veröffentlichen die Day-Ahead-Kopplung (`sdac`)
  und eine zweite Auktion (`exaa`) für dieselben Viertelstunden. Ein Szenario spielt eine davon ab;
  ein Dokument mit zwei Reihen für dasselbe Intervall der gewählten Auktion wird als Dublette
  abgelehnt.
- **Die Regeln des Tages entscheiden.** Die Reihe muss in der Marktzeiteinheit des Tages vorliegen
  (15 Minuten ab Liefertag 2025-10-01, davor eine Stunde) und innerhalb der geltenden harmonisierten
  Preisgrenzen; alles andere wird abgelehnt, mit dem, was das Dokument stattdessen enthält. Nichts
  wird interpoliert; einen wiederholten Preis, den die Plattform auslässt (Kurve A03), führt der Leser
  fort, wie es die Norm verlangt.
- **Begrenzt und streng.** Das Dokument liest der begrenzte Leser des Crates
  [entsoe](https://docs.rs/entsoe), der `DOCTYPE` und Entitäten ablehnt; eine Quittung (keine Daten,
  abgelehnte Anfrage) wird mit dem Text der Plattform gemeldet.

`import` schreibt die strenge CSV, die man lesen und vergleichen kann: die Kopfzeile
`start_utc,price_eur_mwh` und eine Zeile je Marktzeiteinheit, der Beginn in RFC 3339 UTC. Eine von
Hand erstellte CSV wird genauso geprüft, mit Zeilennummern. Dateien liegen im Verzeichnis des
Szenarios und sind höchstens 16 MiB groß. flexpool liefert keine echten Marktdaten mit; die
Bedingungen der Plattform verlangen, sie als Quelle zu nennen.

### Intraday-Auktionen

Jede Intraday-Auktion ist eine eigene Datei. Fehlt sie, spielt das Szenario einen Tag ohne diese Auktion.

```sh
flexpool prices url 2025-10-02 --auction ida1   # ebenso ida2, ida3; mit --days für die Historie
flexpool prices import 2025-10-02-ida1.xml --day 2025-10-02 --auction ida1 -o ida1.csv
```

```toml
[market]
source = "file"
file   = "2025-10-02.csv"
ida1   = "ida1.csv"
ida2   = "ida2.csv"
ida3   = "ida3.csv"
```

Ein Tag, den die Datei einer Auktion auslässt, ist eine abgesagte Auktion; ein Tag, den sie nur zum Teil
enthält, wird abgelehnt. `flexpool scenario check` nennt die gefundenen Auktionen.

### Tage vor dem abgespielten Tag

Eine Datei darf viele Tage enthalten. Die früheren werden zur Preishistorie der
[Prognose](@/forecast.de.md), sodass sie auch auf echten Preisen läuft und bewertet wird; Tage nach dem
abgespielten werden nie gelesen. Die Historie ist die lückenlose Folge von Tagen bis zum abgespielten
Tag, höchstens 60; `flexpool scenario check` sagt, wie viele es gefunden hat.

```sh
flexpool prices url 2025-10-02 --days 29        # der Tag und die 28 davor
flexpool prices import 2025-10-02.xml --day 2025-10-02 --days 29 -o 2025-10-02.csv
```

`history_days` gibt es nur für synthetische Märkte; mit einer Datei wird es abgelehnt.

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
