+++
title = "Datenschutz und Löschung"
description = "Welche Daten personenbezogen sind, wie jedes Ereignis das erklärt und wie eine Löschung flexpool erreicht und wahrheitsgemäß bestätigt wird."

[extra]
seo_title = "DSGVO-Löschung über Systemgrenzen · flexpool"
+++

Die meisten Anlagen in flexpool stehen in Haushalten: ein Speicher im Keller, eine
Wärmepumpe, eine Wallbox. Die Daten nennen keine Person, aber eine Einheit mit
Marktlokation lässt sich einer zuordnen. flexpool behandelt sie entsprechend.

## Was personenbezogen ist

Ein Eigentümer mit `household = true` in der `portfolio.toml` ist eine Person:

```toml
[[owner]]
id = "haushalte"
name = "Haushaltskunden"
household = true
```

Alles über eine einzelne Einheit oder einen Zähler eines Haushalts ist personenbezogen.
Pools, Verbindungen und Großanlagen sind es nicht.

## Jedes Ereignis sagt, was es trägt

Jedes CloudEvent, das flexpool sendet, erklärt seine Einstufung (siehe [Ereignisse](@/events.de.md)):

| Was | `dataclassification` | `dataregulation` | `datacategory` |
|---|---|---|---|
| eine Meldung zu einem Pool, einer Verbindung oder einer Großanlage | `internal` | | |
| eine Meldung zu einer Einheit in einem Haushalt | `confidential` | `GDPR` | `standard` |
| ein Flexibilitätsangebot (es fasst einen Engpasspunkt zusammen) | `confidential` | | |
| eine Löschbestätigung | `confidential` | `GDPR` | `standard` |

Eingehende Ereignisse müssen ihre ebenso erklären, sonst lehnt flexpool sie ab.

## Löschung: `erasure@1`

Bittet eine Person um Löschung, löscht das System, das sie kennt (etwa das
Energiemanagement, der Vertrieb oder die Kontenführung), seine eigenen Daten und sendet
`erasure@1`. Das Ereignis nennt die Person nur über Referenzen, die die Empfänger schon
kennen. flexpool handelt nach denen, die es selbst zuordnet:

| Referenz `kind` | Abgeglichen mit |
|---|---|
| `unit` | ID, SR-ID oder TR-ID einer Anlage |
| `metering-point` | Marktlokation (MaLo) einer Anlage |

Personen, Konten und Verträge sind Zuordnungen anderer Systeme; flexpool antwortet nur für
seine eigenen.

### Was passiert

1. **Sofort:** Jede gefundene Einheit verlässt die Flexibilitätsangebote: Ein offener Entwurf,
   der sie bewegte, wird aus den übrigen Speichern neu gebaut oder zurückgezogen, wenn ohne sie
   nichts passt. Sie wird für neue Geschäfte nicht mehr verarbeitet.
2. **Solange die Einheit im Portfolio steht:** flexpool antwortet sofort `pending`, mit
   `expected_by` einen Monat später (Art. 12 Abs. 3 DSGVO): erhalten, und die Einheit wird
   nicht mehr verwendet. Das Portfolio ist eine geprüfte Datei; ein Mensch entfernt die Zeile
   der Anlage aus der `assets.csv` (und jede Scheibe davon aus der `portfolio.toml`) und
   startet flexpoold neu.
   `GET /api/v1/erasures` und der Kopf von *Flexibilität* zeigen, was wartet und welche
   Zeilen zu entfernen sind. Mit
   `erasure.pending_file` überdauert die Löschung diesen Neustart und wird beim nächsten
   Start beantwortet.
3. **Ist die Einheit fort:** flexpool sendet die endgültige `erasure@1` confirmation (`urn:open-utility-stack:erasure:1:confirmation`),
   und sie stimmt:

| flexpool hält noch | `outcome` |
|---|---|
| Angebote, die ein Abruf annahm und die die Einheit nannten, mit ihren Abrufen und Abrechnungen | `retained`: Buchungsbelege nach Art. 17 Abs. 3 lit. b DSGVO mit § 147 Abs. 1 Nr. 4, Abs. 3–4 AO, bis zum 31. Dezember acht Jahre nach dem Jahr, in dem der letzte entstand |
| nur Journaleinträge mit der Anlagen-ID | `anonymised`: Das verkettete Journal wird nie umgeschrieben, aber nichts ordnet die ID noch jemandem zu |
| nichts | `none-held` |

Ein Angebot, das kein Abruf annahm, ist kein Beleg: Die gelöschte Einheit verlässt es sofort.
Beide Antworten gehen nur an die Löschempfänger (`erasure.webhooks`, signiert mit
`erasure.webhook_secret`; nie an einen Markt), verursacht durch das Löschereignis, mit
dessen Subjekt als Subjekt; die `pending`-Antwort hat eine eigene ID, damit ein Empfänger, der
nach `source` + `id` dedupliziert, die endgültige behält. Referenzen der Art `device` werden
angenommen; flexpool hält keine. Ohne Löschempfänger wird die Bestätigung nur festgehalten.

Bis sie ankommt, wartet eine Bestätigung in `outbox/` neben dem Journal, damit ein Neustart sie nicht
verliert; das Journal selbst hält nur ihre ID, den SHA-256 ihrer Bytes und den Schlüssel des
Empfängers fest — nie das Subjekt. Hat jeder Empfänger sie, wird die Datei gelöscht.

## Einstellungen

| Schlüssel | Standard | Bedeutung |
|---|---|---|
| `erasure.consumer` | `flexpool` | Der Name dieses Systems in Bestätigungen |
| `erasure.pending_file` | — | Wo Löschungen, die auf einen Menschen warten, einen Neustart überdauern |
| `erasure.webhooks` | — | Wohin Bestätigungen gehen, durch Komma getrennt (leer: nur festgehalten) |
| `erasure.webhook_secret` | — | Standard-Webhooks-Geheimnis, das sie signiert (geheim) |
