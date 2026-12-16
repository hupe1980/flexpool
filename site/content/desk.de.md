+++
title = "Desk"
description = "Die Arbeitsfläche der Leitwarte für Prognose, Plan, Buch, Flexibilität und Meldungen: ruhig im Normalfall, laut bei Abweichung."

[extra]
seo_title = "Leitstand für ein virtuelles Kraftwerk · flexpool"
+++

`flexpoold` liefert die Desk unter `/` aus, wenn `desk.dir` auf eine gebaute Desk zeigt — das
Container-Image tut das von Haus aus: nach `just demo` unter [localhost:8380](http://localhost:8380).

## Lage

{{ <screenshot view="overview" alt="Lage: die offene Meldung, die Verbindung zu flexpoold, das Sandbox-Szenario, das nächste Gate mit Restzeit, der Preis jetzt mit Tief und Hoch des Tages sowie Einspeisung, Bezug und gespeicherte Energie des Portfolios." dark={true} eager={true} lang="de" /> }}

Was jetzt zählt, in fünf Sekunden lesbar: ob flexpoold erreichbar ist, in welchem Modus, das nächste
Gate mit Restzeit und der Day-Ahead-Tag: der Preis jetzt, Tief und Hoch mit Uhrzeit, der Tag als
Stufenlinie, oder wann die Preise erscheinen. Jeder Wert zeigt sein Alter; ältere
Werte oder Werte bei getrennter Verbindung erscheinen als veraltet, nie als aktuell.

## Zeitstrahl

{{ <screenshot view="timeline" alt="Zeitstrahl: die Preise des Tages im Fächer der zentralen Prognoseintervalle, die Gates als Marker und die Jetzt-Linie; darunter die geplante Position von Pool Nord mit dem für Regelreserve vorgehaltenen Spielraum, ihr Ladestand und Was-wäre-wenn-Knöpfe auf derselben Achse; eine Tabelle, die die Prognosemodelle bewertet." lang="de" /> }}

Der nachgespielte Tag auf einer Zeitachse in Berliner Zeit: Day-Ahead-Preise als Stufenlinie,
gestrichelte Marken an jedem Gate, die Jetzt-Linie an der Testuhr. Vor der Veröffentlichung sagt der
Zeitstrahl, wann die Preise bekannt werden. Unter den Preisen liegt der Fächer der
[Prognose](@/forecast.de.md) — die 80-, 60-, 40- und 20-%-Intervalle, der Median gestrichelt —, schon vor der
Veröffentlichung; danach sagt ein Satz, wie gut sie war.

Unter den Preisen, auf derselben Achse und mit demselben Cursor, liegt die **Position** eines Pools:
was der Plan je Viertelstunde verkauft (nach oben) und kauft (nach unten), der Ladestand beim
Darüberfahren; den Pool wählst du dort (`?pool=`). Feine Linien markieren die Nennleistung; wo der
Pool Regelreserve hält, zeigt ein Band am Rand den Teil, der dem Netzbetreiber zugesagt ist, und die
Position des Plans bleibt sichtbar im Rest. Darunter der geplante Ladestand zwischen den Grenzen
10 % und 90 %. Daneben die *Was wäre wenn …*-Knöpfe des Pools,
dieselben wie in *Warum?*: gedrückt, liegt die Variante gestrichelt über dem Plan, eine Spur aus
Balken zeigt Variante minus Plan, und ein Satz nennt die Viertelstunde, die sich am meisten ändert,
den erwarteten Erlös und die schlechtesten 10 % (`?wi=`). Ein Was-wäre-wenn ist eine Frage, nie ein
Plan. Darunter: die Prognosetabelle, die alle Modelle der
letzten 14 Tage vergleicht und sagt, ob eines wirklich besser ist (dort wählbar; `?model=` in der URL) und Preise und Quantile als Tabelle.

## Plan

{{ <screenshot view="plan" alt="Plan für Pool Nord: Papierergebnis gegen perfekte Voraussicht, erwarteter Erlös mit Spanne und schlechtesten 10 %, ein Satz zu den Lade- und Entladefenstern und Diagramme für Preis, Leistung und Ladezustand." lang="de" /> }}

Je Batteriepool: erwarteter Erlös mit Spanne und schlechtesten 10 %, ein Satz, warum (Lade- und
Entladefenster gegen den Wasserwert), drei übereinanderliegende Charts — Preis, Leistung, Ladezustand —
und die Gebote als Tabelle. Risiko und Prognosemodell stehen in der URL; nach der Veröffentlichung
zeigt jeder Pool, was er gegen perfekte Voraussicht erzielt hat. Siehe [Plan](@/plan.de.md).

## Buch

{{ <screenshot view="book" alt="Buch während der Lieferung: die drei Intraday-Auktionen freigegeben, die Position je Pool und Auktion und ein ausgefallener Speicher in Pool Nord mit Kaufvorschlägen für die nächste Stunde." lang="de" /> }}

Die Vorhandelsprüfungen des gewählten Plans, die Freigabe mit Prüfsumme, der Kill-Switch (ein rotes Band
auf jeder Ansicht, solange angehalten) und nach der Auktion die Positionen je Pool, wohin jeder Fahrplan
geht, die CSV und die Nominierung; während der Lieferung der Fahrplan gegen das, was die Batterien geliefert haben
([Lieferung](@/delivery.de.md)). Siehe [Buch](@/book.de.md).

## Flexibilität

Anfragen von Netzbetreibern, je eine Karte: die Anfrage, der Angebotsentwurf mit dem Anteil,
der passt, und warum, das erbetene Band gegen das Angebot je Viertelstunde, *Angebot senden …*
mit einem Dialog, der sagt, was zugesagt wird, der Abruf und das Urteil über die Abrechnung mit
der abweichenden Viertelstunde markiert. Löschungen, die auf einen Menschen warten, stehen oben.
Siehe [Flexibilitätsmarkt](@/flexibility.de.md).

{{ <screenshot view="flex" alt="Flexibilität: eine Anfrage von 17:00 bis 19:00, die angebotenen 0,28 MW, das Band-Diagramm, das gesendete und abgerufene Angebot und die bei ISP 72 bestrittene Abrechnung." lang="de" /> }}

## Präqualifikation

Der Betriebstest des ÜNB für FCR und aFRR, geprobt in der Sandbox: das Formular mit dem Höchsten,
das der Speicher zulässt, das Ergebnis mit der ersten Verfehlung in Worten, der Doppelhöcker mit
den Bändern jeder Phase (ein Klick zeigt eine Phase sekundengenau), die neun Phasen, die Prüfungen
des Speichers und der Nachweis. Oben das Portfolio gegen die KRITIS-Schwellenwerte. Siehe
[Präqualifikation](@/pq.de.md).

{{ <screenshot view="pq" alt="Präqualifikation: der KRITIS-Balken, das Formular und ein bestandener FCR-Probelauf über 36 MW." lang="de" /> }}

## Anlagen

{{ <screenshot view="assets" alt="Anlagen: die zwei Pools mit Leistung und Energie und eine durchsuchbare Tabelle aus Speichern, Wärmepumpen, Ladepunkten und PV-Anlagen mit dem Status ihres letzten Werts." lang="de" /> }}

Das [Portfolio](@/portfolio.de.md) als Liste: Summen je Pool, Filter für Pool und Art, ein Suchfeld für
ID, MaLo, SR-ID und TR-ID. Eine Anlage öffnet ihr Detail — technische Einheit, Reservegruppe,
Eigentümer, Anteile — und die URL nennt sie. Ohne Portfolio sagt die Ansicht, wie man eins
einrichtet.

Oben im Detail steht, was die Anlage gerade tut: Leistung mit Richtung, Ladezustand, Alter und
Qualität des Werts und der bisherige Tag als ein Balken je Viertelstunde. Die Liste filtert auch nach
Qualität; die Lage-Kachel nennt Einspeisung, Bezug, gespeicherte Energie und wie viele Anlagen in
den Summen stecken.

## Meldungen

{{ <screenshot view="alarms" alt="Meldungen: eine mittlere Meldung, „Pool Nord: Lieferung weicht vom Fahrplan ab“, mit betroffenen Anlagen, Reaktionszeit und den Knöpfen Quittieren und Zurückstellen." lang="de" /> }}

Was Aufmerksamkeit braucht, eine Ursache nach der anderen — höchste Priorität zuerst, Priorität als
Form und Wort (▲ hoch, ◆ mittel, ● niedrig), nie nur Farbe. Quittieren ist ein Tipp; aufgeklappt
stehen Was tun, Ursache, Folge und Reaktionszeit. Zurückstellen verlangt Grund und Dauer (höchstens
eine Schicht), die Meldung kehrt von selbst zurück. In einer Flut klappen niedrige Meldungen zu. Eine
Leiste zeigt das Meldesystem gegen seine Ziele. Das Abzeichen in der Navigation zählt unquittierte
hohe und mittlere Meldungen; *Ton an* spielt bei neuen einen kurzen Ton. Läuft auf dem Telefon: ein
Page verlinkt direkt auf seine Meldung. Siehe [Meldungen](@/alarms.de.md).

## Übergabe

Die Schichtübergabe aus dem Journal: aktive und zurückgestellte Meldungen, was in der Schicht
ausgelöst und erledigt wurde, Notizen und die Übernahme der nächsten Schicht. Druckbar.

## Integrationen

{{ <screenshot view="integrations" alt="Integrationen: der Sandbox-Simulator, verbunden, mit seinen letzten Störungsmeldungen, und die ausgehende Alarmierung, die nicht eingerichtet ist." lang="de" /> }}

Jede Verbindung zu Geräten: Protokoll und Adresse, verbunden oder getrennt und seit wann, Alter des
letzten Werts, Zähler und die letzten Meldungen — „Anlage oder Leitung?“ beantwortet sich ohne
Logdatei. Eine getrennte Verbindung steht oben. In der Sandbox ist der Simulator die eine Verbindung,
die Störungen des Szenarios sind seine Meldungen. *Ausgehend* listet jede Zustellung an Webhooks mit
Status und Versuchen und sendet erneut. Siehe [Telemetrie](@/telemetry.de.md).

## Tastatur

<kbd>g</kbd> <kbd>l</kbd> Lage · <kbd>g</kbd> <kbd>z</kbd> Zeitstrahl · <kbd>g</kbd> <kbd>p</kbd> Plan · <kbd>g</kbd> <kbd>b</kbd> Buch · <kbd>g</kbd> <kbd>f</kbd> Flexibilität · <kbd>g</kbd> <kbd>q</kbd> Präqualifikation · <kbd>g</kbd> <kbd>a</kbd> Anlagen · <kbd>g</kbd> <kbd>m</kbd> Meldungen · <kbd>g</kbd> <kbd>u</kbd> Übergabe · <kbd>g</kbd> <kbd>i</kbd> Integrationen ·
<kbd>/</kbd> Anlagen suchen · <kbd>n</kbd> nächstes Gate · <kbd>t</kbd> Darstellung ·
<kbd>?</kbd> Übersicht. Kürzel greifen nie in Formularfeldern und lassen sich in der Übersicht
abschalten. Ansicht, Tag, Sprache, Filter und die gewählte Anlage stehen in der URL.

## Entwickeln

`just dev-ui` startet die Desk auf aufgezeichneten Daten ohne Backend; `just desk` und `just desk-e2e`
prüfen sie, die End-to-End-Tests mit Playwright und axe in hell und dunkel. `just screenshots` nimmt die Bilder
dieser Seiten aus der Demo auf.

## Sicherheit

Antworten der Desk tragen eine Content-Security-Policy, die Skripte nur vom Daemon selbst erlaubt und
Einbetten verbietet, dazu `X-Frame-Options: DENY`, `X-Content-Type-Options: nosniff` und
`Referrer-Policy: no-referrer`. Text vom Daemon wird immer als Text dargestellt. Der Uhr-Endpunkt
nimmt nur JSON an, und keine Antwort erlaubt fremde Ursprünge: Eine andere offene Website kann die
Uhr nicht verstellen.
