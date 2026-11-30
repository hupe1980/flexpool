+++
title = "Datenschutz und Löschung"
description = "Welche Daten in flexpool personenbezogen sind, wie jedes Ereignis das erklärt, und wie eine Löschung in einem anderen System flexpool erreicht und wahrheitsgemäß bestätigt wird."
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
2. **Solange die Einheit im Portfolio steht:** Es wird nichts bestätigt. Das Portfolio ist
   eine geprüfte Datei; ein Mensch entfernt die Zeile der Anlage aus der `assets.csv` (und
   jede Scheibe davon aus der `portfolio.toml`) und startet flexpoold neu.
   `GET /api/v1/erasures` und der Kopf von *Flexibilität* zeigen, was wartet und welche
   Zeilen zu entfernen sind. Mit
   `erasure.pending_file` überdauert die Löschung diesen Neustart und wird beim nächsten
   Start beantwortet.
3. **Ist die Einheit fort:** flexpool sendet eine `erasure@1#/$defs/Confirmation`, die stimmt:

| flexpool hält noch | `outcome` |
|---|---|
| Angebote, die die Einheit nannten, für einen Liefertag vor weniger als acht Jahren | `retained`: Abrechnungsbelege nach Art. 17 Abs. 3 lit. b DSGVO mit § 147 Abs. 1 Nr. 4, Abs. 3 AO, bis zum Ende des achten Jahres nach dem letzten |
| nur Journaleinträge mit der Anlagen-ID | `anonymised`: Das verkettete Journal wird nie umgeschrieben, aber nichts ordnet die ID noch jemandem zu |
| nichts | `none-held` |

Die Bestätigung geht über `events.webhooks` hinaus, verursacht durch das Löschereignis, mit
dessen Subjekt als Subjekt.

## Einstellungen

| Schlüssel | Standard | Bedeutung |
|---|---|---|
| `erasure.consumer` | `flexpool` | Der Name dieses Systems in Bestätigungen |
| `erasure.pending_file` | — | Wo Löschungen, die auf einen Menschen warten, einen Neustart überdauern |
