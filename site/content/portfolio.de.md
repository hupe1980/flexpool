+++
title = "Portfolio"
description = "Eigentümer, Pools, Reservegruppen, technische Einheiten und Anlagen in einer TOML-Datei und einer CSV, Zeile für Zeile geprüft."

[extra]
seo_title = "Speicher-Portfolio als Code · flexpool"
+++

Das Portfolio sind zwei Dateien in einem Verzeichnis, versioniert neben den Regeln:
`portfolio.toml` für die Struktur und `assets.csv` für die Anlagen — tausende Zeilen sind kein
Problem. Der Daemon liest sie beim Start; ein fehlerhaftes Portfolio hält ihn an und nennt jedes
Problem.

```text
Eigentümer ─┐
Pool ───────┼─ Reservegruppe ─ technische Einheit ─ Anlage ─ Anteil
            └───────────────── technische Einheit
```

```toml
# portfolio.toml
[[owner]]
id = "stadtwerke-nord"
name = "Stadtwerke Nord"

[[owner]]
id = "haushalte"
name = "Haushaltskunden"
household = true             # optional: a person; their units are personal data

[[pool]]
id = "nord"
name = "Pool Nord"

[pool.fahrplan]               # optional: where the pool's Fahrplan is nominated
balance_group = "11X…"        # the pool's Bilanzkreis: sends the schedule, delivers when selling
counterparty = "11X…"         # receives when selling, delivers when buying
control_area = "10Y…"         # the control area
tso = "10X…"                  # the TSO, the schedule's receiver
tso_mp_id = "99…"             # the TSO's market-partner id (AS4)
submitter = "99…"             # optional: who transmits it over AS4 (you or your service provider)

[[reserve_group]]
id = "nord-rg1"
pool = "nord"
name = "RG Nord 1"
products = ["fcr", "afrr"]   # optional: wofür die Gruppe präqualifiziert ist, Standard beide

[[technical_unit]]
id = "bess-hamburg"
pool = "nord"
reserve_group = "nord-rg1"   # optional
name = "BESS Hamburg"
tr_id = "D…"                  # optional, Prüfziffer wird geprüft

[[slice]]                     # optional: eine Anlage auf Eigentümer aufteilen
id = "bess-hamburg-1-trader"
asset = "bess-hamburg-1"
owner = "stadtwerke-nord"
power_share = "0.5"
energy_share = "0.5"
```

```csv
id,kind,technical_unit,owner,rated_kw,energy_kwh,malo,sr_id,tr_id,congestion_point
bess-hamburg-1,battery,bess-hamburg,stadtwerke-nord,20000,40000,50000000013,C0000000011,,
home-nord-00000-bat,battery,homes-nord,haushalte,8,5.8,50000000063,,,ea1.2026-11.netz-nord.example:cp-hh-nord
```

`kind` ist eins von `battery`, `pv`, `wind`, `heat-pump`, `ev-charger`, `chp`, `load`. Zahlen sind
schlichte Dezimalzahlen (`20000`, `0.5`): keine Exponenten, keine Tausendertrenner. MaLo, SR-ID und
TR-ID werden samt Prüfziffer geprüft. Eine Anlage ohne Anteile gehört ganz ihrem Eigentümer.
`[pool.fahrplan]` wird so geprüft, wie mako prüft: jeder EIC-Code mit Prüfzeichen und Objekttyp (`X`
oder `Y` für die Bilanzkreise, `X` für den ÜNB, `Y` für die Regelzone), die MP-IDs mit Prüfziffer;
die beiden Bilanzkreise müssen verschieden sein, keiner darf die Regelzone sein, und `submitter` kann
nicht die MP-ID des ÜNB sein. Ein `sender` gibt es nicht: Die ÜNB tragen als Sender den Bilanzkreis ein,
für den der Fahrplan gesendet wird ([Fahrplananmeldung v4.6, Anlage A.2.1.1 f](https://www.netztransparenz.de/de-de/Systemdienstleistungen/Betriebsfuehrung/Fahrplanmanagement)),
also sendet `balance_group`; eine Route, die noch einen `sender` nennt, wird abgelehnt. Ein
Dienstleister, der Ihre Fahrpläne übermittelt, ist der `submitter`: die AS4-Identität, nie der Sender
des Dokuments. Ein Pool ohne Route kann nicht nominiert werden
([Buch](@/book.de.md#der-fahrplan)).
Die Spalte `congestion_point` ist optional: die UFTP-Entity-Address, hinter der eine Anlage sitzt,
für den [Flexibilitätsmarkt](@/flexibility.de.md). Ein Eigentümer mit `household = true` ist eine
Person; alles über eine seiner Einheiten ist personenbezogen ([Datenschutz](@/privacy.de.md)).

## Prüfen, zusammenfassen, erzeugen

```sh
flexpool portfolio check examples/portfolios/demo      # Exit 0, oder 2 mit Datei:Zeile:Spalte je Problem
flexpool portfolio summary examples/portfolios/demo    # Pools, Arten, MW, MWh
flexpool portfolio demo /tmp/pf --assets 5000 --seed 7
```

{{ <screenshot view="assets" alt="Anlagen: die zwei Pools mit Leistung und Energie und eine durchsuchbare Tabelle aus Speichern, Wärmepumpen, Ladepunkten und PV-Anlagen mit dem Status ihres letzten Werts." lang="de" /> }}

## Ausliefern

`portfolio.dir` (oder `FLEXPOOL_PORTFOLIO_DIR`) setzen. Die API erhält
[`/api/v1/portfolio` und `/api/v1/assets`](@/api.de.md#portfolio), der [Desk](@/desk.de.md) die Ansicht
*Anlagen*: nach Pool und Art filtern, nach ID, MaLo, SR-ID oder TR-ID suchen (`/`), eine Anlage
öffnen und ihre technische Einheit, Reservegruppe, Eigentümer und Anteile sehen. Jede Ansicht ist
ein Link.

## Wer es lesen darf

Anlagendaten sind nicht öffentlich. Gegenstellen in `auth.trusted_networks` (Standard: Loopback)
gelten als vertrauenswürdig; alle anderen brauchen ein Bearer-Token oder den Identitäts-Header
eines vertrauenswürdigen Proxys — sonst [`401 unauthorized`](@/problems/unauthorized.de.md).

```sh
flexpool token new
# token (give to the client, shown once):
#   3f9c…
# configuration (only the hash is stored; separate several with commas):
#   [auth]
#   token_hashes = "a41e…"
curl -H "Authorization: Bearer 3f9c…" https://flexpool.example/api/v1/portfolio
```

Ohne Token-Hashes weigert sich der Daemon, über Loopback hinaus zu lauschen, es sei denn, die
vertrauenswürdigen Netze sind ausdrücklich gesetzt. Er antwortet nur den Hostnamen in
`http.allowed_hosts` (Standard `localhost`, `127.0.0.1`, `::1`) und lehnt ändernde Anfragen ab, die
ein Browser als seitenübergreifend kennzeichnet: Eine Webseite kann ihren Namen nicht auf 127.0.0.1
umbiegen und als vertrauenswürdiger lokaler Client handeln (DNS-Rebinding). Hinter einem Proxy
dessen öffentlichen Namen ergänzen.

## Echte Geräte

Eine optionale `edge.toml` im selben Verzeichnis sagt, wie Anlagen erreicht werden — SunSpec über
Modbus TCP oder IEC 60870-5-104, nur lesend. `flexpool portfolio check` prüft sie mit. Siehe
[Telemetrie](@/telemetry.de.md#echte-gerate).
