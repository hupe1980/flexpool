+++
title = "Handelskontrollen"
description = "Jede Kontrolle zwischen Plan und Markt an einer Stelle, mit den Werten, die die Prüfungen gerade verwenden, Lücken zuerst, ein Fingerabdruck in jeder Freigabe und ein Markdown-Dokument für die Kontrolldokumentation nach REMIT Art. 5a."
+++

Was hält ein falsches Gebot auf? Das fragen die Prüferin, der neue Händler und die Compliance des
Betreibers. flexpool antwortet aus denselben Einstellungen und Regeln, mit denen es prüft, nicht
aus einem Dokument, das jemand von Hand nachzieht.

## Was REMIT verlangt

Die Verordnung (EU) 2024/1106 hat REMIT um Artikel 5a ergänzt. Wer Energiegroßhandelsprodukte
algorithmisch handelt, braucht wirksame Systeme und Risikokontrollen, meldet das seiner nationalen
Regulierungsbehörde und ACER und beschreibt der Behörde auf Verlangen seine Handelsparameter und
Grenzen, seine wichtigsten Kontrollen und wie sie getestet werden. ACER hat im offenen Brief vom
30. Juli 2024 erklärt, wie sie den Artikel liest; er folgt Artikel 17 MiFID II.

**flexpool dokumentiert, es entscheidet nicht.** Ob sein Plan, den ein Mensch prüft und freigibt,
algorithmischer Handel nach Art. 5a ist, sagen der Betreiber und seine Behörde. Die Kontrollen gelten
so oder so. Diese Seite ist das, worauf die Dokumentation des Betreibers aufbauen kann.

**Die Meldung der Gebote ist Sache des Marktplatzes.** Gebote auf einem organisierten Marktplatz meldet
dieser Marktplatz an ACER (Durchführungsverordnung 1348/2014, Art. 6 Abs. 1). flexpool führt deshalb
keine eigene Gebotsmeldung: Das [Journal](@/alarms.de.md#das-journal) hält jede Freigabe fest.

## Im Desk

*Buch* (<kbd>g</kbd> <kbd>b</kbd>) endet mit **Handelskontrollen**:

- **Lücken zuerst** — eine Kontrolle, die nicht greift, nennt, was sie schließt, z. B. *journal.path
  setzen*.
- **Die geltenden Kontrollen**, einen Klick entfernt, jede mit dem, was sie tut, ihren Einstellungen,
  wie sie jetzt sind, und den Tests in diesem Repository, die sie belegen.
- **Was der Plan wählen darf**: die Prognosemodelle, die Risikostufen und der Fingerabdruck der
  Regelwerke.
- **Als Markdown herunterladen** — dasselbe in der Sprache des Desks, bereit für die
  Kontrolldokumentation des Betreibers. Jeder Wert ist ein Code-Span, Pipes und Backticks sind
  maskiert, damit keine Einstellung die Tabelle zerreißt. Die Datei heißt nach dem Fingerabdruck:
  `flexpool-controls-<8 hex>.md`.

## Die Kontrollen

| Kontrolle | Bereich | Lücke, wenn |
|---|---|---|
| Planparameter | Algorithmus | — (`plan.round_trip_percent`, `plan.cycle_cost`, `plan.ida_min_gain_eur`) |
| Größtes Gebot | Vor dem Handel | — (`book.max_order_mw`; 0 begrenzt auf die Nennleistung des Pools) |
| Größter Tageseinkauf | Vor dem Handel | `book.max_day_buy_eur` ist 0 |
| Preisgrenzen | Vor dem Handel | kein Regelwerk deckt den Tag ab (Day-Ahead und IDA-Bereich) |
| Marktzeiteinheiten | Vor dem Handel | kein Regelwerk deckt den Tag ab |
| Gate Closure | Vor dem Handel | kein Regelwerk deckt den Tag ab (Day-Ahead- und IDA1-Gate) |
| Notaus | Notaus | — ([Buch](@/book.de.md)) |
| Freigabe durch einen Menschen | Freigabe | — (kein Agent hat ein Werkzeug dafür; siehe [Agenten](@/agents.de.md)) |
| Alarme | Überwachung | — ([Alarme](@/alarms.de.md)) |
| Benachrichtigung | Überwachung | `alarms.webhooks` ist leer |
| Journal | Aufzeichnung | `journal.path` ist leer |
| Entscheidungsprotokoll | Aufzeichnung | — ([Nachrechnen](@/explanations.de.md#nachrechnen)) |
| Zugang | Zugang | — (`auth.*`, `http.allowed_hosts`) |

Ein Geheimnis wird nie gezeigt: `auth.token_hashes` lautet `configured` oder `not set`, ebenso eine
Webhook-Liste.

## Der Fingerabdruck

Die Kontrollen haben einen Fingerabdruck: SHA-256 über Kennung, Status und Werte jeder Kontrolle und
über das, was der Plan wählen darf. Er bleibt bei jedem Lesen gleich, bis sich eine Einstellung
oder eine Regel ändert.

Jede Freigabe hält ihn im Journal fest (`controls=sha256:…`). *Nachrechnen* vergleicht ihn mit dem
jetzt geltenden: Weichen sie ab, steht *Kontrollen seit der Freigabe geändert* neben dem Ergebnis.
Das ist kein fehlgeschlagenes Nachrechnen. Die Freigabe gilt wie freigegeben, und die Dokumentation
jenes Tages ist die, die der Fingerabdruck nennt.

## API

| Methode | Pfad | Antwort |
|---|---|---|
| `GET` | `/api/v1/book/controls?day=` | `{version, sandbox, day, fingerprint, algorithm, controls[]}`, Lücken zuerst; jede Kontrolle `{id, group, status, settings[], evidence[]}` |
| `GET` | `/api/v1/book/day-ahead/replay?day=` | zusätzlich `controls_recorded`, `controls_current`, `controls_current_match` |

Das MCP-Werkzeug `get_trading_controls` liest dasselbe (Stufe `read`). Ein Agent kann die Kontrollen
erklären, aber keine ändern.

```sh
curl -s localhost:8380/api/v1/book/controls | jq '.controls[] | select(.status=="gap") | .id'
```
