+++
title = "Meldungen"
description = "Eine Alarmphilosophie als Regeln (ISA-18.2 / EEMUA 191): eine Meldung je Ursache, Quittieren und Zurückstellen in einem fälschungssicheren Journal, die Schichtübergabe und Paging über signierte CloudEvents."
+++

Eine Meldung in flexpool ist etwas, worauf jemand handeln muss. Jede Meldungsart sagt, was passiert
ist, was folgt, wenn niemand handelt, was zu tun ist und wie schnell; alles andere ist ein Ereignis
im Verlauf.

{{ <screenshot view="alarms" alt="Meldungen: eine mittlere Meldung, „Pool Nord: Lieferung weicht vom Fahrplan ab“, mit betroffenen Anlagen, Reaktionszeit und den Knöpfen Quittieren und Zurückstellen." eager={true} lang="de" /> }}

## Meldungsarten

Arten und Zahlen sind datierte Regeln in `rules/alarms.toml` mit Verweis auf ISA-18.2 und EEMUA 191 —
geprüft wie jede andere Regel, nicht im Code versteckt.

| Meldung | Priorität | Ausgelöst nach | Erledigt nach |
|---|---|---|---|
| Pool mit weniger als 90 % seiner Nennleistung mit aktuellen Werten | ▲ hoch (Reaktion in 15 min) | 2 min | 2 min |
| Verbindung getrennt — eine Meldung für die Verbindung, ihre Anlagen als Zahl | ◆ mittel (30 min) | 30 s | 60 s |
| Anlage meldet unplausible Werte | ◆ mittel (60 min) | 60 s | 60 s |
| Anlage ohne Daten | ● niedrig (4 h) | 5 min | 60 s |
| Anlage meldet veraltete Werte | ● niedrig (4 h) | 5 min | 60 s |
| Lieferung eines Pools weicht um mehr als 10 % seiner Batterieleistung vom Fahrplan ab oder weniger als 90 % gemessen ([Lieferung](@/delivery.de.md)) | ◆ mittel (15 min) | die Viertelstunde | die erste Viertelstunde wieder innerhalb beider Grenzen |
| aFRR-Sollwert des ÜNB fehlt seit 30 s ([Echtzeit-Reserve](@/realtime.de.md)) | ▲ hoch (5 min) | sofort | sofort |
| Echtzeitkern ohne gültigen Plan | ▲ hoch (15 min) | sofort | sofort |
| Echtzeitkern meldet sich seit 30 s nicht, während aFRR vorgehalten wird | ▲ hoch (5 min) | sofort | sofort |

Was kürzer dauert als seine Verzögerung, löst nichts aus. Eine Meldung ist datiert auf den Beginn
ihrer Bedingung plus Verzögerung — auch wenn die Sandbox-Uhr springt. Anlagenmeldungen hinter einer
getrennten Verbindung werden unterdrückt: eine Ursache, eine Meldung.

## Quittieren, zurückstellen, zurückkehren

- **Quittieren** — ein Tipp. Eine quittierte Meldung verschwindet, wenn ihre Bedingung endet; eine
  unquittiert erledigte wartet als *zurückgekehrt, unquittiert*, bis jemand sie gesehen hat.
- **Zurückstellen** — mit Grund, höchstens 8 Stunden (eine Schicht). Sie kommt von selbst zurück,
  wenn die Zeit um ist und die Bedingung noch besteht.
- Jede Handlung hält fest, **wer**: den Benutzer des anmeldenden Proxys, `token:` mit dem
  Fingerabdruck des Tokens oder `local@` mit der Adresse.

## Das Journal

Jede ausgelöste und erledigte Meldung, jedes Quittieren, Zurückstellen, jede Notiz und jede Übernahme
— und jedes [Handelsereignis](@/book.de.md) (Freigabe, Rücknahme, Anhalten, Fortsetzen) und jedes
Ereignis, das der Markt einem [Empfänger schuldet](@/flexibility.de.md#zugestellt-wie-festgehalten) —
ist eine Zeile im Journal, jede per SHA-256 mit der vorigen verkettet. Es ist flexpoolds System of
Record; eine Datenbank gibt es nicht. Mit `journal.path` überlebt es Neustarts (nötig mit
`flex.markets` oder `erasure.webhooks`). Auch eine Freigabe überlebt so einen Neustart: flexpoold
stellt die letzte Freigabe jedes jüngsten Tages mit ihren Geboten und eingefrorenen Routen aus dem
Journal wieder her:

```sh
FLEXPOOL_JOURNAL_PATH=/var/lib/flexpool/journal.jsonl flexpoold
flexpool alarms verify /var/lib/flexpool/journal.jsonl   # ✓ 1,204 records, chain intact
```

Eine geänderte, entfernte, eingefügte oder vertauschte Zeile nennt `verify`, und flexpoold startet
damit nicht. In der Sandbox bleibt das Journal im Speicher.

## Übergabe

Die *Übergabe* (<kbd>g</kbd> <kbd>u</kbd>) entsteht aus dem Journal: aktive Meldungen, zurückgestellte
mit Rückkehrzeit, was in der Schicht ausgelöst und erledigt wurde, und die Notizen. Die nächste
Schicht übernimmt — festgehalten. Sie lässt sich sauber drucken.

## Paging

Hohe und mittlere Meldungen (einstellbar) gehen an Webhooks als [CloudEvents 1.0](https://cloudevents.io),
signiert nach [Standard Webhooks](https://www.standardwebhooks.com) — wie es PagerDuty, Opsgenie oder
Teams annehmen. Eine fehlgeschlagene Zustellung wird nach 5 s, 30 s, 2 min, 10 min, 30 min, 1 h, 2 h
und 4 h wiederholt; *Integrationen* zeigt jede Zustellung und kann sie erneut senden. Die Sandbox
pagt nie.

```sh
flexpool alarms secret            # gibt ein whsec_…-Geheimnis für Empfänger und Konfiguration aus
export FLEXPOOL_ALARMS_WEBHOOKS=https://events.pagerduty.example/hook
export FLEXPOOL_ALARMS_WEBHOOK_SECRET=whsec_…
export FLEXPOOL_ALARMS_DESK_URL=https://desk.example     # Pages verlinken auf die Meldung
```

Header: `webhook-id` (die Ereignis-ID; daran deduplizieren — Wiederholungen behalten sie),
`webhook-timestamp` und `webhook-signature` (`v1,` + Base64-HMAC-SHA256 von `id.timestamp.body`).
Jede Standard-Webhooks-Bibliothek prüft das. URLs müssen HTTPS sein (HTTP nur zu Loopback),
Weiterleitungen werden nicht verfolgt. Das Ereignisformat steht auf der
[englischen Seite](@/alarms.md#paging).

## Gemessen

*Meldungen* zeigt das Meldesystem gegen seine Philosophie über die letzten 24 Stunden: Meldungen je
10 Minuten gegen das Ziel von 1, die dichtesten 10 Minuten und ob das eine Flut war (10 oder mehr),
Meldungen, die länger als 24 Stunden stehen, und die häufigsten — flatternde markiert.

## API

Die Endpunkte stehen auf der [englischen Seite](@/alarms.md#api). Handlungen nehmen nur JSON an
(sonst `415`), damit keine fremde Webseite im Browser des Operators eine Meldung zum Schweigen
bringt. Entfernte Clients brauchen ein [Token](@/portfolio.de.md#wer-es-lesen-darf).
