+++
title = "Begründung"
description = "Jedes Gebot erklärbar, jede Freigabe nachrechenbar: warum ein Gebot da ist, aus den Fakten; und Nachrechnen, das eine Freigabe allein aus ihrem Journal-Eintrag neu berechnet."
+++

Ein Gebot, das niemand erklären kann, darf niemand senden. flexpool hält die Gründe bei jeder
Entscheidung fest — nicht als nachträglich geschriebene Prosa, sondern als die Fakten, aus denen sie
getroffen wurde.

## Warum?

In *Plan* hat jedes Gebot *Warum?*. Ein Absatz aus den Fakten des Servers, darunter die Quantile der
Prognose, die Spanne der Szenarien, aus der das Limit stammt, der Wasserwert, die Wirkungsgrade, der
zugehörige Plan — und die angewendeten Marktregeln, jede mit ihrer registrierten Quelle. Die Worte sind
eine Vorlage über den Zahlen; kein Modell schreibt sie.

Benannt werden die Grenzen, die greifen können: Speicher voll (90 %) oder leer (10 %), die volle
Leistung des Pools und das Tagesende mindestens so voll wie der Beginn.

## Nachrechnen

Eine Freigabe ist ein Entscheidungsdatensatz im Journal — Tag, Modell, Risiko, Stand der Prognose,
Einstellungen, eine Prüfsumme des Regelwerks und die Prüfsumme der Gebote. *Nachrechnen* in *Buch*
berechnet die Gebote allein aus diesem Eintrag neu — die Prognose zum damaligen Stand, die Einstellungen
von damals, die Regeln des Tages — und vergleicht die Prüfsumme. *Identisch* ist ein Beweis: Der Plan
ist deterministisch. Lässt sich etwas nicht reproduzieren, sagt es was: Das Regelwerk hat sich geändert
(`rules`), die Prognoseversion ist nicht mehr da (`forecast`) oder die Gebote weichen ab (`orders`). Es
verwendet nie stillschweigend die heutigen Eingaben.

## API

`GET /api/v1/plan/day-ahead/why?pool=&start=` und `GET /api/v1/book/day-ahead/replay?day=&seq=` —
beide mit der API-Authentisierung und derselben Grenze von einer Berechnung zur Zeit.
