// The desk's only access to the daemon: its public API, typed by the generated schema.
import { fixture } from "./fixtures.ts";
import type {
  AcceptanceView,
  Advanced,
  AlarmsView,
  AssetDetailView,
  AssetPage,
  AssetTelemetryView,
  BacktestView,
  BalancingReplayView,
  BoardView,
  BookView,
  ClockView,
  ConnectionsView,
  ControlsView,
  DayAheadView,
  DeliveriesView,
  Delivery,
  DeliveryView,
  ErasureView,
  FlexOfferView,
  FlexOrderView,
  FlexRequestView,
  FlexSettlementView,
  ForecastView,
  GroupsView,
  HaltView,
  HandoverView,
  Health,
  HeatPlanView,
  IntradayBacktestView,
  PlanView,
  PortfolioView,
  RecordView,
  RehearsalRequest,
  RehearsalsView,
  RehearsalView,
  ReplayView,
  RtView,
  TelemetryView,
  WhatIfView,
  WhyView,
} from "./schema.ts";

declare const __FIXTURES__: boolean;

/** An RFC 9457 problem document, or a transport failure in the same shape. */
export type Problem = {
  type?: string;
  title: string;
  status: number;
  code: string;
  request_id?: string;
  detail?: string | null;
  /** For `not-yet-known`: when the data becomes known. */
  available_at?: string | null;
};

export type Result<T> = { ok: true; data: T } | { ok: false; problem: Problem };

async function call<T>(path: string, init?: RequestInit): Promise<Result<T>> {
  if (__FIXTURES__) return fixture<T>(path, init);
  let response: Response;
  try {
    response = await fetch(path, {
      ...init,
      headers: { accept: "application/json", ...init?.headers },
    });
  } catch {
    return {
      ok: false,
      problem: { title: "flexpoold unreachable", status: 0, code: "unreachable" },
    };
  }
  const body = await response.json().catch(() => null);
  if (response.ok) return { ok: true, data: body as T };
  if (body && typeof body.code === "string") return { ok: false, problem: body as Problem };
  return {
    ok: false,
    problem: { title: response.statusText, status: response.status, code: "internal" },
  };
}

/** Actions are JSON only: the daemon refuses anything else (alarms/SR-001). */
function post<T>(path: string, body: unknown): Promise<Result<T>> {
  return call<T>(path, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  });
}

export const api = {
  health: () => call<Health>("/healthz"),
  clock: () => call<ClockView>("/api/v1/sandbox/clock"),
  advance: (to: string) =>
    call<Advanced>("/api/v1/sandbox/clock/advance", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ to }),
    }),
  portfolio: () => call<PortfolioView>("/api/v1/portfolio"),
  assets: (params: {
    pool?: string | undefined;
    kind?: string | undefined;
    q?: string | undefined;
    quality?: string | undefined;
    after?: string | undefined;
    limit?: number;
  }) => {
    const q = new URLSearchParams();
    for (const [k, v] of Object.entries(params))
      if (v !== undefined && v !== "") q.set(k, String(v));
    return call<AssetPage>(`/api/v1/assets?${q}`);
  },
  asset: (id: string) => call<AssetDetailView>(`/api/v1/assets/${encodeURIComponent(id)}`),
  telemetry: () => call<TelemetryView>("/api/v1/telemetry"),
  assetTelemetry: (id: string) =>
    call<AssetTelemetryView>(`/api/v1/assets/${encodeURIComponent(id)}/telemetry`),
  connections: () => call<ConnectionsView>("/api/v1/connections"),
  alarms: () => call<AlarmsView>("/api/v1/alarms"),
  acknowledge: (alarm: string) => post<AlarmsView>("/api/v1/alarms/acknowledge", { alarm }),
  shelve: (alarm: string, minutes: number, reason: string) =>
    post<AlarmsView>("/api/v1/alarms/shelve", { alarm, minutes, reason }),
  unshelve: (alarm: string) => post<AlarmsView>("/api/v1/alarms/unshelve", { alarm }),
  handover: (hours: number) => call<HandoverView>(`/api/v1/handover?hours=${hours}`),
  note: (text: string) => post<RecordView>("/api/v1/handover/notes", { text }),
  accept: () => post<RecordView>("/api/v1/handover/accept", {}),
  deliveries: () => call<DeliveriesView>("/api/v1/deliveries"),
  resend: (id: number) => post<Delivery>("/api/v1/deliveries/resend", { id }),
  forecast: (day: string, model: string) =>
    call<ForecastView>(
      `/api/v1/forecasts/day-ahead?day=${encodeURIComponent(day)}&model=${encodeURIComponent(model)}`,
    ),
  board: () => call<BoardView>("/api/v1/forecasts/day-ahead/board"),
  book: (day: string, model: string, risk: string) =>
    call<BookView>(
      `/api/v1/book/day-ahead?day=${encodeURIComponent(day)}&model=${encodeURIComponent(model)}&risk=${encodeURIComponent(risk)}`,
    ),
  release: (day: string, model: string, risk: string) =>
    post<BookView>("/api/v1/book/day-ahead/release", { day, model, risk }),
  releaseIda: (day: string, auction: string) =>
    post<BookView>("/api/v1/book/intraday/release", { day, auction }),
  /** A person's decision: it commits capacity at a price to the balancing auctions (031). */
  releaseBalancing: (day: string, model: string, risk: string) =>
    post<BookView>("/api/v1/book/balancing/release", { day, model, risk }),
  balancingReplay: (day: string) =>
    call<BalancingReplayView>(`/api/v1/book/balancing/replay?day=${encodeURIComponent(day)}`),
  halt: () => call<HaltView>("/api/v1/book/halt"),
  controls: (day: string) =>
    call<ControlsView>(`/api/v1/book/controls?day=${encodeURIComponent(day)}`),
  replay: (day: string) =>
    call<ReplayView>(`/api/v1/book/day-ahead/replay?day=${encodeURIComponent(day)}`),
  why: (day: string, model: string, risk: string, pool: string, start: string) =>
    call<WhyView>(
      `/api/v1/plan/day-ahead/why?day=${encodeURIComponent(day)}&model=${encodeURIComponent(model)}&risk=${encodeURIComponent(risk)}&pool=${encodeURIComponent(pool)}&start=${encodeURIComponent(start)}`,
    ),
  /** Without `start` the answer names the unit that changes most (042). */
  whatIf: (
    day: string,
    model: string,
    risk: string,
    pool: string,
    start: string | undefined,
    change: string,
  ) =>
    call<WhatIfView>(
      `/api/v1/plan/day-ahead/what-if?day=${encodeURIComponent(day)}&model=${encodeURIComponent(model)}&risk=${encodeURIComponent(risk)}&pool=${encodeURIComponent(pool)}${start ? `&start=${encodeURIComponent(start)}` : ""}&change=${encodeURIComponent(change)}`,
    ),
  delivery: (day: string) =>
    call<DeliveryView>(`/api/v1/book/day-ahead/delivery?day=${encodeURIComponent(day)}`),
  acceptance: (day: string) =>
    call<AcceptanceView>(`/api/v1/book/day-ahead/acceptance?day=${encodeURIComponent(day)}`),
  haltTrading: (reason: string) => post<HaltView>("/api/v1/book/halt", { reason }),
  resumeTrading: (reason: string) => post<HaltView>("/api/v1/book/resume", { reason }),
  scheduleUrl: (day: string) =>
    `/api/v1/book/day-ahead/schedule.csv?day=${encodeURIComponent(day)}`,
  nominationUrl: (day: string) =>
    `/api/v1/book/day-ahead/nomination?day=${encodeURIComponent(day)}`,
  plan: (day: string, model: string, risk: string) =>
    call<PlanView>(
      `/api/v1/plan/day-ahead?day=${encodeURIComponent(day)}&model=${encodeURIComponent(model)}&risk=${encodeURIComponent(risk)}`,
    ),
  backtest: (day: string, model: string, risk: string) =>
    call<BacktestView>(
      `/api/v1/plan/day-ahead/backtest?day=${encodeURIComponent(day)}&model=${encodeURIComponent(model)}&risk=${encodeURIComponent(risk)}`,
    ),
  heat: (day: string, model: string) =>
    call<HeatPlanView>(
      `/api/v1/plan/heat?day=${encodeURIComponent(day)}&model=${encodeURIComponent(model)}`,
    ),
  intradayBacktest: (day: string, model: string, risk: string) =>
    call<IntradayBacktestView>(
      `/api/v1/plan/intraday/backtest?day=${encodeURIComponent(day)}&model=${encodeURIComponent(model)}&risk=${encodeURIComponent(risk)}`,
    ),
  flexRequests: () => call<FlexRequestView[]>("/api/v1/flex/requests"),
  flexOffers: () => call<FlexOfferView[]>("/api/v1/flex/offers"),
  flexOrders: () => call<FlexOrderView[]>("/api/v1/flex/orders"),
  flexSettlements: () => call<FlexSettlementView[]>("/api/v1/flex/settlements"),
  erasures: () => call<ErasureView[]>("/api/v1/erasures"),
  flexDeliveries: () => call<Delivery[]>("/api/v1/flex/deliveries"),
  /** A person's decision: it sends a committed offer again (same id, same bytes). */
  flexResend: (id: number) => post<Delivery>("/api/v1/flex/deliveries/resend", { id }),
  /** A person's decision: it commits a price to the grid operator. */
  sendOffer: (id: string) =>
    post<FlexOfferView>(`/api/v1/flex/offers/${encodeURIComponent(id)}/send`, {}),
  pqGroups: () => call<GroupsView>("/api/v1/pq/groups"),
  pqRehearsals: () => call<RehearsalsView>("/api/v1/pq/rehearsals"),
  pqRehearsal: (seq: number) => call<RehearsalView>(`/api/v1/pq/rehearsals/${seq}`),
  /** Sandbox only: the operating test on the simulated group, never a device (032-pq-evidence/SR-002). */
  rehearse: (req: RehearsalRequest) => post<RehearsalView>("/api/v1/pq/rehearsals", req),
  pqEvidenceUrl: (seq: number) => `/api/v1/pq/rehearsals/${seq}/evidence.csv`,
  pqReportUrl: (seq: number) => `/api/v1/pq/rehearsals/${seq}/report.md`,
  /** The real-time plane as flexrtd's last reports show it; read only — no setpoint from here. */
  realtime: () => call<RtView>("/api/v1/rt"),
  dayAhead: (day: string) =>
    call<DayAheadView>(`/api/v1/market/day-ahead/prices?day=${encodeURIComponent(day)}`),
};
