+++
title = "Begründung"
description = "Jedes Gebot erklärbar, jede Freigabe nachrechenbar: warum ein Gebot da ist, aus den Fakten; was wäre, wenn eine Einstellung anders wäre; und Nachrechnen, das eine Freigabe allein aus ihrem Journal-Eintrag neu berechnet."
+++

flexpool hält die Fakten fest, aus denen jede Entscheidung getroffen wurde.

## Warum?

In *Plan* hat jedes Gebot *Warum?*. Ein Absatz aus den Fakten des Servers, darunter die Quantile der
Prognose, die Spanne der Szenarien, aus der das Limit stammt, der Wasserwert, die Wirkungsgrade, der
zugehörige Plan — und die angewendeten Marktregeln, jede mit ihrer registrierten Quelle. Die Worte sind
eine Vorlage über den Zahlen; kein Modell schreibt sie.

Benannt werden die Grenzen, die greifen können: Speicher voll (90 %) oder leer (10 %), die volle
Leistung des Pools und das Tagesende mindestens so voll wie der Beginn.

## Was wäre wenn …

Unter den Fakten bietet *Warum?* Fragen an, jede ändert eine Einstellung, die der Betrieb in der Hand
hat, und nur, wenn sie für den Pool etwas ändern kann:

| Knopf | Angeboten, wenn |
|---|---|
| *Risiko neutral*, *ausgewogen*, *vorsichtig* | immer (die zwei, mit denen der Plan nicht gemacht ist) |
| *ohne Regelreserve* | der Pool Regelreserve hält |
| *ohne Ordergrößen-Limit* | das Limit den Pool unter seiner Nennleistung hält |
| *ohne Zykluskosten* | Zykluskosten gesetzt sind |

Ein Klick rechnet den Plan dieses Pools auf seinen eigenen Szenarien mit nur dieser Änderung neu und
antwortet mit einem Satz, zwei Zahlen und einem Streifen:

> Mit Risiko neutral würde der Pool um 18:30 44,67 MW statt 45,82 MW verkaufen; erwarteter
> Erlös +76 €.

Die Zahlen sind der erwartete Erlös und die schlechtesten 10 % der Szenarien, Plan → Variante. Der
Streifen hat einen Balken je Einheit des Tages: Variante minus Plan, über der Linie mehr verkaufen oder
weniger kaufen, die gefragte Einheit umrandet. Die Antwort steht in der URL (`why=` und `wi=`) und lässt
sich weitergeben.

Auf dem *Zeitstrahl* laufen dieselben Fragen auf der echten Zeitachse: ohne Einheit nennt die Antwort
die Viertelstunde, deren Position sich am meisten ändert (`start` ist optional; die angebotenen
Änderungen je Pool stehen als `what_ifs` im Plan).

Ein Was-wäre-wenn gibt nichts frei, speichert und journalisiert nichts. *ohne Regelreserve* ist der
Energieerlös des Tages, den die gehaltene Reserve kostet, nicht ihr Gebotspreis.

## Nachrechnen

Eine Freigabe ist ein Entscheidungsdatensatz im Journal — Tag, Modell, Risiko, Stand der Prognose,
Einstellungen, eine Prüfsumme des Regelwerks und die Prüfsumme der Gebote. *Nachrechnen* in *Buch*
berechnet die Gebote allein aus diesem Eintrag neu — die Prognose zum damaligen Stand, die Einstellungen
von damals, die Regeln des Tages — und vergleicht die Prüfsumme. *Identisch* ist ein Beweis: Der Plan
ist deterministisch. Lässt sich etwas nicht reproduzieren, sagt es was: Das Regelwerk hat sich geändert
(`rules`), die Prognoseversion ist nicht mehr da (`forecast`) oder die Gebote weichen ab (`orders`). Es
verwendet nie stillschweigend die heutigen Eingaben.

## API

`GET /api/v1/plan/day-ahead/why?pool=&start=`, `GET /api/v1/plan/day-ahead/what-if?pool=&change=[&start=]`
und `GET /api/v1/book/day-ahead/replay?day=&seq=` — alle mit der API-Authentisierung und derselben
Grenze von einer Berechnung zur Zeit. Eine Änderung, die für den Pool nicht angeboten ist, wird mit
`400` und den angebotenen abgelehnt. MCP: `explain_plan_step` und `what_if_plan_step`, beide nur lesend.
