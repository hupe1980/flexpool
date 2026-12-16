+++
title = "Wärme"
description = "Ein Wärmestandort, ein BHKW oder eine Wärmepumpe mit Speicher und Spitzenkessel, geplant gegen Day-Ahead-Preise, und was der Speicher gegenüber dem Betrieb ohne ihn spart. Nur auf Papier."

[extra]
seo_title = "BHKW- und Wärmepumpen-Einsatzplanung mit Wärmespeicher · flexpool"
+++

Ein Wärmenetz muss seinen Wärmebedarf jede Stunde decken. Mit einem Speicher kann es wählen, *wann* es
die Wärme erzeugt: ein BHKW läuft, wenn Strom teuer ist, und verkauft ihn; eine Wärmepumpe läuft, wenn
Strom billig ist. flexpool plant einen solchen Standort für einen Tag gegen die Preise des Tages, zweimal:
mit dem Speicher und ohne ihn. Der Unterschied ist, was der Speicher an diesem Tag wert ist. Nichts geht
an einen Markt oder eine Anlage: Der Plan ist Papier.

## Im Desk

*Plan* (<kbd>g</kbd> <kbd>p</kbd>) zeigt den Wärmestandort unter den Speicherpools, wenn `heat.site`
gesetzt ist:

- **Drei Kennzahlen**: Kosten mit Speicher, Kosten ohne Speicher und was der Speicher spart (oder, an
  einem Tag ohne Preisunterschiede, was seine Wärmeverluste kosten).
- **Ein Satz zum Warum**: *Das BHKW läuft, wenn Strom teuer ist: im Mittel bei 99 €/MWh, der Tag
  liegt bei 84 €/MWh. Der Speicher hält die Wärme bis zum Bedarf.*
- **Drei ausgerichtete Diagramme**: der geplante Preis; Wärme von Anlage und Kessel als Säulen, der
  Bedarf als Linie; der Speicherstand.
- **Eine Prüfzeile**: *Bedarf in jedem Intervall gedeckt · Speicher 3,3 bis 11,2 MWh, endet bei 6 MWh
  (Start 6 MWh)*.
- **Die Stunden** als Tabelle: Preis, Bedarf, Anlage, Kessel, Speicher und Last.

Bevor die Day-Ahead-Preise veröffentlicht sind, rechnet der Plan mit dem Mittelwert des gewählten
Prognosemodells. Danach rechnet er mit den veröffentlichten Preisen.

## Die Standortdatei

```toml
id     = "nahwaerme-nord"
name   = "Nahwärme Nord"
demand = "nahwaerme-nord.csv"     # neben dieser Datei

[chp]                             # oder [heat_pump]
electric_mw      = 2.0
heat_mw          = 2.2
fuel_mw          = 4.8
fuel_eur_per_mwh = 45.0

[tank]
energy_mwh           = 12.0
loss_percent_per_day = 2.0
start_mwh            = 6.0        # der Tag endet mit mindestens so viel

[boiler]                          # optional
heat_mw     = 4.0
eur_per_mwh = 52.0
```

Eine Wärmepumpe ist `[heat_pump]` mit `electric_mw` und `cop` (1 bis 15). Jeder Wert wird auf seinen
Bereich geprüft. Der Brennstoff eines BHKW muss mindestens Strom plus Wärme sein. Ein unbekannter
Schlüssel wird abgelehnt. Jedes Problem nennt Zeile und Feld. `flexpool heat check <site>` prüft eine
Datei, ohne sie zu planen.

Die Bedarfsdatei liegt neben der Standortdatei: `start_utc,heat_mw`, stündlich oder viertelstündlich,
mit einer optionalen dritten Spalte `cop` für eine Wärmepumpe, deren COP dem Wetter folgt. Stündlicher
Bedarf auf einem Viertelstundenmarkt wird wiederholt, Viertelstunden auf einem Stundenmarkt werden
gemittelt. Ein Tag, den die Datei nicht abdeckt, wird mit Namen abgelehnt. Das Beispiel in
`examples/heat/` ist synthetisch: etwa 120 Häuser im September und Oktober 2025.

## Wie geplant wird

Ein lineares Programm je Plan, gelöst mit Clarabel:

- **Variablen** je Marktzeiteinheit: die Last der Anlage (0 bis 1), die Wärme des Kessels (0 bis zu
  seiner Leistung) und der Speicherstand (0 bis zu seiner Größe).
- **Bilanz**: Der Speicherstand ist der vorige Stand, abzüglich Wärmeverlust, plus was Anlage und
  Kessel erzeugen, abzüglich des Bedarfs.
- **Tagesende**: Der Speicher endet mindestens so voll, wie er begann; ein Plan leiht nicht von morgen.
- **Kosten**: Brennstoff, Kesselwärme und Strom, gekauft oder verkauft zum Preis des Tages.

Der Plan ohne Speicher ist dasselbe Programm mit einem Speicher von null. Jeder Plan wird danach
unabhängig nachgerechnet: Bilanz, Speichergrenzen, Last- und Kesselgrenzen und das Tagesende. Ein
Plan, der diese Prüfung nicht besteht, wird nie gezeigt. Einen Bedarf, den Anlage und Kessel zusammen
nicht decken können, lehnt flexpool vor jeder Rechnung ab und nennt das erste Intervall und die
fehlenden MW. Ebenso einen Tag, der zu wenig freie Wärme lässt, um den Speicher nach seinem Verlust wieder auf
den Anfangsstand zu füllen; genannt werden die fehlenden MWh.

**Nicht modelliert**: Mindestlast und Startkosten eines BHKW, Rampen, ein Notkühler, die
Temperaturschichten des Speichers und Netzentgelte auf den Strom einer Wärmepumpe. Der Plan ist
zwischen null und Volllast stetig.

## Kommandozeile

```sh
flexpool heat check examples/heat/nahwaerme-nord.toml
flexpool heat plan  examples/heat/nahwaerme-nord.toml --scenario examples/scenarios/demo.toml
flexpool heat plan  examples/heat/nahwaerme-nord.toml --prices a44.xml --day 2025-10-02 --json
```

`plan` zeigt die Kosten mit und ohne Speicher, was der Speicher spart, und eine Zeile je Stunde mit
einem Lastbalken. `--prices` liest eine CSV (`start_utc,price_eur_mwh`) oder ein ENTSO-E-A44-Dokument.

## API und Agenten

`GET /api/v1/plan/heat?day=2025-10-02&model=ensemble` liefert den Plan mit beiden Kosten, der
Ersparnis und jedem Intervall. Pläne werden zwischengespeichert und mit den Speicherplänen einzeln
nacheinander gelöst (`x-flexpool-cache`). Das MCP-Werkzeug `get_heat_plan` liest ihn
([Agenten](@/agents.md)). Kein Werkzeug ändert ihn.

| Status | Wann |
|---|---|
| 404 [`not-found`](@/problems/not-found.md) | kein `heat.site`, kein Bedarf oder keine Preise für den Tag |
| 409 [`conflict`](@/problems/conflict.md) | der Standort kann den Bedarf des Tages nicht decken oder den Speicher nicht wieder füllen: Intervall oder Speicher und Fehlmenge werden genannt |
| 500 [`internal`](@/problems/internal.md) | der Löser fand keinen Plan, der die Prüfung besteht |
