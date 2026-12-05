+++
title = "Handelskontrollen"
description = "Jede Kontrolle zwischen Plan und Markt an einer Stelle, mit den Werten, die die Prüfungen gerade verwenden, Lücken zuerst, ein Fingerabdruck in jeder Freigabe und ein Markdown-Dokument für die Kontrolldokumentation nach REMIT Art. 5a."
+++

Jede Kontrolle zwischen Plan und Markt, mit den Werten, die ihre Prüfungen jetzt verwenden.

## REMIT

REMIT Art. 5a (Verordnung (EU) 2024/1106) verlangt von algorithmisch Handelnden, ihre Systeme und
Risikokontrollen zu dokumentieren. Ob ein Plan, den ein Mensch prüft und freigibt, algorithmischer
Handel ist, entscheiden der Betreiber und seine Behörde; diese Seite und ihr Download sind, worauf
diese Dokumentation aufbauen kann. Gebotsmeldungen an ACER sind Sache des Marktplatzes
(Durchführungsverordnung 1348/2014, Art. 6 Abs. 1); das [Journal](@/alarms.de.md#das-journal) hält
jede Freigabe fest.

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
| Regelleistung | Vor dem Handel | `plan.reserve_n_minus_1` ist aus, oder kein Regelwerk deckt den Tag ab (N-1, FCR-Anteil, FCR-Erbringungsdauer) |
| Größter Tageseinkauf | Vor dem Handel | `book.max_day_buy_eur` ist 0 |
| Preisgrenzen | Vor dem Handel | kein Regelwerk deckt den Tag ab (Day-Ahead, IDA-Bereich und aFRR-Arbeitspreise) |
| Marktzeiteinheiten | Vor dem Handel | kein Regelwerk deckt den Tag ab |
| Gate Closure | Vor dem Handel | kein Regelwerk deckt den Tag ab (FCR-, aFRR-, Day-Ahead- und IDA1-Gate) |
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
jetzt geltenden: Weichen sie ab, steht *Kontrollen seit der Freigabe geändert* neben dem Ergebnis. Das Nachrechnen scheitert daran
nicht.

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
