+++
title = "flexpool"
description = "Quelloffenes virtuelles Kraftwerk für Aggregatoren: Flexibilität von Speichern, Haushalten und Depots prognostizieren, planen, handeln und jede Entscheidung begründen."

[extra]
seo_title = "flexpool · Quelloffenes virtuelles Kraftwerk für Aggregatoren"
headline = "Flexibilität mit Begründung."
lede = "flexpool bündelt Batteriespeicher, Haushalte und Depots, plant sie für die Day-Ahead- und Intraday-Auktionen, bietet ihre Flexibilität Netzbetreibern an und weist nach, was geliefert wurde. Jede Zahl ist exakt, jede Entscheidung begründet, jeder Schritt nachrechenbar."
reference = "Die Dienste sind die Referenzimplementierung: Betreibe sie, wie sie sind, oder baue eigene auf den veröffentlichten Crates (flexpool-service, flexpool-events) und bleibe austauschbar, indem du dieselben Verträge sprichst."
demo_anchor = "mit-docker-drei-minuten"
terminal_label = "Die Demo starten"
terminal = """<span class="c">$</span> just demo
<span class="c">$</span> curl -s localhost:8380/healthz
{"status":"ok","version":"0.13.0","service":"flexpoold"}
<span class="c">$</span> flexpool scenario run examples/scenarios/demo.toml
day       2025-10-02
events
  2025-10-01 08:00 +02:00  gate closed  fcr.gate
  2025-10-01 09:00 +02:00  gate closed  afrr.gate
  2025-10-01 12:00 +02:00  gate closed  da.gate
  2025-10-01 12:57 +02:00  published    da.prices
  2025-10-01 15:00 +02:00  gate closed  ida1.gate
  2025-10-01 15:20 +02:00  published    ida1.prices
  …
prices    96 intervals  mean 84.82 EUR/MWh"""
desk_title = "Der Leitstand"
desk_text = "Ruhig im Normalfall, laut bei Abweichung. Jeder Wert zeigt sein Alter, jedes Gebot hat eine Begründung, und nichts geht an einen Markt, bevor ein Mensch freigibt."
desk_alt = "Die Plan-Ansicht des flexpool-Leitstands: für Pool Nord der erwartete Erlös mit Spanne, ein Satz dazu, wann die Speicher laden und entladen, und darunter Preis, Leistung und Ladezustand über den Tag."
features_title = "Was flexpool kann"
flow_title = "Von der Prognose zum abgerechneten Euro"
standards_title = "Auf offenen Standards gebaut"
faq_title = "Fragen und Antworten"
standards = ["UFTP 3.1 (Shapeshifter)", "CloudEvents 1.0", "Standard Webhooks", "OpenAPI 3.1", "Model Context Protocol", "W3C Trace Context", "RFC 9457 Problem Details", "SunSpec Modbus", "IEC 60870-5-104", "ISA-18.2 / EEMUA 191", "BDEW-Kennungen (MaLo, TR-ID)", "DSGVO Art. 17"]

[[extra.features]]
title = "Portfolio als Code"
text = "Eigentümer, Pools, technische Einheiten und Anlagen in einer TOML-Datei und einer CSV, Zeile für Zeile geprüft. Geteilte Anlagen werden in Scheiben aufgeteilt, Haushalte als personenbezogen markiert."
link = "@/portfolio.md"

[[extra.features]]
title = "Telemetrie nur lesend"
text = "SunSpec- und IEC-60870-5-104-Geräte werden gelesen, nie beschrieben. Jeder Wert trägt seine Qualität: Ein stummer Speicher ist unbekannt, nie null."
link = "@/telemetry.md"

[[extra.features]]
title = "Probabilistische Prognosen"
text = "Neun Day-Ahead-Preisdezile vor dem Gate, bewertet an ihrem Fehler und an den Geboten, die sie ergeben; mit Last-, Wind- und Solarprognosen, wenn vorhanden. Mit dem eigenen Modell daneben zeigt sich, ob es besser ist oder nur Glück hatte."
link = "@/forecast.md"

[[extra.features]]
title = "Ein Plan mit Risikoregler"
text = "Szenarien, ein Speicheroptimierer mit CVaR, Wasserwerte und Schutz-Limitorders je Batteriepool, Regelleistung im selben Modell gewählt, in jeder der drei Intraday-Auktionen korrigiert. Ein Pool wird nur so weit geplant, wie jede Batterie folgen kann."
link = "@/plan.md"

[[extra.features]]
title = "Wärme mit Speicher"
text = "Ein BHKW oder eine Wärmepumpe mit Wärmespeicher und Spitzenkessel, gegen Day-Ahead-Preise geplant, der Bedarf jede Stunde gedeckt, und was der Speicher gegenüber dem Betrieb ohne ihn spart."
link = "@/heat.md"

[[extra.features]]
title = "Ein Buch mit Not-Aus"
text = "Pre-Trade-Prüfungen, eine Freigabe mit Digest im Journal, Positionen, die Fahrplan-Nominierung für mako und die Antwort des ÜNB darauf und ein Schalter, der jede offene Order zurückzieht."
link = "@/book.md"

[[extra.features]]
title = "Präqualifikation, geprobt"
text = "Der Betriebstest des ÜNB für FCR und aFRR, gefahren in der Sandbox und bewertet nach den PQ-Bedingungen: der Doppelhöcker mit seinen Bändern, ein Nachweis aus dem Journal neu gerechnet, und das Portfolio gegen die KRITIS-Schwellenwerte."
link = "@/pq.md"

[[extra.features]]
title = "Lieferung und Ungleichgewicht"
text = "Fahrplan gegen gemessene Leistung, Viertelstunde für Viertelstunde, und die Abweichung der nächsten Stunde, solange sie sich noch zurückhandeln lässt."
link = "@/delivery.md"

[[extra.features]]
title = "Lokaler Flexibilitätsmarkt"
text = "Anfragen von Netzbetreibern werden zu Angeboten aus den Einheiten hinter dem Engpass, zugestellt wie festgehalten, auch über Neustarts. Jede Abrechnung wird nachgerechnet, bevor sie gilt."
link = "@/flexibility.md"

[[extra.features]]
title = "Meldungen mit Bedeutung"
text = "Eine Meldung je Ursache, Quittieren und Zurückstellen in einem verketteten Journal, eine Schichtübergabe und Alarmierung über signierte CloudEvents."
link = "@/alarms.md"

[[extra.features]]
title = "Agenten, nur lesend"
text = "Nur lesende MCP-Werkzeuge beantworten die Fragen der Leitwarte aus derselben API. Nichts, was ein Agent aufrufen kann, handelt, bietet an oder schaltet ein Gerät."
link = "@/agents.md"

[[extra.flow]]
title = "Prognose"
text = "Preisquantile je Viertelstunde"

[[extra.flow]]
title = "Plan"
text = "ein Fahrplan je Pool, in harten Grenzen"

[[extra.flow]]
title = "Handel"
text = "geprüft, freigegeben, protokolliert"

[[extra.flow]]
title = "Angebot"
text = "Flexibilität an den Netzbetreiber"

[[extra.flow]]
title = "Lieferung"
text = "gemessen, Viertelstunde für Viertelstunde"

[[extra.flow]]
title = "Abrechnung"
text = "nachgerechnet, Digest verglichen"

[[extra.shots]]
view = "book"
title = "Buch und Lieferung"
text = "Die Freigabe mit Prüfsumme, die Positionen nach den Auktionen und der Fahrplan gegen gemessene Leistung – mit dem, was nachzuhandeln ist."
alt = "Die Buch-Ansicht während der Lieferung: die drei Intraday-Auktionen freigegeben, die Position je Pool und Auktion und ein ausgefallener Speicher in Pool Nord mit Kaufvorschlägen für die nächste Stunde."

[[extra.shots]]
view = "timeline"
title = "Zeitstrahl"
text = "Day-Ahead-Preise und ihr Prognosefächer auf einer Achse in Berliner Zeit, darunter die geplante Position eines Pools mit Reserve-Spielraum und Ladestand und Was-wäre-wenn auf derselben Zeitachse, und jedes Modell über die letzten 14 Tage bewertet."
alt = "Die Zeitstrahl-Ansicht: die Preise des Tages im Fächer der zentralen Prognoseintervalle mit den Gates als Marker, darunter die geplante Position von Pool Nord auf derselben Achse mit Was-wäre-wenn-Knöpfen, und eine Tabelle, die die Prognosemodelle bewertet."

[[extra.shots]]
view = "flex"
title = "Flexibilität"
text = "Die Anfrage eines Netzbetreibers, beantwortet aus den Speichern hinter dem Engpasspunkt, von einem Menschen gesendet, und die Abrechnung nachgerechnet, bevor sie zählt."
alt = "Die Flexibilität-Ansicht: eine Anfrage über 0,2 bis 0,6 MW weniger Verbrauch, die angebotenen 0,28 MW gegen das Band, das gesendete und abgerufene Angebot und die bei ISP 72 bestrittene Abrechnung."

[[extra.faq]]
q = "Was ist flexpool?"
a = "Ein quelloffenes virtuelles Kraftwerk für Aggregatoren. Es bündelt Batteriespeicher, Haushalte und Depots, plant sie für die Day-Ahead- und Intraday-Auktionen, bietet ihre Flexibilität Netzbetreibern an und weist nach, was geliefert wurde."

[[extra.faq]]
q = "Kann flexpool an einer Börse handeln oder einen Speicher steuern?"
a = "Nein. Gebote sind Papiergebote, keine Börse ist angebunden, und Geräte werden nur gelesen. Alles läuft auf simulierten und nachgespielten Markttagen."

[[extra.faq]]
q = "Trifft eine KI die Entscheidungen?"
a = "Nein. Prognosen, Pläne, Gebote und Angebote berechnet deterministischer Code, und ein Mensch gibt sie frei. KI-Agenten können sie über einen nur lesenden MCP-Server lesen und erklären."

[[extra.faq]]
q = "Kann ich echte Marktpreise und meine eigene Prognose verwenden?"
a = "Ja. flexpool spielt Day-Ahead- und Intraday-Auktionspreise der ENTSO-E Transparency Platform nach, und jede an die API gesendete Prognose wird neben den eingebauten Modellen bewertet."

[[extra.faq]]
q = "Was verdient ein Batteriespeicher in den Day-Ahead- und Intraday-Auktionen?"
a = "Auf Papier verdiente ein Speicher mit 20 MW und 40 MWh auf slowakischen Preisen 3.558 € am Tag in der Day-Ahead-Auktion und 1.247 € mehr in der ersten Intraday-Auktion, über die 365 Tage bis zum 10. Dezember 2026. Der Befehl flexpool backtest rechnet das für deinen Speicher und deine Preise."

[[extra.faq]]
q = "Wie stellt flexpool sicher, dass ein Pool liefern kann, was er bietet?"
a = "Es plant jeden Pool als gemeinsame Batterie, der jedes Mitglied folgen kann, jedes mit höchstens seiner eigenen Leistung und Energie, und eine Vorhandelsprüfung beweist die Aufteilung, bevor eine Order freigegeben wird. Ein Pool, dem 0,1 MW oder mehr fehlen, wird nicht freigegeben."

[[extra.faq]]
q = "Kann flexpool ein BHKW oder eine Wärmepumpe mit Wärmespeicher planen?"
a = "Ja, einen Wärmestandort: BHKW oder Wärmepumpe mit Speicher und Spitzenkessel, gegen Day-Ahead-Preise geplant, sodass der Bedarf jede Stunde gedeckt ist. Er zeigt die Kosten mit und ohne Speicher und was der Speicher spart."

[[extra.faq]]
q = "Welche Märkte deckt es ab?"
a = "Den deutschen Day-Ahead-Markt (SDAC), die drei Intraday-Auktionen (IDA1, IDA2, IDA3), FCR- und aFRR-Leistung und lokale Flexibilitätsmärkte über UFTP."

[[extra.faq]]
q = "Woher weiß flexpool, ob der ÜNB den Fahrplan angenommen hat?"
a = "mako, das den Fahrplan einreicht, meldet die Antwort des ÜNB je Bilanzkreis: eine AS4-Quittung (zugestellt, nie angenommen), eine Ablehnung mit Gründen (ACK, ANO) oder eine Bestätigung (CNF). flexpool prüft sie gegen die übergebene Revision und zeigt jede Viertelstunde, die der ÜNB anders bestätigt hat."

[[extra.faq]]
q = "Was kostet es, und unter welcher Lizenz steht es?"
a = "Es ist kostenlos, wahlweise unter MIT oder Apache-2.0. Es ist in Rust geschrieben und startet mit Docker in drei Minuten."

+++

## Warum flexpool

Aggregatoren verkaufen, was die Speicher, Wärmepumpen und Ladepunkte ihrer Kunden anders
machen könnten. Jeder Schritt dieses Verkaufs ist eine Zahl, auf die sich jemand verlässt:
eine Prognose, ein Gebot, ein Fahrplan, ein gelieferter Megawatt, eine Abrechnung.
flexpool berechnet jede davon deterministisch und bewahrt die Eingaben auf. Die Antwort
auf „Warum?“ kommt deshalb aus dem Beleg, nicht aus dem Gedächtnis:

- **Exakt.** Energie und Geld sind Dezimalzahlen, nie Gleitkommazahlen. Fachliche Zeit ist
  die Berliner Viertelstunde, einschließlich der Tage mit 92 und 100 Viertelstunden.
- **Netz zuerst.** Netz- und Sicherheitsgrenzen sind harte Nebenbedingungen. Kein Preis
  kauft sie zurück.
- **Simulation zuerst.** Jede Funktion läuft gegen nachgespielte Markttage, bevor sie einen
  echten erlebt.
- **Begründet.** *Warum?* an jeder Order, und *Nachrechnen* rechnet jede Freigabe allein aus
  ihrem Journaleintrag nach.
- **Anschlussfähig.** REST mit OpenAPI, CloudEvents mit veröffentlichten Schemas, signierte
  Webhooks und MCP. Alles folgt den Konventionen des
  [Open Utility Stack](https://hupe1980.github.io/open-utility-stack/), damit jede
  Plattform, die ihnen folgt, die Gegenseite übernehmen kann.

## Stand

flexpool ist eine Vorabversion. Planung, Buch, Lieferung, Meldungen, die Leitwarte und der
Flexibilitätsmarkt laufen durchgängig mit simulierten und nachgespielten Daten. Orders
sind Papierorders: Keine Börse ist angebunden, kein Gerät wird gesteuert.
In drei Minuten mit Docker [loslegen](@/getting-started.de.md).
