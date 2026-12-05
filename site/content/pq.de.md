+++
title = "Präqualifikation"
description = "Den Betriebstest des ÜNB für FCR und aFRR in der Sandbox proben: neun Phasen, bewertet nach den PQ-Bedingungen, der Doppelhöcker mit seinen Bändern, ein Nachweis, der aus dem Journal neu gerechnet wird, und das Portfolio gegen die KRITIS-Schwellenwerte."
+++

Bevor eine Regelreservegruppe FCR oder aFRR anbieten darf, sieht ihr der ÜNB bei einem Programm zu:
neun Phasen zu 15 Minuten, Reserve vorgehalten und in beide Richtungen erbracht. Wer durchfällt,
wartet auf einen neuen Termin. flexpool fährt dasselbe Programm vorher in der Sandbox. Es bewertet
das Ergebnis nach den PQ-Bedingungen und hält den Nachweis im Journal fest.

**Eine Probe, nicht der Test.** Sie läuft an der simulierten Gruppe der Sandbox und erreicht kein
Gerät. Außerhalb der Sandbox lehnt der Daemon sie ab. Den echten Betriebstest fährt der ÜNB.

## Im Desk

{{ <screenshot view="pq" alt="Präqualifikation: der KRITIS-Balken mit 85,5 MW des Portfolios gegen die Schwellenwerte 36 MW und 104 MW, das Formular für einen Probelauf und ein bestandener FCR-Probelauf über 36 MW, beide Richtungen präqualifizierbar." lang="de" /> }}

*Präqualifikation* (<kbd>g</kbd> <kbd>q</kbd>):

- **KRITIS** ganz oben: die installierte Nettonennleistung des Portfolios gegen beide
  Schwellenwerte, und was daraus folgt ([unten](#kritis)).
- **Probelauf starten.** Regelreservegruppe, FCR oder aFRR und die nachzuweisende Leistung wählen.
  Vorbelegt ist das Höchste, das die [Speicherregeln](#speicher) zulassen. Der Beginn ist optional.
  Liegt er auf einer Störung des Szenarios, sieht man die Gruppe durchfallen. Im Demo fällt die
  Kieler Batterie am 2. Oktober von 18:45 bis 19:30 aus; ein Probelauf ab 18:30 verliert sie in
  beiden positiven Aktivierungen.
- **Das Ergebnis** nennt die erste Verfehlung in Worten, etwa *Nachgewiesen sind 23,995 MW der
  beanspruchten 36 MW*. Darunter steht die präqualifizierbare Leistung je Richtung. Die Richtung,
  die zu kurz kam, ist markiert.
- **Der Doppelhöcker**: Sollwert (gestrichelt) und Ist-Regelleistung je Sekunde, das erlaubte und
  das akzeptable Band jeder Phase, verfehlte Phasen eingefärbt. Ein Klick auf eine Phase zeigt sie
  sekundengenau, mit dem Ende ihrer Leistungsänderungszeit. Mit dem Zeiger liest man die Werte
  jeder Sekunde.
- **Die neun Phasen** in einer Tabelle: Mittelwert, Leistungsänderungszeit (FCR) oder Reaktionszeit
  (aFRR), und wie viele Sekunden in welchem Band lagen.
- Die Prüfungen des **Speichers** und die **Nachweise** zum Herunterladen.
- **Probeläufe**, neueste zuerst. Jeder ist ein Journaleintrag und erscheint in der
  [Übergabe](@/alarms.de.md).

## Der Betriebstest

Die PQ-Bedingungen (Version 1.05 vom 5. Juli 2024) legen Programm und Bewertung fest. flexpool
liest jeden Wert aus dem datierten Regelpaket `pq.toml`, mit Verweis auf die Bedingungen.

| | FCR | aFRR |
|---|---|---|
| Programm | R, A+, R, A+, R, A−, R, A−, R, je 900 s (`pq.phase`) | ebenso |
| Sollwert | −P · Δf / 200 mHz, Δf = ∓200 mHz (`pq.fcr.deviation`) | ±P |
| Leistungsänderungszeit | bis der Sollwert erstmals erreicht ist, höchstens 30 s (`pq.fcr.power-change`) | 300 s (`pq.afrr.power-change`), Reaktion binnen 30 s (`pq.afrr.reaction`) |
| Bewertete Werte | Einschwingzeit bis 90 s (`pq.fcr.transient`), danach stationär | stationärer Zeitraum |
| Bänder um den Phasenmittelwert, Anteil an P_PQ | Einschwingen ±20 % / ±30 %, stationär ±10 % / ±20 % | ±5 % / ±10 % |
| Bestanden, wenn | mindestens 95 % erlaubt (`pq.allowed-share`), keiner außerhalb des akzeptablen Bands, Übererfüllung in der Leistungsänderungszeit höchstens 30 % | ebenso, ohne Übererfüllung |

**Präqualifizierbare Leistung** ist je Richtung der kleinste Aktivierungsmittelwert minus der
größte Reservierungsmittelwert. Ein Probelauf fällt durch, wenn sie unter 99 % der beanspruchten
Leistung liegt.

**Die Antwort** liefert die Sandbox: Jede Batterie übernimmt ihren Anteil nach Bemessungsleistung,
mit 1–2 s Totzeit, einer Rampe erster Ordnung, ±1 % Rauschen und ihrem Ladestand. Die Störungen des
Szenarios wirken mit: Eine ausgelöste oder getrennte Batterie liefert nichts, ein hängender Messwert
friert ein. Alles folgt aus dem Seed des Szenarios, derselbe Probelauf ergibt dieselben Sekunden.

## Speicher

| Prüfung | Regel | Gefordert |
|---|---|---|
| FCR-Leistung | `fcr.battery-share` (Gl. 3.9) | Bemessungsleistung mindestens 1,25 × P |
| FCR-Energie | `pq.fcr.energy` (3.1.5) | mindestens 55 min × P |
| aFRR-Energie | `afrr.endurance`, `pq.afrr.pq-energy` (2.7.1) | mindestens 2 × max(60 min × P, 15 min × P_PQ) |

Das Höchste im Formular folgt aus denselben Regeln: *RG Nord 1* im Demo (45 MW, 90 MWh) darf 36 MW
FCR und 45 MW aFRR beanspruchen.

## Nachweis

- **Sekundenwerte (CSV)**, eine Zeile je Sekunde: `time_utc, phase, period, setpoint_mw,
  operating_point_mw, actual_mw, reserve_mw, frequency_hz, status` und eine Spalte je technischer
  Einheit. Es sind die Einheiten, die das Portfolio nennt, nie eine Anlage.
- **Bericht (Markdown)**: Eingaben, Programm, das Ergebnis je Phase und Richtung, die Prüfungen des
  Speichers und die Fingerabdrücke.

Das Journal hält nur die Eingaben fest, die Fingerabdrücke von Regeln, Szenario und Gruppe und den
Digest der CSV. Jeder Download rechnet die Sekunden neu und liefert sie nur, wenn der Digest
stimmt. Das `ETag` der CSV ist dieser Digest. Hat sich eine Eingabe seither geändert, lautet die
Antwort [`409 conflict`](@/problems/conflict.md) und nennt sie, etwa *the rules changed since*.

**Was nicht bleibt.** Das Journal der Sandbox liegt im Speicher, ein Probelauf lebt so lange wie
seine Sandbox. Die PQ-Bedingungen verlangen sechs Wochen Sekundenwerte aus echten Abrufen. Dieses
Archiv führt der [Echtzeitkern](@/realtime.de.md), eine Datei je Regelreservegruppe und Tag.

## KRITIS

Ein Aggregator ist nach der BSI-KritisV ein *Digitaler Energiedienst* (Anhang 1 Teil 3 Nr. 1.1.2).
Er ist eine Kritische Infrastruktur ab **104 MW** installierter Nettonennleistung, oder ab
**36 MW**, sobald er für FCR präqualifiziert ist. Eine erfolgreiche FCR-Präqualifikation kann den
Betreiber also zum KRITIS-Betreiber machen. Daraus folgen:

- die Registrierung beim BSI,
- ein ISMS nach dem IT-Sicherheitskatalog, § 5c EnWG,
- die Meldung erheblicher Vorfälle.

Der Desk zeigt das aus den datierten Regeln `kritis.threshold` und `kritis.threshold-fcr`. Gezählt
wird die Bemessungsleistung aller Anlagen. Eine Regelreservegruppe gilt als FCR-präqualifiziert,
wenn das Portfolio es angibt.

Die Echtzeitebene, `flexrtd`, ist der kritische Kern in eigener Zone (kein Desk, kein MCP, kein Weg
ins Internet), mit `flexpoold` über eine signierte Verbindung verbunden, die `flexrtd` öffnet. Siehe
[Regelleistung in Echtzeit](@/realtime.de.md).

## API

| Methode | Pfad | Antwort |
|---|---|---|
| `GET` | `/api/v1/pq/groups` | Regelreservegruppen mit ihrem höchsten FCR und aFRR, und `kritis` |
| `GET` | `/api/v1/pq/rehearsals` | Die Probeläufe, neueste zuerst (MCP `list_pq_rehearsals`) |
| `POST` | `/api/v1/pq/rehearsals` | `{group, product, mw, start?}` → `201` mit dem Ergebnis. Nur in der Sandbox, sonst [`409 conflict`](@/problems/conflict.md). Kein MCP-Werkzeug |
| `GET` | `/api/v1/pq/rehearsals/{seq}` | Ein Probelauf mit Phasen und Sekunden |
| `GET` | `/api/v1/pq/rehearsals/{seq}/evidence.csv` | Die Sekunden, neu gerechnet; `ETag` ist der Digest |
| `GET` | `/api/v1/pq/rehearsals/{seq}/report.md` | Der Bericht, neu gerechnet |
