+++
title = "Buch"
description = "Zwischen Plan und Markt: Vorhandelsprüfungen, die Freigabe mit Prüfsumme im Journal, der Kill-Switch, Positionen nach der Auktion und der Fahrplan. Nur auf Papier."
+++

Der Plan sagt, was gut zu tun wäre. Im Buch entscheidet ein Mensch: die Prüfungen, die Freigabe, der
Kill-Switch — und nach der Auktion, was gekauft und verkauft wurde. Noch geht nichts an einen Markt;
die Freigabe ist der Datensatz, den ein Marktzugang senden wird.

## Im Desk

{{ <screenshot view="book" alt="Buch während der Lieferung: die Freigabe von 68 Geboten mit Prüfsumme, die Positionen nach der Auktion je Pool und ein ausgefallener Speicher in Pool Nord mit Kaufvorschlägen für die nächste Stunde." eager={true} lang="de" /> }}

*Buch* (<kbd>g</kbd> <kbd>b</kbd>):

- **Vorhandelsprüfungen** für den in *Plan* gewählten Plan (Modell und Risiko): größtes Gebot,
  höchster Einkauf am Tag, Limits innerhalb der Preisgrenzen, Gebote auf den Marktzeiteinheiten des
  Tages, Gate noch offen, Handel nicht angehalten. Jede mit Wert und Grenze.
- **Freigabe** — ein Knopf, nur aktiv, wenn jede Prüfung erfüllt ist. Die Freigabe nennt wer, wann,
  den Plan, die Energie und den höchsten möglichen Einkauf sowie eine SHA-256-Prüfsumme der genauen
  Gebote. *Nachrechnen* berechnet sie allein aus dem Journal-Eintrag neu
  ([Begründung](@/explanations.de.md)).
- **Der Kill-Switch** — *Handel anhalten*, immer erreichbar, mit Begründung. Ein rotes Band erscheint
  auf jeder Ansicht; freigegebene Gebote mit offenem Gate werden zurückgezogen; keine Freigabe ist
  möglich, bis jemand fortsetzt, wieder mit Begründung. Zurückgezogene Gebote bleiben zurückgezogen.
- **Nach der Auktion** — je Pool gekaufte und verkaufte MWh, das Ergebnis auf Papier, wie viele Gebote
  ausgeführt wurden, der **Fahrplan** als CSV, die **Nominierung** als JSON und je Pool, wohin sein
  Fahrplan geht. Ohne Freigabe: *Nicht freigegeben — es wurde nichts
  gehandelt.*

Jede Freigabe, Rücknahme, jedes Anhalten und Fortsetzen steht im [Journal](@/alarms.de.md#das-journal)
— verkettet, beim Start geprüft und in der *Übergabe* unter *Handel*.

## Limits

| Einstellung | Standard | Bedeutung |
|---|---|---|
| `book.max_order_mw` | `0` | Größtes Gebot in MW; 0 heißt Nennleistung des Pools. Zugleich harte Leistungsgrenze des Plans, damit er nie vorschlägt, was das Buch ablehnen würde. |
| `book.max_day_buy_eur` | `0` | Höchster möglicher Einkauf eines Tages: Σ Kauf-MW × Limitpreis × Stunden, €. 0 heißt keine Grenze. |

Werte außerhalb des Bereichs verhindern den Start. Die Prüfungen laufen auf dem Server im selben
kritischen Abschnitt, der die Freigabe schreibt — die Vorschau im Desk ist eine Hilfe, nicht die
Kontrolle.

## API

| Methode | Pfad | Antwort |
|---|---|---|
| `GET` | `/api/v1/book/day-ahead?day=&model=&risk=` | Halt, Prüfungen für diesen Plan, die Freigabe, Positionen nach der Veröffentlichung |
| `POST` | `/api/v1/book/day-ahead/release` | `{day, model, risk}` → freigegeben, oder [`409 conflict`](@/problems/conflict.de.md) mit Halt, Gate oder verletzter Prüfung |
| `GET` | `/api/v1/book/halt` | `{halted, since, by, reason}` |
| `POST` | `/api/v1/book/halt` · `/api/v1/book/resume` | `{reason}` (1–500 Zeichen) |
| `GET` | `/api/v1/book/day-ahead/delivery?day=` | Fahrplan gegen gemessene Lieferung je Pool und Viertelstunde ([Lieferung](@/delivery.de.md)) |
| `GET` | `/api/v1/book/day-ahead/schedule.csv?day=` | Der Fahrplan: `pool,start_utc,end_utc,mw` je Viertelstunde, Verkauf positiv; `425` vor der Veröffentlichung |
| `GET` | `/api/v1/book/day-ahead/nomination?day=` | Die Nominierung für mako: je Pool die Route und ganze kW je Viertelstunde und Richtung |

## Der Fahrplan

Die CSV hat eine Zeile je Pool und Viertelstunde des Berliner Tags (92, 96 oder 100) mit den
ausgeführten MW — Verkauf positiv, Kauf negativ — aus den freigegebenen Geboten gegen die
veröffentlichten Preise; ein Stundenprodukt füllt seine vier Viertelstunden. Textzellen stehen in
Anführungszeichen, ein führendes `=`, `+`, `-`, `@` wird entschärft; die Datei lässt sich gefahrlos in
einer Tabellenkalkulation öffnen.

Die **Nominierung** ist, woraus mako den ENTSO-E-Fahrplan (ESS) baut und per AS4 an den ÜNB schickt;
flexpool selbst sendet nichts. Sie trägt den Digest der Freigabe — ein neuer Digest ist eine Revision —
und je Pool seine [Route](@/portfolio.de.md) und zwei Reihen ganzer kW, nie negativ:

| Reihe | Out-Party | In-Party |
|---|---|---|
| `sell_kw` | `balance_group` (der Pool) | `counterparty` |
| `buy_kw` | `counterparty` | `balance_group` |

ESS-Sender ist `balance_group`, Empfänger `tso`, Gebiet `control_area`, AS4-Empfänger `tso_mp_id`.
Beide Dateien kommen aus denselben Viertelstunden; `sell_kw − buy_kw` ist die MW der CSV in kW. Ein
Pool mit `"route": null` kann nicht nominiert werden.

## Lieferung

Während des Liefertags zeigt *Buch* den Fahrplan gegen die gemessene Leistung der Batterien, die
Abweichung und ihren Wert — siehe [Lieferung](@/delivery.de.md).
