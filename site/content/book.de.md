+++
title = "Buch"
description = "Zwischen Plan und Markt: Vorhandelsprüfungen, die Freigabe durch einen Menschen, die drei Intraday-Auktionen, der Kill-Switch, der Fahrplan und die Antwort des ÜNB darauf. Nur auf Papier."

[extra]
seo_title = "Intraday-Auktionen, Vorhandelsprüfung, Kill-Switch · flexpool"
+++

Der Plan sagt, was gut zu tun wäre. Im Buch entscheidet ein Mensch: die Prüfungen, die Freigabe, der
Kill-Switch — und nach der Auktion, was gekauft und verkauft wurde. Nichts geht an einen Markt: Die
Freigabe ist ein Journaleintrag.

## Im Desk

{{ <screenshot view="book" alt="Buch während der Lieferung: die drei Intraday-Auktionen freigegeben, die Position je Pool und Auktion und ein ausgefallener Speicher in Pool Nord mit Kaufvorschlägen für die nächste Stunde." eager={true} lang="de" /> }}

*Buch* (<kbd>g</kbd> <kbd>b</kbd>):

- **Regelleistung** — vor dem Day-Ahead die FCR- und aFRR-Leistungsgebote je Pool und
  4-Stunden-Block: MW, Leistungspreis, wie oft dieser Preis bisher bezuschlagt worden wäre, der
  aFRR-Arbeitspreis und je Block, wie viel der erlaubten Leistung je Richtung gebunden ist. Nach den
  Ergebnissen zeigt jedes Gebot seinen Zuschlag ([Regelleistung](#regelleistung-fcr-und-afrr)).
- **Vorhandelsprüfungen** für den in *Plan* gewählten Plan (Modell und Risiko): größtes Gebot,
  höchster Einkauf am Tag, Limits innerhalb der Preisgrenzen, Gebote auf den Marktzeiteinheiten des
  Tages, die Batterien können dem Plan folgen ([Plan](@/plan.de.md#was-die-batterien-tragen)), Gate
  noch offen, Handel nicht angehalten. Jede mit Wert und Grenze.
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
- **Intraday-Auktionen** — IDA1, IDA2 und IDA3 nebeneinander mit ihren Gates, geöffnet bei der, die
  offen ist: je Pool die Änderung, die sich lohnt, ihr erwarteter Gewinn mit P10–P90, die Prüfungen der
  Position danach, die Freigabe und was diese Auktion in den letzten 14 Tagen verdient hat
  ([Intraday-Auktionen](#intraday-auktionen)). Nach den Ergebnissen jeder Auktion zeigen die Positionen
  ihren Anteil.
- **Handelskontrollen** — jede Kontrolle zwischen Plan und Markt mit ihren Werten jetzt, Lücken
  zuerst, und ein Markdown-Download für die Kontrolldokumentation ([Handelskontrollen](@/controls.de.md)).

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
| `POST` | `/api/v1/book/balancing/release` | `{day, model, risk}` → die Gebote mit offenem Gate freigegeben, oder [`409 conflict`](@/problems/conflict.de.md) mit früherer Freigabe, Halt, beiden Gates vorbei oder verletzter Prüfung |
| `GET` | `/api/v1/book/balancing/replay?day=` | Die Regelleistungsfreigabe aus ihrem Journal-Eintrag nachgerechnet: `identical` und beide Prüfsummen |
| `POST` | `/api/v1/book/intraday/release` | `{auction, day}` (`ida1`, `ida2`, `ida3`) → die Änderung dieser Auktion freigegeben, oder [`409 conflict`](@/problems/conflict.de.md) mit fehlender Day-Ahead-Freigabe, früherer Freigabe für sie, Halt, Gate oder verletzter Prüfung |
| `GET` | `/api/v1/plan/intraday/backtest?day=&model=&risk=` | Je Auktion über die letzten 14 Tage auf Papier: erwartet und verdient, Tage mit Gewinn und Verlust, Absagen |
| `GET` | `/api/v1/book/halt` | `{halted, since, by, reason}` |
| `POST` | `/api/v1/book/halt` · `/api/v1/book/resume` | `{reason}` (1–500 Zeichen) |
| `GET` | `/api/v1/book/day-ahead/delivery?day=` | Fahrplan gegen gemessene Lieferung je Pool und Viertelstunde ([Lieferung](@/delivery.de.md)) |
| `GET` | `/api/v1/book/day-ahead/schedule.csv?day=` | Der Fahrplan: `pool,start_utc,end_utc,mw` je Viertelstunde, Verkauf positiv; `425` vor der Veröffentlichung |
| `GET` | `/api/v1/book/day-ahead/nomination?day=` | Die Nominierung für mako: je Pool die Route und ganze kW je Viertelstunde und Richtung |
| `GET` | `/api/v1/book/day-ahead/acceptance?day=` | Was aus dem Fahrplan je Bilanzkreis wurde: zugestellt, abgelehnt oder bestätigt, mit jeder bestätigten Abweichung |
| `GET` | `/api/v1/book/controls?day=` | Jede Kontrolle mit ihren Werten jetzt, Lücken zuerst, und ihr Fingerabdruck ([Handelskontrollen](@/controls.de.md)) |

## Regelleistung: FCR und aFRR

Die Leistungsauktionen schließen vor dem Day-Ahead: FCR um 08:00, aFRR um 09:00 am Vortag, in sechs
4-Stunden-Produkten. Jeder Pool mit einer [Reservegruppe](@/portfolio.de.md) aus Batterien bietet
aus demselben Speicherplan wie seine Energie:

- **Mit dem Energieplan gewählt.** Der Optimierer wägt jedes MW Reserve gegen den mittleren
  bisherigen Grenzpreis ab, in ganzen MW. Die Leistung für die Reserve bleibt in ihrer Richtung frei,
  ihre Energie bleibt im Speicher, wie es die PQ-Bedingungen der ÜNB verlangen: 20 Minuten
  FCR-Leistung auf jeder Seite des Ladestands (ihre Gleichungen 3.7 und 3.8), 60 Minuten aFRR-Leistung.
- **Bepreist nach dem, was sie kostet.** Was ein MW mehr Reserve den Energieplan kostet, ist die
  Untergrenze des Gebots. FCR ist pay-as-cleared und bietet diese Kosten. aFRR ist pay-as-bid und
  bietet den Preis, der gegen die bisherigen Grenzpreise am meisten verdient hätte. Der
  aFRR-Arbeitspreis folgt aus den Wasserwerten des Blocks.
- **Besichert.** Je Richtung höchstens die Leistung der Reservegruppe ohne ihre größte Batterie
  (N-1), FCR höchstens 80 % der Batterieleistung. Eine Gruppe mit nur einer Batterie bietet unter
  N-1 nichts, und die Karte sagt das.
- **Einmal freigegeben, durch einen Menschen.** *Gebote freigeben* umfasst die Produktfamilien,
  deren Gate noch offen ist, nach jeder Prüfung. Der Journal-Eintrag `released-balancing` trägt
  jede Eingabe, die das Nachrechnen braucht. Ein Halt vor einem Gate zieht diese Familie zurück.
- **Im Day-Ahead gehalten.** Bis zu den Ergebnissen hält der Day-Ahead-Plan alle freigegebene
  Reserve frei, danach nur die bezuschlagten MW. Die Day-Ahead-Freigabe hält die Reserve fest, die
  sie freigehalten hat (`reserve.<pool>=…`), damit ihr Nachrechnen dieselbe hält.

| Einstellung | Standard | Bedeutung |
|---|---|---|
| `plan.reserve_n_minus_1` | `on` | Reserve je Richtung höchstens die Leistung der Gruppe ohne ihre größte Batterie |

## Intraday-Auktionen

Europas drei gekoppelte Intraday-Auktionen (SIDC) handeln nach dem Day-Ahead Viertelstunden. In jeder
wird jeder Pool gegen die Ergebnisse der Auktion davor neu geplant, ausgehend von der Position, die er
hält:

{{ <screenshot view="intraday" alt="Die Intraday-Auktionen im Buch: IDA1 freigegeben, IDA2 offen mit Änderung und erwartetem Gewinn je Pool, den Prüfungen der Position danach und dem Ergebnis der letzten 14 Tage, IDA3 wartet." lang="de" /> }}

| Auktion | Gate | Handelt | Entschieden auf den Ergebnissen von |
|---|---|---|---|
| IDA1 | 15:00 am Vortag | den ganzen Tag | Day-Ahead |
| IDA2 | 22:00 am Vortag | den ganzen Tag | IDA1 |
| IDA3 | 10:00 am Tag | 12:00–24:00 | IDA2 |

- **Nur die Änderung.** Die Gebote sind der Unterschied zwischen Neuplanung und Position davor.
  Einheiten, die die Auktion nicht handelt, bleiben, wie sie sind.
- **Nur wenn es sich lohnt.** Ein Pool mit erwartetem Gewinn unter `plan.ida_min_gain_eur` behält
  seine Position.
- **Deterministisch.** Entschieden zum Stand der Ergebnisse davor; jede Abfrage ist derselbe Plan.
- **Geprüft nach der Änderung.** Nettogebotsgröße je Viertelstunde, Einkauf über alle Auktionen, der
  Intraday-Preisbereich (±9.999 €/MWh), das Gate der Auktion, der Halt.
- **Durch einen Menschen freigegeben, einmal je Auktion.** Die Journal-Einträge `released-ida1`,
  `released-ida2` und `released-ida3` nennen die Position, von der sie ausgehen; *Nachrechnen* prüft
  jeden. Ein Halt zieht jede Freigabe zurück, deren Gate noch offen ist.
- **Eine abgesagte Auktion handelt nichts.** Die Position davor gilt weiter, und die nächste Auktion
  geht von den letzten vorhandenen Ergebnissen aus.

Nach den Ergebnissen jeder Auktion folgen Fahrplan, Nominierung und Lieferung allen bisherigen
Auktionen.

| Einstellung | Standard | Bedeutung |
|---|---|---|
| `plan.ida_min_gain_eur` | `50` | Kleinster erwarteter Gewinn je Pool, ab dem eine Intraday-Auktion gehandelt wird, € (0–100.000) |

### Erwartet und verdient

Eine Neuplanung wählt die Viertelstunden, die am besten aussehen, und ein Teil davon ist Rauschen. Ihr
erwarteter Gewinn ist deshalb zu hoch. Die Leitwarte zeigt unter jeder Auktion die letzten 14 Tage auf
Papier: was die Neuplanungen erwartet und was sie verdient haben.

`flexpool backtest` beantwortet dieselbe Frage offline für jede Batterie und jeden Zeitraum:

```sh
flexpool backtest da.csv --ida1 ida1.csv --ida2 ida2.csv --ida3 ida3.csv \
  --days 365 --power 20 --energy 40 --cycle-cost 10
```

Eine Batterie mit 20 MW und 40 MWh auf slowakischen Preisen ([OKTE](https://www.okte.sk)), 365 Tage bis
zum 10. Dezember 2026:

| Auktion | Verdient, €/Tag | Ohne die besten und schlechtesten 2 % der Tage | Erwartet, €/Tag | Tage Gewinn–Verlust |
|---|---|---|---|---|
| Day-Ahead | 3.558 ± 294 | 3.423 | – | 351–10 |
| IDA1 | +1.247 ± 159 | +1.196 | 1.746 | 321–26 |
| IDA2 | +432 ± 143 | +364 | 855 | 205–120 |
| IDA3 | +1.732 ± 1.071 | +637 | 3.938 | 202–87 |

Die Spannen sind 95-%-Intervalle. Jedes Gebot wird zum Auktionspreis ausgeführt und bewegt keinen Markt;
das ist in einer kleinen Zone optimistisch. Den Mittelwert von IDA3 tragen wenige extreme Tage.

## Der Fahrplan

Die CSV hat eine Zeile je Pool und Viertelstunde des Berliner Tags (92, 96 oder 100) mit den
ausgeführten MW — Verkauf positiv, Kauf negativ — aus den freigegebenen Geboten gegen die
veröffentlichten Preise; ein Stundenprodukt füllt seine vier Viertelstunden. Textzellen stehen in
Anführungszeichen, ein führendes `=`, `+`, `-`, `@` wird entschärft; die Datei lässt sich gefahrlos in
einer Tabellenkalkulation öffnen.

Die **Nominierung** ist, woraus mako den ENTSO-E-Fahrplan (ESS) baut und per AS4 an den ÜNB schickt;
flexpool selbst sendet nichts. Sie trägt je Pool die bei der Freigabe eingefrorene Route und zwei
Reihen ganzer kW, nie negativ:

| Reihe | Out-Party | In-Party |
|---|---|---|
| `sell_kw` | `balance_group` (der Pool) | `counterparty` |
| `buy_kw` | `counterparty` | `balance_group` |

ESS-Sender ist der Bilanzkreis des Pools (`sender`, immer gleich `balance_group`), Empfänger `tso`,
Gebiet `control_area`, AS4-Empfänger `tso_mp_id`; `submitter`, wenn genannt, übermittelt per AS4.
Beide Dateien kommen aus denselben Viertelstunden; `sell_kw − buy_kw` ist die MW der CSV in kW. Ein
Pool mit `"route": null` kann nicht nominiert werden.

### Eine Nominierung, die nicht wandert

Die Freigabe friert die [Route](@/portfolio.de.md) jedes Pools ein (Bilanzkreis,
Gegenpartei, Gebiet, ÜNB, dessen MP-ID und den Übermittler) und schreibt sie mit ihrem SHA-256 ins Journal (`routes=sha256:…`). Eine
spätere Portfolioänderung gilt ab der nächsten Freigabe: *Buch* markiert den Pool mit *Route
geändert seit Freigabe*, die Positionen tragen sie als `next_route`.

| Feld | Bedeutet |
|---|---|
| `revision` | SHA-256 über den Tag, seine Viertelstunden und je Pool die Kennung, die eingefrorene Route und beide Reihen. Bei jedem Lesen einer Freigabe gleich: mako behandelt eine gleiche Revision als Wiederholung und sendet eine neue, wenn sie sich ändert |
| `release.digest` | Der SHA-256 der Gebote, wie bei der Freigabe festgehalten |

Mit `journal.path` überlebt eine Freigabe einen Neustart: Gebote und Routen werden aus dem Eintrag
wiederhergestellt und gegen ihre Digests geprüft; die Nominierung behält ihre Revision.

### Was aus dem Fahrplan wurde

mako meldet die Antworten des ÜNB als CloudEvents an `POST /api/v1/events` zurück
(`dataschema` `urn:open-utility-stack:fahrplan-acceptance:1`, signiert nach Standard Webhooks), eine je
Bilanzkreis und ESS-Dokumentversion:

| Stufe | Beleg | Bedeutet |
|---|---|---|
| `delivered` | AS4-Quittung | Das Gateway des ÜNB hat das Dokument — nie eine fachliche Antwort |
| `rejected` | ACK A17 (final), ANO A16 | Abgelehnt, mit den Gründen des ÜNB |
| `accepted` | CNF A07, A08 (final) | Bestätigt; jede Viertelstunde mit der Nominierung verglichen |

Eine Antwort muss eine Revision nennen, die flexpool übergeben hat, deren Release-Digest, Bilanzkreis
und Absender, eine ESS-Dokumentkennung je Tag und Bilanzkreis und eine Version, die mit der Revision
wächst; alles andere wird mit dem Feldnamen abgewiesen. Jede Antwort wird journalisiert, bevor sie
zählt. Eine Antwort auf eine überholte Revision bleibt erhalten und ändert den aktuellen Stand nie.
*Buch* zeigt den Stand je Bilanzkreis — offen, zugestellt, abgelehnt, bestätigt, bestätigt mit
Abweichungen —, MCP liest ihn als `get_fahrplan_acceptance`. Ein synthetischer Fall mit erwarteten
Ergebnissen: [`examples/fahrplan-acceptance`](https://github.com/hupe1980/flexpool/tree/main/examples/fahrplan-acceptance).

## Lieferung

Während des Liefertags zeigt *Buch* den Fahrplan gegen die gemessene Leistung der Batterien, die
Abweichung und ihren Wert — siehe [Lieferung](@/delivery.de.md).

## Regelleistung in Echtzeit

Ist `rt.core_public_key` gesetzt, zeigt *Buch* auch, was der Echtzeitkern `flexrtd` mit der
bezuschlagten aFRR macht, Sekunde für Sekunde, wie seine signierten Berichte es sagen. Die Karte zeigt
nur an — siehe [Regelleistung in Echtzeit](@/realtime.de.md).
