+++
title = "Prognose"
description = "Probabilistische Day-Ahead-Preisprognosen: ein Fächer aus Quantilen vor dem Gate, ehrlich bewertet, sobald die Preise bekannt sind, und ein Platz für das eigene Modell."
+++

Eine Händlerin entscheidet vor dem Day-Ahead-Gate. flexpool zeigt, welcher Preis zu diesem Zeitpunkt
erwartet wird — nicht als eine Linie, sondern als Fächer: das Band, in dem 8 von 10 Preisen liegen
sollten, und das, in dem die Hälfte liegen sollte. Sobald die Preise veröffentlicht sind, wird jede
Prognose an ihnen gemessen; so ist zu sehen, welchem Modell man trauen kann.

## Im Desk

{{ <screenshot view="zeitstrahl" alt="Zeitstrahl: die Preise des Tages als Stufenlinie in den 50- und 80-%-Bändern der Prognose, die Gates als Marker, die Jetzt-Linie und eine Tabelle, die drei Prognosemodelle über 14 Tage bewertet." eager={true} lang="de" /> }}

*Zeitstrahl* (<kbd>g</kbd> <kbd>z</kbd>) zeichnet die Prognose für den nachgespielten Tag, sobald es
eine gibt — vor den Preisen. Nach der Veröffentlichung liegen die Preise über dem Fächer, und ein Satz
sagt, wie gut die Prognose an diesem Tag war:

> 80-%-Band hielt 93,8 % der Preise · Quantilscore 4,18 €/MWh · Skill +10 % ggü. naive-week

Unter dem Chart vergleicht *Prognosegüte der letzten 14 Tage* alle Modelle an denselben Tagen. Das
Modell wird dort oder in der Auswahl gewählt; die Wahl steht in der URL (`?model=naive-day`).

## Eingebaute Modelle

| Modell | Median | Rolle |
|---|---|---|
| `naive-week` | der Preis zur selben Berliner Uhrzeit 7 Tage zuvor | die **Referenz**, an der jeder Skill gemessen wird |
| `naive-day` | … 1 Tag zuvor | |
| `blend` | der Mittelwert beider | der Standard |

Sie sind bewusst einfach und erklärbar. Nützlich macht sie das Band: Die Fehler jedes Modells der
letzten 28 Tage, je Stunde des Tages, legen seine Quantile fest (Split-Conformal; eine Stunde mit
weniger als 5 Fehlern nimmt die aller Stunden). „Dieselbe Uhrzeit am Vortag" gilt in Berliner Zeit,
eine Zeitumstellung verschiebt den Tag also nicht um eine Stunde.

## Ehrlich bewertet

- **Nur, was bekannt war.** Jeder vergangene Tag wird so prognostiziert, wie es zu seinem
  Day-Ahead-Gate möglich war, aus Daten, die davor veröffentlicht waren — der Backtest sieht nicht in
  die Zukunft.
- **Verspätet wird nie bewertet.** Eine Prognose nach dem Gate ihres Tages wird gezeigt, als
  *verspätet* markiert und aus jeder Bewertung herausgehalten. Nach dem Gate zeigt flexpool die
  eingebaute Prognose, die zum Gate erstellt wurde.
- **Die Maße.** *Quantilscore*: der mittlere Pinball-Verlust über alle Quantile und Viertelstunden,
  €/MWh — kleiner ist besser; er belohnt einen guten Median und ein ehrliches Band. *Skill*:
  1 − Score ÷ Score der Referenz an denselben Tagen. *80 % / 50 %*: der Anteil der Preise im jeweiligen
  Band — nahe 80 und 50 heißt, das Band ist ehrlich. *Median-Fehler*: der mittlere absolute Fehler
  des Medians.

## Das eigene Modell

Jedes Modell kann in den Vergleich. Eingereicht wird ein `[q10, q25, q50, q75, q90]` je
Marktzeiteinheit des Tages, in €/MWh:

```sh
curl -X POST http://127.0.0.1:8080/api/v1/forecasts/day-ahead \
  -H 'content-type: application/json' \
  -d '{"day":"2025-10-02","model":"my-gbm","quantiles":[[78.1,84.9,93.9,104.7,113.0], …]}'
```

- Die **Erstellungszeit ist die des Servers** — eine Einreichung kann sich nicht älter machen, als sie
  ist.
- Ein Name gehört dem, der ihn zuerst eingereicht hat (Proxy-Benutzer oder Token); andere werden
  abgewiesen.
- Quantile müssen endlich, nicht fallend und innerhalb der Day-Ahead-Preisgrenzen des Tages (eine datierte Regel) sein, eines je Einheit des
  Tages (92, 96 oder 100 bei einer Zeitumstellung). Das erste fehlerhafte Intervall wird genannt.
- Tage innerhalb einer Woche um heute. Bis zu 20 externe Modelle bleiben, jedes mit seinen letzten
  5 Versionen je Tag; bewertet wird die letzte Version vor dem Gate.

`GET /api/v1/forecasts/day-ahead?day=…&model=…` liefert eine Prognose, `GET …/ladder?days=1…28` den
Vergleich. Siehe [API](@/api.de.md).

## Grenzen

Die eingebauten Modelle brauchen eine Preishistorie: In der Sandbox erzeugt der synthetische Markt
28 Tage vor dem nachgespielten Tag (`history_days`, bis 60). Ein Szenario aus Preisdateien hat keine
Historie, und der Desk sagt *keine Prognose*. Externe Prognosen liegen im Speicher; ein Neustart
vergisst sie.
