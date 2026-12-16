+++
title = "Plan"
description = "Ein Day-Ahead-Plan je Batteriepool: Preisszenarien, ein Optimierer mit Risikoregler und der Wasserwert hinter jedem Gebot. Nur auf Papier."

[extra]
seo_title = "Day-Ahead-Optimierung für Batteriespeicher · flexpool"
+++

Die Prognose sagt, welche Preise zu erwarten sind. Der Plan sagt, was daraus folgt: für jeden
Batteriepool, wann geladen und entladen wird, wie voll der Speicher über den Tag ist, was das bringen
sollte — und die Gebote, die in die Day-Ahead-Auktion gingen. Nichts geht an einen Markt: Der Plan
bleibt Papier.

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
(`?view=plan&risk=cautious&model=naive-week`). Über den Pools vergleicht *Letzte 14 Tage* jedes
Prognosemodell an den Geboten, die es erzeugt hätte: wie viel der perfekten Voraussicht dieselbe
Planung auf der Prognose jedes Modells in den vergangenen zwei Wochen erzielt hat, das beste zuerst,
das aktuelle markiert. Eine Zeile zu wählen plant auf diesem Modell. Das ist die Wirkung der Prognose
auf das Gebot, neben ihrem Fehler in der
[Prognosetabelle](@/forecast.de.md#bewertet-nach-den-regeln-von-energybench).
Ergebnisse auf echten Preisen stehen bei der [Prognose](@/forecast.de.md#auf-echten-preisen).

## Wie er entsteht

1. **Szenarien.** 200 Preispfade für den Tag aus den neun Dezilen der Prognose — jede Viertelstunde
   genau wie prognostiziert verteilt, die Viertelstunden so miteinander korreliert wie die eigenen
   Fehler der Prognose (eine Gauß-Copula; die Korrelation steht beim Plan).
2. **Der Optimierer.** Ein lineares Programm je Pool — seine Batterien als ein Speicher
   ([welcher](#was-die-batterien-tragen)) — maximiert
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

Schutzlimits erreichten über 8 Marktverläufe × 14 Tage 94 % der perfekten Voraussicht, Limits am
Wasserwert 41–46 %, preisunabhängige Gebote 95–96 % — ohne je blind in eine Preisspitze zu kaufen.

## Was die Batterien tragen

Die Batterien eines Pools können ihre summierte Leistung und Energie nicht gemeinsam liefern: Eine mit
wenig Energie für ihre Leistung ist zuerst leer. In der Demo würde ein Plan auf der Summe je
Viertelstunde bis zu 0,24 MW verkaufen, die keine Batterie liefern kann.

Darum wird jeder Pool als **gemeinsame Batterie** geplant. Mit r den Stunden des Pools
(Energiesumme durch Leistungssumme) zählt jede Batterie mit min(P, E / r). Jeder Fahrplan der
gemeinsamen Batterie lässt sich in Anteile teilen, die keine Batterie überschreiten; dieselben Anteile
teilen den Fahrplan für den Sandbox-Betrieb, die Lieferung und die Sollwerte. Die Demo hält
0,28 der 45,82 MW von Pool Nord und 0,29 der 13,38 MW von Pool Süd zurück; der Plan nennt das unter
jedem Pool: *0,3 MW zurückgehalten, damit jede der 121 Batterien ihren Anteil tragen kann*.

Die Vorhandelsprüfung **Batterien können dem Plan folgen** beweist die Aufteilung unabhängig: Ein
lineares Programm über die Batteriearten des Pools findet den kleinsten Fehlbetrag je Viertelstunde.
Die Freigabe wird ab 0,1 MW (dem Volumenschritt des Markts) verweigert, oder wenn die Prüfung nicht zu
entscheiden ist (*nicht bewiesen*).

| Über 400 Tage DE-LU-Preise | Pool Nord | Pool Süd |
|---|---|---|
| Papiererlös auf der gemeinsamen Batterie | 8.779 €/Tag | 2.476 €/Tag |
| Papiererlös auf der Summe, teils nicht lieferbar | 8.836 €/Tag | 2.533 €/Tag |

Die innere Approximation aus arXiv 2610.30428 (Stützpunkte in zufälligen Richtungen) erreichte in
diesen Pools nichts von einem Zwei-Stunden-Block, den die Batterien liefern können.

## Einstellungen

| Einstellung | Standard | Bedeutung |
|---|---|---|
| `plan.round_trip_percent` | `88` | Wirkungsgrad hin und zurück am Netzanschluss, 50–100 % |
| `plan.cycle_cost` | `0` | Kosten je entladener MWh (Verschleiß, Garantie), 0–1.000 €/MWh |
| `plan.ida_min_gain_eur` | `50` | Kleinster erwarteter Gewinn je Pool für den Handel in einer Intraday-Auktion, 0–100.000 € ([Intraday-Auktionen](@/book.de.md#intraday-auktionen)) |
| `plan.reserve_n_minus_1` | `on` | Reserve je Richtung höchstens die Leistung der Reservegruppe ohne ihre größte Batterie |

Die geltenden Einstellungen stehen unter dem Plan.

## API

```sh
curl -s 'localhost:8380/api/v1/plan/day-ahead?risk=cautious&model=ridge'
curl -s 'localhost:8380/api/v1/plan/day-ahead/backtest?risk=balanced'
```

Gleiche Anfragen kommen aus einem Cache (`x-flexpool-cache: hit`); es wird immer nur ein Plan zugleich
gelöst. Ein unbekanntes Risiko ist ein `400`, ein unbekanntes Modell oder ein Tag ohne Prognose ein
`404`. Siehe [API](@/api.de.md).

## Grenzen

Day-Ahead und die drei Intraday-Auktionen, je Pool, nur Batterien; die Einheiten eines Pools fahren gemeinsam. Ein Tag zur
Zeit: Der Speicher startet halb voll und endet mindestens so voll. Kein kontinuierlicher Intraday-Handel,
keine verknüpften Gebote, keine Aufteilung je Einheit.
