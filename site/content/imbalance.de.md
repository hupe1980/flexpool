+++
title = "Ungleichgewicht"
description = "Die Abweichung, bevor die Viertelstunde endet: die laufende aus Live-Werten, die nächste Stunde und was nachzuhandeln ist."

[extra]
seo_title = "Ungleichgewicht vor Ende der Viertelstunde · flexpool"
+++

Eine Abweichung, die erst nach ihrer Viertelstunde auffällt, ist schon zum Ausgleichsenergiepreis
abgerechnet. flexpool vergleicht die Batterien jede Minute mit ihren Sollwerten und sagt, solange noch
Zeit ist: wo die laufende Viertelstunde endet, wer abweicht und was in der nächsten Stunde
nachzuhandeln ist.

## Im Desk

*Lieferung* in *Buch* beginnt jeden Pool mit **Jetzt**:

- **Die laufende Viertelstunde** — aus der bisher gemessenen Energie und der letzten Leistung für den
  Rest hochgerechnet: *Laufende Viertelstunde 18:45: voraussichtlich −3,74 MWh*.
- **Wer abweicht** — eine Batterie, deren letzte gute Leistung mehr als 10 % ihrer Nennleistung vom
  Sollwert entfernt ist (*bess-kiel-1 liefert 0 MW von 15 MW*), oder eine ohne Werte (*unbekannt*).
- **Nachhandeln in der nächsten Stunde** — je Viertelstunde die erwartete Abweichung und ein Vorschlag:
  **Kauf**, was eine fehlende Entladung zu kurz lässt, **Verkauf**, was eine fehlende Ladung zu lang
  lässt, auf 0,1 MW, mit dem Day-Ahead-Preis als Richtpreis.

## Die Annahmen

- **Persistenz.** Eine Störung hält, so die Annahme, die nächste Stunde an.
- **Unbekannt ist nicht zu kurz.** Eine Batterie ohne Werte wird als unbekannt gezeigt, nie zur
  Lücke gezählt und nie zum Rückkauf vorgeschlagen.
- **Rat, keine Gebote.** Vorschläge sind Papier.

## Die Meldung, früher

Die [Liefer-Meldung](@/delivery.de.md#die-meldung) wird aus der Hochrechnung ausgelöst, sobald die
laufende Viertelstunde um mehr als 10 % der Batterieleistung des Pools abweicht — in der Demo um
18:46, eine Minute nach dem Ausfall von BESS Kiel, statt um 19:00. Eine Meldung je Ursache: keine
zweite „erwartete" Meldung.
