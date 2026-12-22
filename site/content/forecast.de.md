+++
title = "Prognose"
description = "Probabilistische Day-Ahead-Preisprognosen vor dem Gate, das eigene Modell daneben und eine Tabelle, die sagt, welche Unterschiede echt sind."

[extra]
seo_title = "Day-Ahead-Strompreise prognostizieren · flexpool"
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

> 80-%-Intervall hielt 95,8 % der Preise · MAE 11,21 €/MWh · 49 % besser als naive-week

Unter dem Diagramm vergleicht *die Prognosetabelle* alle Modelle über die letzten 14 Tage und sagt in
einem Satz, ob eines das genaueste ist oder ob die Tage sie nicht unterscheiden können. Ein Modell
wählt man dort oder in der Auswahl; die Wahl steht in der URL (`?model=ridge`).

## Modelle

Fünf Modelle sind eingebaut, ein Ensemble verbindet sie. Keines braucht mehr als veröffentlichte Preise.

| Modell | Was es sagt | Rolle |
|---|---|---|
| `naive-week` | der Preis zur selben Berliner Uhrzeit 7 Tage zuvor | die **Referenz** jedes relativen Werts |
| `naive-day` | … 1 Tag zuvor | |
| `blend` | der Mittelwert der beiden | |
| `climatology` | die Dezile der Preise zur selben Berliner Uhrzeit über die letzten 28 Tage | |
| `ridge` | ein gewichtetes Mittel der letzten Tage, korrigiert um die Abweichung von gestern und vom selben Wochentag der Vorwoche | der kleinste Fehler auf echten Preisen |
| `ensemble` | der Median der Prognosen aller Modelle, Dezil für Dezil | die Vorgabe; die besten Gebote auf echten Preisen |

**`ridge`** beginnt mit einem gewichteten Mittel der letzten Tage zur selben Ortszeit und korrigiert es
mit einer Ridge-Regression auf vier Zahlen: der Abstand von gestern und der Vorwoche zu diesem Mittel,
das Niveau von gestern und wie gestern endete. **Die Dezile** der naiven Modelle und von `ridge` kommen
aus den eigenen früheren Fehlern jedes Modells je Ortsstunde (Split-Conformal). **`ensemble`** nimmt
jedes eingebaute und jedes eingereichte Modell mit einer Prognose bis zum Stichzeitpunkt; die
Mitglieder legt diese Regel fest, nie ein Ergebnis. Ein eingereichtes Modell bewegt damit auch den
Plan der Vorgabe.

„Dieselbe Uhrzeit am Vortag“ meint Berliner Zeit, eine Zeitumstellung verschiebt den Tag also nicht.
Die Statistik kommt aus [probcast](https://docs.rs/probcast).

## Auf echten Preisen

1. April bis 10. Dezember 2026, jeder Tag aus den vor seinem Gate bekannten Preisen prognostiziert.
*Fehler* ist der MAE relativ zu `naive-week` (kleiner ist besser). *Gebote* ist der Anteil der
perfekten Voraussicht, den eine Batterie mit 30 MW / 60 MWh auf dem Papier verdient, wenn sie auf
dieser Prognose plant.

| Zone | Fehler: `ridge` | `ensemble` | `blend` | Gebote: `ridge` | `ensemble` | `blend` |
|---|---|---|---|---|---|---|
| DE-LU | **0,618** | 0,656 | 0,734 | 78,7 % | **81,4 %** | 77,2 % |
| BE | **0,648** | 0,662 | 0,742 | 73,9 % | **75,5 %** | 71,5 % |
| DK1 | **0,609** | 0,652 | 0,724 | 76,1 % | **78,4 %** | 74,2 % |
| DK2 | **0,607** | 0,654 | 0,732 | 75,5 % | **77,5 %** | 73,5 % |
| FR | **0,581** | 0,615 | 0,695 | 73,9 % | **74,4 %** | 70,9 % |
| NL | **0,652** | 0,670 | 0,747 | 76,6 % | **79,3 %** | 75,5 % |

`ridge` hat den kleinsten Fehler, `ensemble` ergibt die besten Gebote: in jeder Zone bessere als
`blend` (Diebold-Mariano, p < 0,001). Die Konstanten von `ridge` wurden an früheren Tagen gewählt;
frühe Tests anderer Modellformen zeigten allerdings DE-LU-Ergebnisse aus diesem Zeitraum. Modelle mit
Wetterdaten sind noch besser.

`ridge-weather` ergänzt `ridge` um die Last-, Wind- und Solarprognosen des Liefertags, jeweils als
Abweichung vom eigenen 28-Tage-Profil: `flexpool forecast day prices.csv --model ridge-weather` liest
sie aus den Spalten `load_mw,wind_ms,solar_wm2`, den Prognosetag mit leerem Preis.

Preise: [Energy-Charts](https://www.energy-charts.info) (Fraunhofer ISE),
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/); flexpool liefert sie nicht mit. Auf eigenen
Preisen, ohne Daemon:

```sh
flexpool forecast board prices.csv --days 254   # alle Modelle im Vergleich, im Terminal
flexpool forecast day prices.csv                # die neun Dezile für morgen als CSV
```

Beide lesen die CSV, die `flexpool prices import` schreibt ([echte Daten](@/sandbox.de.md#echte-daten)).

## Bewertet nach den Regeln von EnergyBench

[EnergyBench](https://arxiv.org/abs/2611.07784) ist ein öffentlicher, laufender Benchmark für
Day-Ahead-Prognosen in sechs europäischen Gebotszonen. flexpool führt **sein Protokoll offline** auf
der eigenen Preishistorie aus, für eine Zone; die Tabelle ist kein Platz im Benchmark, und der Desk
sagt das. Wer dort ein Modell antreten lassen will, reicht es per Pull Request ein:
[ein fertiger Beitrag für `ridge`](https://github.com/hupe1980/flexpool/tree/main/examples/energybench)
zeigt, wie.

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
  über alle Partien gibt jedem Modell eine Wertung (1000 ist der Durchschnitt aller Modelle) mit einem
  95-%-Intervall. Eine Wertung aus wenigen Rennen ist *vorläufig*.

### Welche Unterschiede echt sind

Vierzehn Tage sind wenig, und der erste Platz ist oft Glück. Darum zeigt die Tabelle auch, was die
Tage belegen können und was nicht:

- **Das Intervall.** Die Linie neben rel. MAE ist sein 95-%-Intervall über die bewerteten Tage. Kreuzt
  sie die 1, ist nicht gezeigt, dass das Modell die Referenz schlägt.
- ***p* gegen die Referenz.** Der Diebold-Mariano-Test auf die täglichen Fehler: wie wahrscheinlich ein
  so großer Unterschied durch Zufall ist.
- **Die beste Gruppe.** Ein gefüllter Punkt markiert die 90-%-Modell-Konfidenzmenge: die Modelle, die
  diese Tage nicht vom genauesten unterscheiden können. Sind es mehrere, ist noch keines das beste, und
  der Satz über der Tabelle sagt das. Ein Modell, das nicht an jedem Tag bewertet wurde, nimmt am
  Vergleich nicht teil.
- **Kalibrierung.** Der mittlere Abstand zwischen jedem Dezil und dem Anteil der Preise darunter; 0 ist
  richtig.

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
  Einreicher, sodass niemand die fünf eingebauten Modelle im Median des Ensembles überstimmt; jedes behält
  seine letzten 5 Versionen je Tag, bewertet und ins Ensemble genommen wird die letzte bis zum
  Stichzeitpunkt ausgegebene.

`GET /api/v1/forecasts/day-ahead?day=…&model=…` liefert eine Prognose, `GET …/board?days=1…28` die
Tabelle. Beide sind MCP-Werkzeuge (`get_price_forecast`, `get_forecast_board`). Siehe [API](@/api.de.md).

## Grenzen

Die eingebauten Modelle lernen allein aus Preisen. In der Sandbox erzeugt der synthetische Markt 28
Tage vor dem abgespielten Tag (`history_days`, bis 60); eine Preisdatei bringt ihre eigenen früheren
Tage mit, und `ridge` liest die letzten 28 und braucht davon mindestens 11, darunter gestern und denselben
Wochentag der Vorwoche. Fehlen einem Modell die nötigen Tage, hat es *keine Prognose*, und der
Desk sagt das. Externe Prognosen liegen im Speicher; ein Neustart vergisst sie. Im Daemon kommen Wetterdaten über
ein eingereichtes Modell herein; `ridge-weather` läuft im CLI.
