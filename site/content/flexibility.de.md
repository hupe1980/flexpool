+++
title = "Flexibilitätsmarkt"
description = "Wie flexpool einem Netzbetreiber antwortet: Aus einer Anfrage wird ein Angebot aus den Speichern hinter dem Engpass, ein Mensch versendet es, und jede Abrechnung wird nachgerechnet, bevor sie gilt."
+++

Ein Verteilnetzbetreiber (VNB), der einen Engpass erwartet, fragt Aggregatoren nach
Flexibilität: weniger Verbrauch oder mehr, in bestimmten Viertelstunden hinter einem
Engpasspunkt. flexpool ist der Aggregator. Es spricht UFTP 3.1 (das USEF Flex Trading
Protocol, das auch LF Energy Shapeshifter nutzt), so wie der Open Utility Stack es
profiliert:

| Dokument | Richtung | Inhalt |
|---|---|---|
| `flex-request@1` | VNB → flexpool | welche ISPs eine Abweichung brauchen, und wie viel |
| `flex-prognosis@1` | flexpool → VNB | die Leistung, die flexpool am Engpasspunkt den ganzen Tag erwartet: die Baseline |
| `flex-offer@1` | flexpool → VNB | was flexpool liefern kann, zu welchem Preis |
| `flex-order@1` | VNB → flexpool | welche Option der VNB kauft, und welchen Anteil davon |
| `flex-settlement@1` | VNB → flexpool | was je ISP geliefert wurde, und was es wert ist |

Ein ISP (Imbalance Settlement Period) ist eine Viertelstunde, je Tag ab 1 gezählt: Ein
normaler Tag hat 96, der Frühjahrstag 92, der Herbsttag 100. Leistung steht in ganzen Watt,
und **positiv heißt Verbrauch**: Ein Angebot von −250 000 W sind 250 kW weniger Verbrauch
(oder mehr Einspeisung) am Engpasspunkt.

## Im Desk

*Flexibilität* (`g f`) zeigt jede Anfrage als Gespräch: Anfrage, Entwurf, gesendet, Abruf,
Abrechnung. Jede Karte zeigt das erbetene Band gegen die angebotene Abweichung je
Viertelstunde, den Anteil, der passt, und warum, und das Urteil über die Abrechnung mit der
abweichenden Viertelstunde markiert.

{{ <screenshot view="flex" alt="Flexibilität: eine Anfrage über 0,2 bis 0,6 MW weniger Verbrauch von 17:00 bis 19:00, die angebotenen 0,28 MW (47 % des Erbetenen, mehr halten die Speicher nicht), das Band-Diagramm, das gesendete und abgerufene Angebot und die bei ISP 72 bestrittene Abrechnung." lang="de" /> }}

## Wo die Einheiten sitzen

Jede Anlage, die teilnimmt, nennt den Engpasspunkt, hinter dem sie sitzt, als
UFTP-Entity-Address in der optionalen Spalte `congestion_point` der `assets.csv`:

```csv
id,kind,technical_unit,owner,rated_kw,energy_kwh,malo,sr_id,tr_id,congestion_point
home-nord-00000-bat,battery,homes-nord,haushalte,8,5.8,50000000063,,,ea1.2026-11.netz-nord.example:cp-hh-nord
```

Eine Entity-Address ist `ean.<18 Ziffern>` oder `ea1.<jjjj-mm>.<domain>:<id>`. Heute bietet
flexpool aus Batteriespeichern an; andere Anlagenarten folgen, sobald die Planung ihnen einen
Fahrplan gibt.

## Von der Anfrage zum Angebot

Eine Anfrage kommt als signiertes CloudEvent an (siehe [Ereignisse](@/events.de.md)). flexpool
baut das Angebot sofort und deterministisch und hält es als **Entwurf**:

1. **Einheiten.** Jeder Speicher hinter dem Engpasspunkt wird zu einer Energiehülle für den
   Tag der Anfrage: von −Nennleistung (Entladen) bis +Nennleistung (Laden), nie unter leer,
   nie über voll, halb voll zu Beginn. Den Ladestand einer künftigen Viertelstunde kennt
   niemand, also tut das Angebot nicht so.
2. **Spielraum.** Die Hüllen werden zur Hülle des Pools summiert
   (`flexibility::pool::aggregate`); ihr Spielraum sagt je ISP, wie weit der Pool von seinem
   Plan abweichen darf.
3. **Ziel.** In jedem ISP, den die Anfrage als `requested` markiert, nimmt das Angebot die
   Abweichung innerhalb des angefragten Bands und des Spielraums, so weit von null, wie
   beides erlaubt. Ein erbetenes Band hat eine Richtung (UFTP § 3.8.2); ein Band über null
   hinweg wird mit dem ISP abgelehnt. Als `available` markierte ISPs werden nicht angeboten.
4. **Aufteilung.** Die Abweichung des Pools wird im Verhältnis ihres Spielraums auf die
   Speicher verteilt, jeder begrenzt auf die Leistung, die seine gespeicherte Energie über die
   angebotenen Viertelstunden hält, und mit `flexibility::pool::check_split` bewiesen. Halten
   die Speicher zu wenig, bietet flexpool den größten Anteil an, der passt, in 64steln, in
   ganzen Kilowatt zur Null hin gerundet. Eine Viertelstunde, deren Anteil das Band nicht
   erreicht, fällt weg, statt zu knapp angeboten zu werden; das fertige Angebot wird gegen die
   Bänder geprüft.
5. **Preis.** Die angebotene Energie zu `flex.price_eur_per_mwh`, einmal auf den Cent gerundet.

Das Angebot nennt als Baseline `dprognosis@1`: Der Plan des Pools ist die D-Prognose, gegen
die abgerechnet wird. Sendet ein Mensch das Angebot, schickt flexpool zuerst diesen Plan als
`flex-prognosis@1` für den ganzen Tag ab ISP 1, damit der Netzbetreiber ihn vor jedem Abruf hat.
Ein schon gesendeter Plan für Engpasspunkt und Tag geht nicht noch einmal hinaus; ein geänderter
geht als nächste `revision`.

```sh
curl -s localhost:8380/api/v1/flex/requests     # Anfragen und der Entwurf zu jeder
curl -s localhost:8380/api/v1/flex/offers       # Entwürfe und versendete Angebote, mit Aufteilung je Speicher
```

## Ein Mensch versendet das Angebot

Ein Angebot sagt einen Preis zu; das entscheidet ein Mensch, kein Agent:

```sh
curl -s -X POST localhost:8380/api/v1/flex/offers/<message-id>/send
```

flexpoold versendet ein Angebot nicht zweimal, nicht nach Ablauf seiner Anfrage und nicht,
wenn eine höhere Revision die Anfrage ersetzt hat. Eine Revision ist die Anfrage desselben
Netzbetreibers für denselben Engpasspunkt und Tag: Ihr Entwurf ersetzt den alten, ein schon
gesendetes Angebot bleibt an die Revision gebunden, die es beantwortet, und eine Revision, die
nicht höher ist, wird abgelehnt. Es geht an den [Markt seines Netzbetreibers](#ein-markt-je-netzbetreiber)
als `flex-offer@1`, signiert nach Standard Webhooks. Es trägt die
Kette der Anfrage als `correlationid` und `causationid` und die Spur, die die Kette begann,
als `traceparent`.

## Ein Markt je Netzbetreiber

Ein Angebot nennt einen Preis; es geht an den Netzbetreiber, der gefragt hat, und an niemanden
sonst. Jeder Markt eines Netzbetreibers steht unter seiner UFTP-Domain, mit dem Geheimnis, das
dieser Netzbetreiber ausgegeben hat:

```toml
[flex]
markets        = "netz-nord.example=https://market.netz-nord.example/api/v1/events"
market_secrets = "netz-nord.example=whsec_…"
```

Angebot und D-Prognose gehen an den Markt, dessen Domain der Empfänger des Dokuments ist — bei fms
`fmsd market` unter `POST /api/v1/events` —, signiert mit dem Geheimnis dieses Markts. Ein Dokument
für einen Netzbetreiber ohne Markt wird mit `409` abgelehnt, bevor etwas festgehalten ist; die
Antwort nennt die Domain und die zu setzenden Schlüssel, das Angebot bleibt Entwurf. *Flexibilität*
weiß es, bevor jemand klickt: Ein Entwurf für einen solchen Netzbetreiber zeigt statt *Angebot
senden* die zu setzenden Schlüssel, und jede Zeile unter *Versand* nennt den Markt, an den sie ging
(`recipient` und `market_configured` am Angebot, `audience` und `operator` an der Zustellung). `check-config`
lehnt einen Markt ohne Geheimnis, ein Geheimnis ohne Markt, zwei Märkte mit derselben URL oder
demselben Geheimnis und eine Domain ab, die keine UFTP-Domain ist. Löschbestätigungen haben eigene
Empfänger (`erasure.webhooks`), Alarme ihre (`alarms.webhooks`): Kein Empfänger sieht ein Ereignis,
das nicht für ihn ist.

## Zugestellt, wie festgehalten

Was an einen Netzbetreiber oder einen Energiemanager geht — die D-Prognose, das Angebot, eine
Löschbestätigung —, hält flexpoold vor dem Versand im [Journal](@/alarms.de.md#das-journal) fest:
seine Kennung, seinen Typ, den SHA-256 seiner Bytes und die Empfänger, jeder mit einem Schlüssel
aus seiner URL (nie die URL: sie kann ein Geheimnis tragen). Die Bytes warten in `outbox/` neben dem
Journal, bis jeder Empfänger sie hat; jede Antwort ist ebenfalls ein Journaleintrag.

- **Ein Neustart verliert nichts.** flexpoold stellt alles, was das Journal noch schuldet, mit den
  gespeicherten Bytes erneut zu und sendet keine Bytes, deren SHA-256 vom Eintrag abweicht.
- **Unter einer Kennung geht nichts zweimal hinaus.** Ein als versendet festgehaltenes Angebot
  wird nach einem Neustart abgelehnt (`409`); eine schon festgehaltene D-Prognose geht als nächste
  Revision hinaus.
- **Nichts wird verworfen.** Warten 1.000 Zustellungen, wird das Versenden abgelehnt (`503`), das
  Angebot bleibt Entwurf.
- **Ein Fehlschlag ist laut.** Nach dem letzten von acht Versuchen (etwa 7,7 Stunden) wird die
  Zustellung als fehlgeschlagen festgehalten. *Flexibilität* zählt Fehlschläge neben dem Titel und
  listet jede Zustellung unter *Versand*; *Erneut senden* hält das Ereignis wieder als geschuldet
  fest und sendet dieselben Bytes:

```sh
curl -s localhost:8380/api/v1/flex/deliveries
curl -s -X POST localhost:8380/api/v1/flex/deliveries/resend -d '{"id": 7}' -H 'content-type: application/json'
```

Das Journal enthält nie die Bytes: Eine Löschbestätigung nennt eine Person, und das Journal wird nie
umgeschrieben. Nach der Zustellung ist die Datei in `outbox/` gelöscht. `flex.markets` und
`erasure.webhooks` brauchen deshalb `journal.path`; ohne startet flexpoold nicht.

## Bestellungen

Eine Bestellung muss ein Angebot nennen, das flexpool versendet hat, und eine seiner
Optionen. Eine zweite Bestellung mit gleicher `client_reference` und anderem Inhalt wird
abgelehnt. Die Bestellung ist **unskaliert**, genau wie auf dem Draht: Leistung und Preis
sind die der Option; der Aktivierungsfaktor wirkt einmal, bei der Abrechnung.

## Abrechnungen werden nachgerechnet, nie geglaubt

Jedes `flex-settlement@1` wird über `source` + `id` dedupliziert; seine `id` muss
`<market.message_id>/<client_reference>` sein, weil eine UFTP-Nachricht mehrere Bestellungen
abrechnet. flexpool rechnet dieselbe Bestellung mit `flexibility::settle` (UFTP 3.1 § 2.6)
selbst ab, gegen die gesendete Prognose (die der Abruf nennt, oder die höchste Revision vor dem
Abruf) und die eigenen Messwerte. Das Ergebnis bildet es mit
Nachrichten-ID und Pönale des Netzbetreibers auf das Profil ab und vergleicht
`settlement_digest`:

| Ergebnis | Bedeutung |
|---|---|
| `agreed` | Beide Seiten haben dasselbe Dokument berechnet; die Digests stimmen überein |
| `disputed` | Es nennt, was sich zuerst unterscheidet: die Baseline-Methode, den ersten ISP mit abweichender Baseline-, Ist- oder bestellter Leistung, den ersten ISP, dessen gelieferte Leistung oder Fehlmenge nicht aus den eigenen Zahlen des Netzbetreibers folgt, oder ein Geldfeld |
| `unverifiable` | flexpool kann nicht nachrechnen (eine Viertelstunde ohne vollständige Messung, eine andere Baseline als die eigene D-Prognose, eine Bestellung ohne eigenes Angebot) und hält die Abrechnung an, statt sie auf Treu und Glauben anzunehmen |

Gelieferte Leistung trägt das Vorzeichen der Bestellung; die Fehlmenge ist ein nicht
negativer Betrag. Der Digest ist SHA-256 über das kanonische JSON (RFC 8785) des Dokuments
ohne sein `settlement_digest`.

```sh
curl -s localhost:8380/api/v1/flex/settlements
```

## In der Sandbox ausprobieren

Ein Szenario kann den Netzbetreiber spielen. Die Demo hat einen:

```toml
[dso]
congestion_point = "ea1.2026-11.netz-nord.example:cp-hh-nord"
request_at       = "2025-10-01T16:00:00+02:00"
isps             = [69, 76]      # 17:00–19:00
min_kw           = -600          # 200 bis 600 kW weniger Verbrauch
max_kw           = -200
dispute_isp      = 72            # diese Viertelstunde anders abrechnen
```

Zu `request_at` kommt die Anfrage; sobald Sie das Angebot senden, ruft der Netzbetreiber es
ab; eine Stunde nach der letzten abgerufenen Viertelstunde rechnet er aus gemessener Leistung
ab. Seine Ereignisse sind mit einem Geheimnis signiert, das nur im Szenariomodus existiert,
und durchlaufen dieselben Prüfungen wie die eines echten Netzbetreibers. Die Sandbox steuert
die Speicher nicht auf das Angebot (flexpool liest Geräte nur), deshalb zeigt die Abrechnung
das ganze Angebot als Fehlmenge.

## Einstellungen

| Schlüssel | Standard | Bedeutung |
|---|---|---|
| `flex.domain` | — | Unsere UFTP-Domain, Absender der Angebote (leer: keine Angebote) |
| `flex.price_eur_per_mwh` | `150` | Angebotspreis je MWh angebotener Flexibilität |
| `flex.min_activation_factor` | `1` | Kleinster Anteil, den der Netzbetreiber bestellen darf, 0 bis 1 |
| `flex.markets` | — | Der Markt jedes Netzbetreibers, `Domain=URL`, kommagetrennt; braucht `journal.path` |
| `flex.market_secrets` | — | Das Geheimnis, das jeder Netzbetreiber ausgab, `Domain=whsec_…` |
| `events.inbound_secrets` | — | Geheimnisse, die an flexpool gesendete Ereignisse signieren dürfen |

Anfragen, Entwürfe und Ergebnisse liegen im Speicher, die jüngsten 500 je Art: Ein Neustart
vergisst sie. Was versendet wurde, steht im Journal.
