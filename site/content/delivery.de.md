+++
title = "Lieferung"
description = "Hat jeder Pool geliefert, was gehandelt wurde? Der Fahrplan gegen die gemessene Leistung je Viertelstunde, mit Abweichung und Wert."

[extra]
seo_title = "Fahrplan gegen gemessene Leistung · flexpool"
+++

flexpool stellt den gehandelten Fahrplan neben das, was die Batterien getan haben, Viertelstunde für
Viertelstunde, solange ein Intraday-Geschäft die Lücke noch schließen kann.

## Im Desk

Nach der Auktion zeigt *Buch* (<kbd>g</kbd> <kbd>b</kbd>) auch *Lieferung*. Je Pool:

- **Zu wenig** und **zu viel geliefert** bisher, in MWh.
- **Zum Day-Ahead-Preis bewertet** — nur zur Orientierung: Den Ausgleichsenergiepreis (reBAP)
  berechnen und veröffentlichen die Übertragungsnetzbetreiber nach der Lieferung.
- **Niedrigster Messanteil** — wie viel der Batterieleistung des Pools in seiner schlechtesten
  geplanten Viertelstunde gute Werte gemeldet hat.
- **Zwei übereinanderliegende Charts** — der Fahrplan gegen die gemessene Leistung und die Abweichung je
  Viertelstunde.
- **Die auffälligen Viertelstunden** als Tabelle: mehr als 1 % der Poolleistung daneben oder nicht
  vollständig gemessen.

## Wie gemessen wird

Für jede abgeschlossene Viertelstunde: die MW des Fahrplans (Verkauf positiv) gegen die Summe der
mittleren Leistung der Batterien des Pools (Einspeisung positiv). Nur gute Messwerte zählen. Eine
Batterie ohne Werte ist weder null noch geliefert: Die gemessenen Batterien werden mit *ihrem* Anteil
am Fahrplan verglichen, und die Viertelstunde sagt, wie viel des Pools gemessen war. Eine Messlücke ist
ein Grund nachzusehen, keine Zahl zum Abrechnen.

**aFRR gehört zum Fahrplan.** Die aFRR-Arbeit, die der [Echtzeitkern](@/realtime.de.md) als
anerkannt meldet, zählt als geplant: Abweichung = gemessen − Fahrplan − anerkannte aFRR, jeweils zum
gemessenen Anteil. Lieferung über den Akzeptanzkanal hinaus ist Abweichung. Es zählen nur
verifizierte, neuere Berichte für bekannte Regelreservegruppen. Der *Abruf* der laufenden
Viertelstunde ist erwartet, nie Störung und nie Rückkaufvorschlag.

## Die Meldung

*Pool …: Lieferung weicht vom Fahrplan ab* — Priorität 2, Reaktion in 15 Minuten — sobald die
laufende Viertelstunde voraussichtlich abweicht ([Ungleichgewicht](@/imbalance.de.md)) oder wenn die
letzte abgeschlossene Viertelstunde um mehr als 10 % der Batterieleistung des Pools abweicht oder weniger als
90 % davon gemessen waren, während ein Fahrplan galt. Sie ist erledigt mit der ersten Viertelstunde
wieder innerhalb beider Grenzen und wartet unquittiert wie jede andere Meldung. Die Schwelle ist eine
datierte Regel in `rules/alarms.toml`.

## In der Sandbox

Freigegeben und ausgeführt, folgen die Sandbox-Batterien dem Fahrplan — jede mit ihrem Anteil an der
[gemeinsamen Batterie](@/plan.de.md#was-die-batterien-tragen), halb voll beginnend, mit den
Wirkungsgradverlusten —, sodass die ganze Kette Plan → Freigabe → Lieferung auf der Testuhr läuft. Das Demo-Szenario lässt *BESS Kiel* während der Abendentladung ausfallen
(`kind = "tripped"`: erreichbar und meldend, aber 0 kW). Freigeben, die Uhr in den Abend stellen:
Pool Nord liefert rund 7,5 MWh zu wenig, *Meldungen* hat die Meldung. Eine Sandbox-Batterie liefert
auch die aFRR, die der Kern als erbracht meldet, nach ihrem Anteil an der Nennleistung der
Regelreservegruppe. Bei echten Geräten misst flexpool
nur — es sendet nie einen Sollwert.

## API

`GET /api/v1/book/day-ahead/delivery` — je Pool und abgeschlossener Einheit `scheduled_mw`,
`measured_mw`, `share`, `deviation_mwh`, `price`, `afrr_mwh` (anerkannte aFRR,
`null` ohne Bericht) und die Summen. `404`, wenn nichts gehandelt wurde,
`425` vor der Veröffentlichung der Preise.
