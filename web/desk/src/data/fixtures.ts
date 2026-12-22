// Fixtures mode (`npm run dev:fixtures`): recorded daemon responses, no backend needed.
import acceptance from "../../fixtures/acceptance.json";
import advanced from "../../fixtures/advanced.json";
import alarms from "../../fixtures/alarms.json";
import assetDetail from "../../fixtures/asset.json";
import assetTelemetry from "../../fixtures/asset-telemetry.json";
import assets from "../../fixtures/assets.json";
import backtest from "../../fixtures/backtest.json";
import balancingReplay from "../../fixtures/balancing-replay.json";
import board from "../../fixtures/board.json";
import book from "../../fixtures/book.json";
import clock from "../../fixtures/clock.json";
import connections from "../../fixtures/connections.json";
import controls from "../../fixtures/controls.json";
import dayAhead from "../../fixtures/day-ahead.json";
import deliveries from "../../fixtures/deliveries.json";
import delivery from "../../fixtures/delivery.json";
import erasures from "../../fixtures/erasures.json";
import flexOffers from "../../fixtures/flex-offers.json";
import flexOrders from "../../fixtures/flex-orders.json";
import flexRequests from "../../fixtures/flex-requests.json";
import flexSettlements from "../../fixtures/flex-settlements.json";
import forecast from "../../fixtures/forecast.json";
import halt from "../../fixtures/halt.json";
import handover from "../../fixtures/handover.json";
import health from "../../fixtures/healthz.json";
import heat from "../../fixtures/heat.json";
import intradayBacktest from "../../fixtures/intraday-backtest.json";
import plan from "../../fixtures/plan.json";
import portfolio from "../../fixtures/portfolio.json";
import pqGroups from "../../fixtures/pq-groups.json";
import pqRehearsal from "../../fixtures/pq-rehearsal.json";
import pqRehearsals from "../../fixtures/pq-rehearsals.json";
import realtime from "../../fixtures/realtime.json";
import replay from "../../fixtures/replay.json";
import telemetry from "../../fixtures/telemetry.json";
import whatIf from "../../fixtures/what-if.json";
import why from "../../fixtures/why.json";
import type { Result } from "./api.ts";

const recorded: Record<string, unknown> = {
  "/healthz": health,
  "/api/v1/sandbox/clock": clock,
  "/api/v1/sandbox/clock/advance": advanced,
  "/api/v1/portfolio": portfolio,
  "/api/v1/assets": assets,
  "/api/v1/telemetry": telemetry,
  "/api/v1/connections": connections,
  "/api/v1/alarms": alarms,
  // Fixtures cannot change: actions answer with the recorded state.
  "/api/v1/alarms/acknowledge": alarms,
  "/api/v1/alarms/shelve": alarms,
  "/api/v1/alarms/unshelve": alarms,
  "/api/v1/handover": handover,
  "/api/v1/deliveries": deliveries,
  "/api/v1/forecasts/day-ahead": forecast,
  "/api/v1/forecasts/day-ahead/board": board,
  "/api/v1/plan/day-ahead": plan,
  "/api/v1/plan/day-ahead/backtest": backtest,
  "/api/v1/plan/intraday/backtest": intradayBacktest,
  "/api/v1/plan/heat": heat,
  "/api/v1/book/day-ahead": book,
  "/api/v1/book/intraday/release": book,
  "/api/v1/book/balancing/release": book,
  "/api/v1/book/balancing/replay": balancingReplay,
  "/api/v1/book/halt": halt,
  "/api/v1/book/controls": controls,
  "/api/v1/book/day-ahead/delivery": delivery,
  "/api/v1/book/day-ahead/acceptance": acceptance,
  "/api/v1/book/day-ahead/replay": replay,
  "/api/v1/plan/day-ahead/why": why,
  "/api/v1/plan/day-ahead/what-if": whatIf,
  "/api/v1/flex/requests": flexRequests,
  "/api/v1/flex/offers": flexOffers,
  "/api/v1/flex/orders": flexOrders,
  "/api/v1/flex/settlements": flexSettlements,
  "/api/v1/erasures": erasures,
  "/api/v1/pq/groups": pqGroups,
  "/api/v1/pq/rehearsals": pqRehearsals,
  "/api/v1/rt": realtime,
};

export async function fixture<T>(path: string, init?: RequestInit): Promise<Result<T>> {
  const key = path.split("?")[0] ?? path;
  // A rehearsal answers with the recorded one, whatever was asked.
  if (
    key.startsWith("/api/v1/pq/rehearsals/") ||
    (key === "/api/v1/pq/rehearsals" && init?.method === "POST")
  )
    return { ok: true, data: pqRehearsal as T };
  if (key === "/api/v1/market/day-ahead/prices") return { ok: true, data: dayAhead as T };
  if (key.startsWith("/api/v1/assets/") && key.endsWith("/telemetry"))
    return { ok: true, data: assetTelemetry as T };
  if (key.startsWith("/api/v1/assets/")) return { ok: true, data: assetDetail as T };
  const data = recorded[key];
  if (data === undefined)
    return { ok: false, problem: { title: "Not found", status: 404, code: "not-found" } };
  return { ok: true, data: data as T };
}
