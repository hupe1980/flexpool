+++
title = "Widerspricht dem aktuellen Zustand"
description = "Die Anfrage ist gültig, aber der aktuelle Zustand erlaubt sie nicht: Der Handel ist angehalten, das Day-Ahead-Gate ist vorbei, oder eine Vorhandelsprüfung ist fehlgeschlagen. Das Detail sagt, was."
[extra]
status = 409
+++

Die Anfrage ist gültig, aber der aktuelle Zustand erlaubt sie nicht: Der Handel ist angehalten, das
Day-Ahead-Gate ist vorbei, oder eine Vorhandelsprüfung ist fehlgeschlagen. `detail` nennt, was.

## Was tun

- **Angehalten** — jemand hat den Kill-Switch gedrückt; *Buch* zeigt wer und warum. Mit Begründung
  fortsetzen, sobald die Ursache behoben ist, dann neu freigeben.
- **Gate vorbei** — die Auktion für diesen Tag ist geschlossen; für ihn lässt sich nichts mehr
  freigeben.
- **Prüfung fehlgeschlagen** — die Prüfung und ihre Zahlen stehen im Detail und in *Buch*. Einen
  vorsichtigeren Plan wählen oder die Verantwortlichen der Limits fragen (`book.max_order_mw`,
  `book.max_day_buy_eur`).
- **Nicht angehalten** — Fortsetzen wurde gesendet, während der Handel läuft.
