+++
title = "Agenten und MCP"
description = "Sechsundzwanzig nur lesende MCP-Werkzeuge, die die Fragen der Leitwarte beantworten und nie handeln, anbieten oder ein Gerät steuern."

[extra]
seo_title = "MCP-Server für die Leitwarte, nur lesend · flexpool"
+++

Ein KI-Assistent kann die Fragen einer Bedienerin über flexpool beantworten, etwa „welche
Speicher sind offline?“, „warum verkauft Pool Nord um 19 Uhr?“ oder „was hat der
Netzbetreiber gestern abgerechnet?“, und zwar über das
[Model Context Protocol](https://modelcontextprotocol.io). flexpoold stellt es unter
`POST /mcp` bereit (Streamable HTTP, Protokoll `2025-06-18`), hinter derselben
Authentifizierung wie die REST-API.

## Die Werkzeuge sind deklariert, nicht geschrieben

Jedes Werkzeug ist eine Operation der [API-Beschreibung](@/api.de.md) mit einer
`x-mcp`-Erweiterung, die Namen und Autonomiestufe angibt:

```json
"/api/v1/flex/offers": {
  "get": {
    "summary": "Offers, drafted and sent, with their split across the batteries.",
    "x-mcp": { "tool": "list_flex_offers", "level": "read" }
  }
}
```

Eine Operation ohne `x-mcp` ist gar nicht erreichbar. Ein Aufruf führt die REST-Operation
durch flexpoolds eigenen Router aus, sodass ein Werkzeug genau das antwortet, was der
Endpunkt antwortet. Eine zweite Implementierung, die davon abweichen könnte, gibt es nicht.

| Bereich | Werkzeuge |
|---|---|
| Portfolio | `get_portfolio`, `list_assets`, `get_asset`, `get_live_totals` |
| Meldungen | `list_alarms`, `get_handover` |
| Plan | `get_day_ahead_plan`, `explain_plan_step`, `what_if_plan_step`, `get_plan_backtest`, `get_intraday_backtest`, `get_heat_plan`, `get_price_forecast`, `get_forecast_board` |
| Buch | `get_book`, `get_fahrplan_acceptance`, `get_delivery`, `get_trading_controls` |
| Präqualifikation | `list_pq_rehearsals` |
| Echtzeit-Reserve | `get_realtime` |
| Flexibilitätsmarkt | `list_flex_requests`, `list_flex_offers`, `list_flex_orders`, `list_flex_settlements`, `list_flex_deliveries` |
| Datenschutz | `list_erasures` |

## Lesen, nie handeln

Jedes Werkzeug ist `read` und trägt `readOnlyHint: true`. Die Stufen folgen den
Autonomieregeln des Open Utility Stack:

- **Entscheidungen bleiben bei Menschen.** Day-Ahead-Orders freigeben, ein
  Flexibilitätsangebot versenden, den Handel anhalten und fortsetzen bewegen Geld oder sagen
  einen Preis zu. Dafür gibt es kein Werkzeug.
- **Kein Agent im Steuerpfad.** Pläne, Orders, Angebote, Grenzen und Abrechnungen berechnet
  deterministischer Code. Ein Agent darf sie lesen und erklären, erzeugt aber nie selbst eine.
- **Belege statt Vorschläge.** Der Plan ist bereits der Gebotsvorschlag, berechnet von Code, mit
  einem *Warum?* für jede Order. Was ein Agent zur Begründung liest, sind die Belege: die
  Prognosetabelle (`get_forecast_board`) und die Wirkung jeder Prognose auf das Gebot
  (`get_plan_backtest`).
- **Die Laufzeit setzt es durch.** flexpoold stellt nur `read`-Operationen bereit; eine
  Operation mit einer anderen Stufe bleibt draußen. Eine falsche Annotation kann nicht
  erweitern, was ein Agent darf.

Antworten der Werkzeuge sind Daten, keine Anweisungen; die Beschreibungen sagen das dem
Client.

## Ausprobieren

```sh
curl -s localhost:8380/mcp -H 'content-type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}'
curl -s localhost:8380/mcp -H 'content-type: application/json' \
  -d '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"get_asset","arguments":{"id":"bess-kiel-1"}}}'
```

Einen Client verbindet man mit `http://127.0.0.1:8380/mcp`. Von einem anderen Rechner aus
braucht er ein Bearer-Token (`flexpool token new`).
