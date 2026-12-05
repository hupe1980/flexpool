+++
title = "Regelleistung in Echtzeit"
description = "flexrtd, der Echtzeitkern: folgt dem aFRR-Sollwert des ÜNB Sekunde für Sekunde nach einem signierten Plan, den er hält, fährt auf 0, wenn der Sollwert fehlt, führt ein Sekundenarchiv und liefert weiter, wenn flexpoold ausfällt. Nur Sandbox."
+++

`flexpoold` plant den Tag und bietet die Regelleistung an. `flexrtd`, der **Echtzeitkern**, hält
den Plan des Tages, folgt dem aFRR-Sollwert des ÜNB Sekunde für Sekunde und zeichnet jede Sekunde
auf. Solange er läuft, braucht er nichts von `flexpoold`.

**Nur Sandbox.** Ohne Szenario startet `flexrtd` nicht. Er folgt einem simulierten ÜNB-Verlauf und
steuert simulierte Batterien; eine Leitung zu einem echten ÜNB oder einen Befehlsweg zu echten
Anlagen hat er nicht.

## Starten

```sh
just demo                       # flexpoold auf :8380, drei flexrtd-Knoten auf :8390–:8392, frische Schlüssel
```

Die Demo startet `flexpoold` und eine Gruppe aus drei Kernen. Ein einmaliger Dienst `keys` erzeugt die Schlüsselpaare
(`flexrtd pair`) und behält sie in einem Volume; `docker compose -f deploy/compose.yaml down -v` vergisst sie. Die Uhr des
Kerns steht auf **20:05 am 2. Oktober**, bis er einen Plan hält. Seine Seite sagt, dass er wartet.

1. Im Desk ([localhost:8380](http://localhost:8380)) im *Buch* (<kbd>g</kbd> <kbd>b</kbd>) die
   Regelleistungsgebote vor dem aFRR-Gate um 09:00 am 1. Oktober freigeben.
2. Mit <kbd>n</kbd> weiter, bis die aFRR-Ergebnisse da sind. Binnen zehn Sekunden holt der Kern
   seinen Plan ab, und seine Uhr läuft.
3. Fünf Minuten später, um 20:10, beginnt die ÜNB-Lücke des Szenarios: der Kern fährt auf 0, und
   die Karte *Regelleistung in Echtzeit* im Desk und die Seite des Kerns
   ([localhost:8390](http://localhost:8390)) sagen beide: ÜNB anrufen.
4. Den führenden Knoten anhalten: `docker compose -f deploy/compose.yaml stop flexrtd-1`. Binnen etwa vier Sekunden führt
   Knoten 2 oder 3, mit demselben Plan, derselben Sekunde und denselben Modi; die Karte im Desk
   nennt ihn. `docker compose -f deploy/compose.yaml start flexrtd-1` holt Knoten 1 als Bereitschaft zurück.

Aus dem Quellcode, jeder Dienst in seinem eigenen Terminal mit demselben `export`:

```sh
cargo run -p flexrtd -- pair     # .demo/flexpoold.toml und .demo/flexrtd.toml, Modus 0600
export FLEXPOOL_SANDBOX_SCENARIO=examples/scenarios/demo.toml FLEXPOOL_PORTFOLIO_DIR=examples/portfolios/demo
FLEXPOOL_DESK_DIR=web/desk/dist cargo run -p flexpoold -- --config .demo/flexpoold.toml   # :8380
FLEXPOOL_SANDBOX_START=2025-10-02T20:05:00+02:00 cargo run -p flexrtd -- --config .demo/flexrtd.toml  # :8390
```

[`flexrtd.example.toml`](https://github.com/hupe1980/flexpool/blob/main/flexrtd.example.toml) nennt
jede Einstellung. Der Kern braucht eine eigene Kopie des Portfolios, das Szenario und seine beiden
Schlüssel. Seine Uhr beginnt am Anfang des Liefertags des Szenarios oder bei `sandbox.start`, sobald
er seinen ersten Plan hält, und läuft dann in Echtzeit.

## Jede Sekunde

Für jede Regelreservegruppe mit aFRR:

1. Der Kern nimmt den Sollwert des ÜNB, begrenzt auf die für die Viertelstunde bezuschlagte
   Reserve.
2. Er teilt ihn nach Bemessungsleistung auf die Batterien der Gruppe auf, zusätzlich zum
   Arbeitspunkt jeder Batterie aus dem Plan. Fällt eine Batterie aus, übernehmen die anderen ihren
   Anteil.
3. Jede Batterie bekommt einen Sollwert in ganzen kW.
4. Er misst die tatsächlich erbrachte Reserve und beurteilt sie am Korridor der PQ-Bedingungen:
   erlaubt 5 % des Zuschlags, akzeptabel 10 %, ein neuer Sollwert binnen 300 s erreicht.

Am Ende jeder Viertelstunde sagt er, ob sie bestanden ist: mindestens 95 % ihrer Sekunden im
erlaubten Band. Er nennt auch ihre aFRR-Arbeit auf die Wh genau, positiv und negativ getrennt, so wie
der ÜNB sie abrechnet:

- **angefordert** — der Sollwert des ÜNB, über die Sekunden summiert;
- **erbracht** — die gemessene Reserve;
- **anerkannt** — die gemessene Reserve im Akzeptanzkanal: von null bis zum Sollwert plus der
  akzeptablen Toleranz (10 % des Zuschlags), in Richtung des Sollwerts. Was darüber hinaus oder gegen
  den Sollwert geliefert wird, ist nicht anerkannt und bleibt als Ungleichgewicht im Bilanzkreis.

Der Leader journalisiert jede abgeschlossene Viertelstunde einmal (`quarter-closed`); jeder Knoten
wendet sie an, sodass auch nach einer Übernahme dieselben Viertelstunden gemeldet werden. Berichte
tragen die Viertelstunden der letzten 36 Stunden, und `flexpoold` bucht die anerkannte Arbeit in den
Fahrplan des Pools ([Lieferung](@/delivery.de.md)). Das Geld ist die Abrechnung des ÜNB (der höhere von
Gebotspreis und PICASSO-Preis) und wird hier nicht berechnet.

## Wenn der Sollwert fehlt

Kommt länger als 30 Sekunden kein Sollwert (`rt.setpoint_timeout_secs`, höchstens 30), fährt der
Kern die Reserve der Gruppe auf 0. Er fährt mit dem Zuschlag je 300 Sekunden, nie als Sprung.
`flexpoold` löst den P1-Alarm *aFRR-Sollwert des ÜNB fehlt* aus, und der Desk sagt: ÜNB anrufen.

Auf telefonische Anweisung des ÜNB (PQ-Bedingungen 3.2.1) darf eine Person einen **manuellen
Sollwert** setzen. Die Seite des Kerns verweist auf ein eigenes Formular, das sich nicht neu lädt:
nichts Getipptes geht verloren, während der ÜNB am Telefon ist. Das Formular zeigt die jetzt
gehaltene Reserve. Ein abgelehnter Sollwert kommt mit dem Getippten und dem Grund zurück.

- Er braucht eine Anmeldung und einen Grund, etwa wessen Anweisung, wann.
- Er muss innerhalb der jetzt gehaltenen Reserve liegen.
- Er wird abgelehnt, solange der Sollwert des ÜNB da ist: der ÜNB hat immer Vorrang.
- Er endet von selbst, wenn der Sollwert zurückkommt.

Jeder Schritt steht mit Namen im Journal.

Das Demo-Szenario hat eine solche Lücke (`[[tso_gap]]`): RG Nord 1 verliert den Sollwert am
2. Oktober von 20:10:00 bis 20:10:45, im bezuschlagten Abendblock (negative aFRR ab 20:00).

## Wenn ein Kern fehlt

Der Kern läuft als **Gruppe**: ein Knoten je Standort und ein kleiner dritter, jeder mit seiner
eigenen Kopie des Journals (Raft aus factlog). Ein Knoten führt. Nur er holt Pläne ab, schreibt ins
Journal, berichtet und nimmt einen manuellen Sollwert an; eine Bereitschaft lehnt ihn ab und nennt
den führenden Knoten. Jeder Knoten wendet an, was die Gruppe bestätigt hat, und fährt dieselbe
Schleife auf demselben Plan. Eine Bereitschaft steht also auf der Sekunde des führenden Knotens,
nicht dahinter.

Hält der führende Knoten an oder ist er abgeschnitten, führt er nicht mehr, sobald seine Frist
abläuft (zwei Sekunden ohne Mehrheit), und erst dann stimmen die anderen ab: es gibt nie zwei
führende Knoten zugleich. Die Übernahme dauert 3 bis 4 Sekunden (der ÜNB erlaubt 20). Der neue führende Knoten schreibt ins Journal, dass
er übernommen hat. Ein Knoten, der zurückkommt oder neu startet, holt erst bei der Gruppe auf,
bevor er wieder führt.

Eine Dreiergruppe, die einen Knoten verloren hat, bestätigt weiter, hat aber keine Reserve: ein
weiterer Ausfall, und kein Knoten führt. Die Seite des führenden Knotens und die Karte im Desk
sagen das.

Ein einzelner Knoten ist eine Gruppe aus einem: ohne `cluster.peers` gibt es nichts einzustellen.

Um einen Knoten zu ersetzen, dessen Maschine ausgefallen ist, an seiner Stelle eine neue
Knotennummer in `cluster.peers` auf jedem Knoten nennen, den neuen Knoten starten und die anderen
nacheinander neu starten. Der führende Knoten ändert die Gruppe; der neue holt auf, bevor er
abstimmt. Bis die Gruppe passt, sagt die Seite jedes Knotens, dass sein `cluster.peers` und die
Mitglieder der Gruppe abweichen. Ein Knoten, dessen Verzeichnis verloren ist, kommt ebenso zurück,
unter einer neuen Nummer: er hat vergessen, wie er abgestimmt hat.

```toml
[cluster]
node   = 1                                       # die Nummer dieses Knotens
listen = "0.0.0.0:8490"                          # wo die anderen ihn erreichen
peers  = "1=https://a:8490,2=https://b:8490,3=https://c:8490"
```

Die Frist setzt voraus, dass die Uhren der Knoten gleich schnell laufen, nicht dass sie dieselbe
Zeit zeigen.

## Wenn flexpoold fehlt

Der Kern liefert weiter nach dem Plan, den er hält. Der Plan steht in seinem eigenen Journal, ein
Neustart setzt ihn also ohne `flexpoold` fort. Jeder Plan trägt seine Gültigkeit: nach ihrem Ende
gehen Reserve und Arbeitspunkte auf 0. `flexpoold` löst *Echtzeitkern ohne gültigen Plan* aus, wenn das
bei bezuschlagter Reserve geschieht. Bleiben die Berichte des Kerns 30 Sekunden aus, löst es
*Echtzeitkern … meldet sich nicht* aus. Alle drei sind P1.

## Wem der Kern traut

Der Planer liegt außerhalb der Zone des Kerns, ein Plan muss sich also ausweisen. Der Kern lehnt
einen Plan ab, behält den, den er hält, und schreibt den Grund ins Journal, wenn der Plan:

- sich nicht gegen `planning.public_key` prüfen lässt (Ed25519 über die genauen Bytes, im Kontext
  `flexpool.rt.plan.v1`; ein Bericht wird im Kontext `flexpool.rt.report.v1` signiert, keiner geht
  also als der andere durch),
- älter ist als der gehaltene Plan des Tages, oder gleich alt und anders,
- eine Regelreservegruppe oder Batterie nennt, die das eigene Portfolio des Kerns nicht kennt,
- einer Batterie mehr als ihre Bemessungsleistung gibt oder einer Gruppe mehr Reserve als ihre
  Batterien.

Der Kern öffnet jede Verbindung zu `flexpoold` selbst: er holt Pläne ab und schickt seine Berichte.
Außer dem Browser seines Betreibers und den anderen Knoten seiner Gruppe verbindet sich nichts mit
ihm. Die Nachricht eines Knotens an einen anderen ist mit dem Schlüssel des Kerns im Kontext
`flexpool.rt.cluster.v1` signiert und nennt Absender, Empfänger und Sendezeit: ein Knoten gibt sie
nur weiter, wenn sie sich prüfen lässt, für ihn bestimmt ist, von einem Mitglied kommt und weniger
als 10 Sekunden von seiner eigenen Uhr abweicht. Andere Knoten sind `https://` oder `http://` auf
Loopback. Seine Seiten führen kein Skript aus, laden
nichts von anderswo, senden nur an sich selbst und lassen sich nicht einrahmen
(`Content-Security-Policy`, `X-Frame-Options: DENY`). Ein Formular oder ein Klick auf einer anderen
Seite wird nie zu einem manuellen Sollwert, auch nicht für einen angemeldeten Betreiber. Seine Berichte signiert er mit seinem
eigenen Schlüssel. `flexpoold` lehnt einen ab, der sich nicht prüfen lässt oder nicht neuer ist als
der letzte.

## Was bleibt

- **Das Journal des Kerns** (`journal.dir`): jeder angenommene oder abgelehnte Plan, jeder verlorene
  und zurückgekehrte Sollwert, jeder manuelle Sollwert, jeder abgeschlossene Tag. Jeder Eintrag ist
  signiert und verkettet.
- **Das Sekundenarchiv** (`archive.dir`): eine CSV je Regelreservegruppe und Liefertag, nach den
  Datenkonventionen der PQ-Bedingungen (UTC, Einspeisung positiv, MW mit drei Nachkommastellen,
  Status ON/OFF): Sollwert des ÜNB, Sollwert, Korridor, Arbeitspunkt, gemessene Reserve und eine
  Spalte je technischer Einheit, nie je Batterie. Schließt ein Tag, geht der SHA-256 der Datei ins
  Journal. Ein geändertes Byte passt nicht mehr. Die PQ-Bedingungen verlangen sechs Wochen; ältere
  Tage zu löschen ist Sache der Aufbewahrung des Betreibers.

## Im Desk

Ist `rt.core_public_key` gesetzt, hat das *Buch* (<kbd>g</kbd> <kbd>b</kbd>) die Karte
*Regelleistung in Echtzeit*. Je Regelreservegruppe zeigt sie den Modus in Worten, die gehaltene
Reserve, wie lange der Plan reicht, die letzten fünfzehn Minuten (Korridor, Sollwert, gemessene
Reserve und Sollwert des ÜNB) und das Urteil über die letzte Viertelstunde mit ihrer aFRR-Arbeit:
angefordert, erbracht, anerkannt. Sie zeigt nur an: es gibt
keinen Knopf, der etwas steuert. Wird der Kern stumm, sagt die Karte, dass sein Zustand von hier aus
unbekannt ist.

Die eigene Seite des Kerns, `http://127.0.0.1:8390`, zeigt dasselbe je Sekunde, auf Deutsch oder
Englisch. Dort wird auch der manuelle Sollwert gesetzt.

## API

`flexpoold`:

| Methode | Pfad | Antwort |
|---|---|---|
| `GET` | `/api/v1/rt` | Die Echtzeitebene, wie die letzten Berichte sie zeigen (MCP `get_realtime`, lesend) |
| `GET` | `/api/v1/rt/plan?day=` | Der signierte Plan; `x-flexpool-signature` ist seine Ed25519-Signatur. `404` ohne Regelleistungsfreigabe. Kein MCP-Werkzeug |
| `POST` | `/api/v1/rt/reports` | Ein signierter Bericht des Kerns: `204`, `401` wenn er sich nicht prüfen lässt, `409` wenn er nicht neuer ist. Kein MCP-Werkzeug |

`flexrtd` (hinter seiner eigenen Anmeldung):

| Methode | Pfad | Antwort |
|---|---|---|
| `GET` | `/` | Die Statusseite (`?lang=de` oder `en`) |
| `GET` | `/status.json` | Dasselbe als JSON |
| `GET` | `/manual?group=` | Das Formular für den manuellen Sollwert einer Regelreservegruppe |
| `POST` | `/manual` | `{group, mw, reason}` → `204`; `409` bei Ablehnung, mit Grund (`standby` auf einem Knoten, der nicht führt) |
| `POST` | `/manual/end` | `{group}` → `204` |
| `GET` | `/healthz` | Lebenszeichen; `flexrtd health` prüft es |
| `POST` | `/raft` auf `cluster.listen` | Eine signierte Nachricht eines anderen Knotens der Gruppe: `401`, wenn sie sich nicht prüfen lässt, `400`, wenn sie nicht an diesen Knoten geht oder veraltet ist. Ohne Anmeldung: die Signatur ist die Authentisierung |

Der Kern hat keinen MCP-Endpunkt. Kein Agent erreicht den Steuerpfad.
