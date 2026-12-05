+++
title = "Plan"
description = "Von der Prognose zum Day-Ahead-Plan je Batteriepool: Szenarien, ein Optimierer mit Risikoregler, der Wasserwert hinter jedem Gebot und das Ergebnis gegen perfekte Voraussicht. Nur auf Papier."
+++

Die Prognose sagt, welche Preise zu erwarten sind. Der Plan sagt, was daraus folgt: für jeden
Batteriepool, wann geladen und entladen wird, wie voll der Speicher über den Tag ist, was das bringen
sollte — und die Gebote, die in die Day-Ahead-Auktion gingen. Nichts geht an einen Markt: Der Plan
bleibt Papier, bis flexpool einen Marktzugang hat.

## Im Desk

{{ <screenshot view="plan" alt="Plan für Pool Nord: Papierergebnis gegen perfekte Voraussicht, erwarteter Erlös mit Spanne und schlechtesten 10 %, ein Satz zu den Lade- und Entladefenstern und Diagramme für Preis, Leistung und Ladezustand." dark={true} eager={true} lang="de" /> }}

*Plan* (<kbd>g</kbd> <kbd>p</kbd>) zeigt jeden Pool mit Batterien:

- **Kennzahlen** — erwarteter Erlös, die Spanne, in der 80 % der Szenarien liegen, und der Mittelwert
  der schlechtesten 10 %. Nach der Veröffentlichung: was die Gebote auf Papier erzielt hätten, der
  Erlös bei perfekter Voraussicht und der erreichte Anteil.
- **Ein Satz, warum** — *Lädt 02:45–04:45, 12:00–14:00 bei erwartet 60 €/MWh, entlädt 07:15–09:00
  und 18:30–20:00 bei 128 €/MWh. Wasserwert 98 €/MWh.*
- **Drei übereinanderliegende Charts** — erwarteter (und veröffentlichter) Preis, Lade- und
  Entladeleistung, Ladezustand.
- **Die Gebote** als Tabelle: Viertelstunde, Richtung, MW, Limit, erwarteter Preis, Wasserwert; nach
  der Veröffentlichung Preis und ob es ausgeführt wurde — und *Warum?* bei jedem
  ([Begründung](@/explanations.de.md)).

Risiko (*neutral*, *ausgewogen*, *vorsichtig*) und Prognosemodell stehen in der URL
(`?view=plan&risk=cautious&model=naive-week`). Über den Pools sagt *Letzte 14 Tage*, wie viel der
perfekten Voraussicht dieselbe Planung in den vergangenen zwei Wochen erzielt hat.

## Wie er entsteht

1. **Szenarien.** 200 Preispfade für den Tag aus den fünf Quantilen der Prognose — jede Viertelstunde
   genau wie prognostiziert verteilt, die Viertelstunden so miteinander korreliert wie die eigenen
   Fehler der Prognose (eine Gauß-Copula; die Korrelation steht beim Plan).
2. **Der Optimierer.** Ein lineares Programm je Pool — seine Batterien als ein Speicher — maximiert
   (1 − β) × erwarteter Erlös + β × Mittel der schlechtesten 10 % der Szenarien (CVaR). β ist 0 für
   *neutral*, 0,5 für *ausgewogen*, 0,9 für *vorsichtig*. Harte Grenzen, nie gegen Geld getauscht:
   Nennleistung (Laden plus Entladen), 10–90 % der nutzbaren Energie, Wirkungsgradverluste, Start bei
   halb voll und Ende mindestens so voll. Gelöst mit [Clarabel](https://clarabel.org), einem
   Innere-Punkte-Löser.
3. **Der Wasserwert** — was eine weitere gespeicherte MWh in jedem Moment wert ist — kommt direkt aus
   dem Optimierer (die duale Variable der Energiebilanz). Laden lohnt, wo der Preis darunter liegt,
   Entladen, wo darüber: Das ist der Begründungssatz.
4. **Die Gebote.** Eines je Viertelstunde mit geplantem Fluss, für das Nettovolumen (0,1 MW, zur Null
   gerundet), mit **Schutzlimit**: Kauf bis zum höchsten Preis, den ein Szenario für möglich hielt,
   Verkauf ab dem niedrigsten. Volumen- und Preisschritte sind datierte Marktregeln.
5. **Am Gate festgelegt.** Vor 12:00 folgt der Plan der jeweils letzten Prognose; ab dem Gate wird der
   zum Gate erstellte Plan gezeigt und bewertet.
6. **Auf Papier bewertet.** Nach der Veröffentlichung wird jedes Gebot ausgeführt, wenn der Preis sein
   Limit erfüllt (die Grenzen des Speichers gelten weiter), und das Ergebnis mit dem besten Fahrplan
   bei bekannten Preisen verglichen. Energie über oder unter dem Start zählt zum Tagesmittelpreis.

### Warum Schutzlimits

Limits am Wasserwert sehen elegant aus, trennen aber die beiden Seiten einer Arbitrage: An einem Tag
knapp unter Prognose werden die billigen Käufe ausgeführt und die teuren Verkäufe nicht. Über
8 Marktverläufe × 14 Tage:

| Limits | Anteil der perfekten Voraussicht |
|---|---|
| Wasserwert | 41–46 % |
| 80-%-Band der Szenarien | 79–80 % |
| **Schutzlimit (Spanne der Szenarien)** | **94 %** |
| preisunabhängig (jeder Preis) | 95–96 % |

Schutzlimits geben gegenüber preisunabhängigen Geboten 1,6 Punkte ab und kaufen dafür nie blind in eine
Preisspitze.

## Einstellungen

| Einstellung | Standard | Bedeutung |
|---|---|---|
| `plan.round_trip_percent` | `88` | Wirkungsgrad hin und zurück am Netzanschluss, 50–100 % |
| `plan.cycle_cost` | `0` | Kosten je entladener MWh (Verschleiß, Garantie), 0–1.000 €/MWh |
| `plan.ida_min_gain_eur` | `50` | Kleinster erwarteter Gewinn je Pool für eine IDA1-Änderung, 0–100.000 € ([IDA1](@/book.de.md#ida1-die-erste-intraday-auktion)) |

Beide stehen unter dem Plan.

## API

```sh
curl -s 'localhost:8380/api/v1/plan/day-ahead?risk=cautious&model=blend'
curl -s 'localhost:8380/api/v1/plan/day-ahead/backtest?risk=balanced'
```

Gleiche Anfragen kommen aus einem Cache (`x-flexpool-cache: hit`); es wird immer nur ein Plan zugleich
gelöst. Ein unbekanntes Risiko ist ein `400`, ein unbekanntes Modell oder ein Tag ohne Prognose ein
`404`. Siehe [API](@/api.de.md).

## Grenzen

Day-Ahead und die erste Intraday-Auktion, je Pool, nur Batterien; die Einheiten eines Pools fahren
gemeinsam. IDA1 löst dasselbe Modell gegen die Day-Ahead-Ergebnisse und die IDA1-Preisszenarien neu
und handelt nur die Änderung ([IDA1](@/book.de.md#ida1-die-erste-intraday-auktion)). Ein Tag zur
Zeit: Der Speicher startet halb voll und endet mindestens so voll, statt den nächsten Tag zu
bewerten. Kein kontinuierliches Intraday, keine verknüpften Gebote, keine Aufteilung je Einheit.
