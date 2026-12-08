+++
title = "Prognose"
description = "Probabilistische Day-Ahead-Preisprognosen: neun Dezile vor dem Gate, ein Median-Ensemble, das eigene Modell daneben und eine Tabelle nach den Regeln von EnergyBench, die jede Prognose auch an den Geboten misst, die sie erzeugt."
+++

Eine Händlerin entscheidet vor dem Day-Ahead-Gate. flexpool zeigt, welcher Preis zu diesem Zeitpunkt
erwartet wird: nicht als eine Linie, sondern als Fächer aus neun Dezilen, vom Band, in dem 8 von 10
Preisen liegen sollten, bis zum Median. Sobald die Preise veröffentlicht sind, wird jede Prognose an
ihnen gemessen, nach den Regeln des öffentlichen Benchmarks für europäische Day-Ahead-Prognosen und an
den Geboten, die sie erzeugt hätte.

## Im Desk

{{ <screenshot view="timeline" alt="Zeitstrahl: die Preise des Tages als Stufenlinie im Fächer der zentralen Intervalle der Prognose, die Gates als Marken, die Jetzt-Linie und die Prognosetabelle, die jedes Modell über 14 Tage bewertet." eager={true} lang="de" /> }}

*Zeitstrahl* (<kbd>g</kbd> <kbd>z</kbd>) zeichnet die Prognose für den abgespielten Tag, sobald es
eine gibt, noch vor den Preisen. Der Fächer zeigt die zentralen 80-, 60-, 40- und 20-%-Intervalle,
zum Median hin dunkler. Nach der Veröffentlichung liegen die Preise darüber, und ein Satz sagt, wie gut
die Prognose war:

> 80-%-Intervall hielt 81,3 % der Preise · MAE 11,73 €/MWh · 32 % besser als naive-week

Unter dem Diagramm ordnet *die Prognosetabelle* jedes Modell über die letzten 14 Tage. Ein Modell
wählt man dort oder in der Auswahl; die Wahl steht in der URL (`?model=ensemble`).

## Modelle

Jedes Modell implementiert ein Trait, `Forecaster`, ob flexpool es berechnet oder du es einreichst.

| Modell | Was es sagt | Rolle |
|---|---|---|
| `naive-week` | der Preis zur selben Berliner Uhrzeit 7 Tage zuvor | die **Referenz** jedes relativen Werts |
| `naive-day` | … 1 Tag zuvor | |
| `blend` | der Mittelwert der beiden | die Vorgabe des Plans |
| `climatology` | die Dezile der Preise zur selben Berliner Uhrzeit über die letzten 28 Tage | |
| `ensemble` | der Median der Prognosen aller anderen Modelle, Dezil für Dezil | |

Die naiven Modelle sind bewusst einfach und erklärbar; ihre Dezile stammen aus den eigenen Fehlern
jedes Modells der letzten 28 Tage je Ortsstunde (Split-Conformal; eine Stunde mit weniger als 5
Fehlern leiht sich die aller Stunden). „Dieselbe Uhrzeit am Vortag“ meint Berliner Zeit, sodass eine
Zeitumstellung den Tag nicht um eine Stunde verschiebt. Keines braucht mehr als veröffentlichte Preise,
daher hat die Tabelle immer eine Antwort.

Das **Median-Ensemble** nimmt für jede Viertelstunde und jedes Dezil den Median über seine Mitglieder.
Die Mitglieder legt eine Regel fest, nie ein Ergebnis: jedes eingebaute Basismodell und jedes
eingereichte Modell mit einer Prognose für den Tag bis zum Stichzeitpunkt. Median-Ensembles stehen im
öffentlichen Benchmark ganz oben; ein eigenes Modell muss sie schlagen, nicht nur die Basismodelle.

## Bewertet nach den Regeln von EnergyBench

[EnergyBench](https://arxiv.org/abs/2611.07784) ist ein laufender, am Gate ausgerichteter Benchmark
für Day-Ahead-Prognosen in sechs europäischen Gebotszonen. flexpool führt **sein Protokoll offline**
auf der eigenen Preishistorie aus, für eine Zone; das ist keine Teilnahme am Benchmark, und der Desk
sagt das.

- **Der Stichzeitpunkt.** Jeder Tag wird 30 Minuten vor seinem Day-Ahead-Gate prognostiziert (11:30
  Uhr Berliner Zeit), aus den bis dahin veröffentlichten Preisen. Eine spätere Prognose wird gezeigt,
  als *verspätet* markiert und nie bewertet. Nach dem Stichzeitpunkt zeigt der Desk die dort erstellte
  Prognose.
- **Die Werte.** Für den Median: *MAE*, *RMSE* und *Bias* (mittlerer Fehler, positiv, wenn die
  Prognose zu hoch lag). Für die ganze Verteilung: *WIS*, der gewichtete Intervall-Score über die neun
  Dezile (das Doppelte ihres mittleren Pinball-Verlusts), der *Winkler-Score* des 80-%-Intervalls
  (seine Breite plus das Zehnfache jedes Fehlgriffs) und die *Abdeckung* (nahe 80 % heißt: das
  Intervall ist ehrlich).
- **Relative Werte.** *rel. MAE*, *rel. RMSE* und *rel. WIS* teilen die Summe eines Modells durch die
  von `naive-week` über die Tage, an denen beide bewertet wurden: ein Verhältnis von Summen, kein
  Mittel täglicher Verhältnisse. Unter 1 schlägt die Referenz. Die Tabelle ist nach rel. MAE geordnet.
- **Elo.** Jeder Tag ist ein Rennen; jedes Paar von Modellen, die an dem Tag bewertet wurden, spielt
  eine Partie, die der niedrigere MAE gewinnt, ein Gleichstand wird geteilt. Ein Bradley-Terry-Modell
  über alle Partien gibt jedem Modell eine Wertung auf der Elo-Skala (1000 ist das geometrische Mittel
  aller Modelle), mit einem 95-%-Intervall aus 200 Neuschätzungen auf mit Zurücklegen gezogenen Tagen.
  Eine Wertung aus weniger Rennen als min(12, ein Fünftel der meisten Rennen) ist *vorläufig*.

## Die Wirkung der Prognose auf das Gebot

Eine Prognose mit kleinerem Fehler kann trotzdem schlechtere Gebote erzeugen. Der Backtest in *Plan*
(`GET /api/v1/plan/day-ahead/backtest`) plant deshalb jeden der letzten 14 Tage auf der Prognose
**jedes** Modells, zum Gate, mit denselben Szenarien, demselben Optimierer und derselben
Risikoeinstellung wie der echte Plan, führt die Orders auf dem Papier gegen die veröffentlichten
Preise aus und vergleicht sie mit perfekter Voraussicht. Die *Ausschöpfung* (Papier ÷ perfekt) ist die
Wirkung der Prognose auf das Gebot, die beste zuerst; das aktuelle Modell des Plans ist markiert.
Siehe [Plan](@/plan.de.md).

## Dein eigenes Modell

Jedes Modell kann in die Tabelle und ins Ensemble. Reiche neun Dezile `[q10, q20, …, q90]` je
Marktzeiteinheit des Tages ein, in €/MWh:

```sh
curl -X POST http://127.0.0.1:8380/api/v1/forecasts/day-ahead \
  -H 'content-type: application/json' \
  -d '{"day":"2025-10-02","model":"my-gbm","quantiles":[[78.1,81.0,84.9,89.2,93.9,98.8,104.7,108.0,113.0], …]}'
```

- Die **Ausgabezeit ist die des Servers**: Eine Einreichung kann nicht älter sein wollen, als sie ist.
- Ein Name gehört dem, der ihn zuerst eingereicht hat (Proxy-Benutzer oder Token); andere werden
  abgewiesen.
- Neun Dezile je Einheit, endlich, nicht fallend und innerhalb der Day-Ahead-Preisgrenzen des Tages
  (eine datierte Regel), eine Zeile je Einheit des Tages (92, 96 oder 100 bei einer Zeitumstellung).
  Das erste fehlerhafte Intervall wird genannt.
- Tage innerhalb einer Woche um heute. Bis zu 20 externe Modelle werden gehalten, höchstens 3 je
  Einreicher, sodass niemand die vier Basismodelle im Median des Ensembles überstimmt; jedes behält
  seine letzten 5 Versionen je Tag, bewertet und ins Ensemble genommen wird die letzte bis zum
  Stichzeitpunkt ausgegebene.

`GET /api/v1/forecasts/day-ahead?day=…&model=…` liefert eine Prognose, `GET …/ladder?days=1…28` die
Tabelle. Beide sind MCP-Werkzeuge (`get_price_forecast`, `get_forecast_board`). Siehe [API](@/api.de.md).

## Grenzen

Die eingebauten Modelle brauchen eine Preishistorie: In der Sandbox erzeugt der synthetische Markt 28
Tage vor dem abgespielten Tag (`history_days`, bis 60). Ein Szenario, das Preisdateien abspielt, hat
keine Historie, und der Desk zeigt *keine Prognose*. Externe Prognosen liegen im Speicher; ein
Neustart vergisst sie. Wetterdaten, die im Benchmark die Fehler am stärksten senken, kommen über ein
eingereichtes Modell herein.
