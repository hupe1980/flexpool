// Plan: per battery pool when it charges and discharges, how full it is, what it should earn and
// the orders — with the reason in one sentence; after publication, what it earned. Paper only.
// The desk computes nothing that decides: everything shown comes from the API.
import { useCallback, useEffect, useRef } from "react";
import uPlot from "uplot";
import "uplot/dist/uPlot.min.css";
import { api } from "../data/api.ts";
import { usePoll } from "../data/poll.ts";
import type {
  BacktestView,
  MembersView,
  OrderView,
  PlanView,
  PoolPlanView,
} from "../data/schema.ts";
import { amount, euros, percent, price } from "../format/number.ts";
import { axisLabel, berlinHourSplits, berlinTime, utc } from "../format/time.ts";
import type { Catalogue } from "../i18n/index.ts";
import { type Lang, locale, useT } from "../i18n/index.ts";
import { colour } from "./chart.ts";
import { Heat } from "./Heat.tsx";
import { ProblemView } from "./ProblemView.tsx";
import { Mark } from "./Status.tsx";
import { WhyDialog } from "./Warum.tsx";

const RISKS = ["neutral", "balanced", "cautious"] as const;
type RiskName = (typeof RISKS)[number];

type Props = {
  lang: Lang;
  day: string | undefined;
  clockNow: string | undefined;
  model: string;
  risk: string;
  /** *Warum?* open on `<pool>@<start>`, and the what-if asked in it (036), from the URL. */
  why: string | undefined;
  whatIf: string | undefined;
  setChoice: (patch: {
    model?: string;
    risk?: string;
    why?: string | undefined;
    wi?: string | undefined;
  }) => void;
};

/** Orders of one side as time windows, gaps up to an hour bridged: `02:45–04:45`. */
function windows(orders: OrderView[], side: string, minutes: number, loc: string): string[] {
  const unit = minutes * 60_000;
  const spans: [number, number][] = [];
  for (const o of orders.filter((x) => x.side === side)) {
    const at = new Date(o.start).getTime();
    const last = spans.at(-1);
    if (last && at - last[1] <= 60 * 60_000) last[1] = at + unit;
    else spans.push([at, at + unit]);
  }
  return spans.map(
    ([a, b]) =>
      `${berlinTime(new Date(a).toISOString(), loc)}–${berlinTime(new Date(b).toISOString(), loc)}`,
  );
}

function mean(xs: number[]): number {
  return xs.length ? xs.reduce((a, b) => a + b, 0) / xs.length : 0;
}

function list(parts: string[], and: string): string {
  return parts.length <= 1
    ? (parts[0] ?? "")
    : `${parts.slice(0, -1).join(", ")} ${and} ${parts.at(-1)}`;
}

export function Plan({ lang, day, clockNow, model, risk, why, whatIf, setChoice }: Props) {
  const t = useT();
  const loc = locale(lang);
  const r: RiskName = (RISKS as readonly string[]).includes(risk) ? (risk as RiskName) : "balanced";
  const fetchPlan = useCallback(() => api.plan(day ?? "", model, r), [day, model, r]);
  const fetchBacktest = useCallback(() => api.backtest(day ?? "", model, r), [day, model, r]);
  const plan = usePoll(fetchPlan, 15_000, day !== undefined);
  const backtest = usePoll(fetchBacktest, 60_000, day !== undefined);
  // A new clock instant can commit or judge the plan: refresh at once.
  const refreshPlan = plan.refresh;
  const refreshBacktest = backtest.refresh;
  useEffect(() => {
    if (clockNow !== undefined) {
      void refreshPlan();
      void refreshBacktest();
    }
  }, [clockNow, refreshPlan, refreshBacktest]);

  const p = plan.data;
  const current = backtest.data?.models.find((m) => m.current);
  const days = current?.days.length ?? 0;
  const capture = current?.capture ?? undefined;

  return (
    <div className="mx-auto flex max-w-5xl flex-col gap-4 p-4 sm:p-6">
      <div className="flex flex-wrap items-end justify-between gap-3">
        <h1 className="m-0 text-large-title font-semibold">{t["plan.heading"]}</h1>
        <div className="flex flex-wrap items-end gap-3">
          <fieldset className="m-0 flex flex-col gap-1 border-0 p-0 text-body">
            <legend className="mb-1 p-0 text-[var(--text-2)]" title={t["plan.risk.hint"]}>
              {t["plan.risk"]}
            </legend>
            <div className="flex overflow-hidden rounded-md border border-[var(--separator)]">
              {RISKS.map((k) => (
                <button
                  key={k}
                  type="button"
                  aria-pressed={k === r}
                  onClick={() => setChoice({ risk: k })}
                  className={`px-3 py-1 ${k === r ? "bg-[var(--accent)] text-[var(--text-on-accent)]" : "bg-[var(--surface)] text-[var(--text)]"}`}
                >
                  {t[`plan.risk.${k}`]}
                </button>
              ))}
            </div>
          </fieldset>
          {p ? (
            <label className="flex flex-col gap-1 text-body">
              <span className="text-[var(--text-2)]">{t["fc.model"]}</span>
              <select
                value={model}
                onChange={(e) => setChoice({ model: e.target.value })}
                className="rounded-md border border-[var(--separator)] bg-[var(--surface)] px-2 py-1 text-[var(--text)]"
              >
                {p.models.map((m) => (
                  <option key={m} value={m}>
                    {m}
                  </option>
                ))}
              </select>
            </label>
          ) : null}
        </div>
      </div>

      {p ? (
        <>
          <p className="m-0 flex flex-wrap gap-x-3 text-body text-[var(--text-2)]">
            <span className={p.committed ? "font-semibold text-[var(--text)]" : undefined}>
              {p.committed
                ? t["plan.committed"](p.model, berlinTime(p.gate, loc))
                : t["plan.follows"](p.model, berlinTime(p.issued_at, loc), berlinTime(p.gate, loc))}
            </span>
            <span>{t["plan.paper"]}</span>
          </p>
          {days > 0 && capture !== undefined ? (
            <p className="m-0 text-body" title={t["plan.backtest.hint"]}>
              <span className="font-semibold">
                {t["plan.backtest"](percent(String(capture), loc, 0), days)}
              </span>{" "}
              <span className="text-[var(--text-2)]">— {t["plan.backtest.hint"]}</span>
            </p>
          ) : null}
          {backtest.data && backtest.data.models.length > 1 ? (
            <BidBoard t={t} loc={loc} b={backtest.data} onSelect={(m) => setChoice({ model: m })} />
          ) : null}
          {p.pools.map((pool) => (
            <PoolCard
              key={pool.pool}
              t={t}
              loc={loc}
              plan={p}
              pool={pool}
              why={why?.startsWith(`${pool.pool}@`) ? why.slice(pool.pool.length + 1) : undefined}
              whatIf={whatIf}
              setChoice={setChoice}
            />
          ))}
          {p.skipped.map((s) => (
            <p key={s.pool} className="m-0 text-body text-[var(--text-2)]">
              {t["plan.skipped"](s.name)}
            </p>
          ))}
          <p className="m-0 text-callout text-[var(--text-2)]">
            {t["plan.settings"](
              percent(String(p.settings.round_trip_percent / 100), loc),
              price(String(p.settings.cycle_cost), loc),
              p.scenarios,
              new Intl.NumberFormat(loc, { maximumFractionDigits: 2 }).format(p.correlation),
            )}
          </p>
        </>
      ) : plan.problem ? (
        <ProblemView problem={plan.problem} />
      ) : (
        <p className="m-0 py-16 text-center text-[var(--text-2)]">{t.loading}</p>
      )}
      <Heat t={t} loc={loc} day={day} model={model} clockNow={clockNow} />
    </div>
  );
}

function Figure({
  label,
  value,
  note,
}: {
  label: string;
  value: string;
  note?: string | undefined;
}) {
  return (
    <div className="flex min-w-36 flex-col gap-0.5">
      <span className="text-callout font-semibold text-[var(--text-2)]">{label}</span>
      <span className="text-title1 font-semibold tabular-nums">{value}</span>
      {note ? <span className="text-callout text-[var(--text-2)]">{note}</span> : null}
    </div>
  );
}

function PoolCard({
  t,
  loc,
  plan,
  pool,
  why,
  whatIf,
  setChoice,
}: {
  t: Catalogue;
  loc: string;
  plan: PlanView;
  pool: PoolPlanView;
  why: string | undefined;
  whatIf: string | undefined;
  setChoice: Props["setChoice"];
}) {
  // Opening *Warum?* is a new history entry; the what-if replaces it (036: linkable).
  const setWhy = (start: string | null) =>
    setChoice({ why: start ? `${pool.pool}@${start}` : undefined, wi: undefined });
  const charge = windows(pool.orders, "buy", plan.minutes, loc);
  const discharge = windows(pool.orders, "sell", plan.minutes, loc);
  const avg = (side: string) =>
    mean(pool.orders.filter((o) => o.side === side).map((o) => o.expected_price));
  const water = mean(pool.orders.map((o) => o.water_value));
  const whole = (v: number) => amount(v, loc, "€/MWh", 0);
  const res = pool.result;
  return (
    <section
      aria-labelledby={`pool-${pool.pool}`}
      className="flex flex-col gap-3 rounded-xl border border-[var(--separator)] bg-[var(--surface)] p-4"
    >
      <h2
        id={`pool-${pool.pool}`}
        className="m-0 flex flex-wrap items-baseline gap-x-2 text-title2 font-semibold"
      >
        {pool.name}
        <span className="text-body font-normal text-[var(--text-2)]">
          {amount(pool.power_mw, loc, "MW")} · {amount(pool.energy_mwh, loc, "MWh")}
        </span>
      </h2>
      {pool.members ? <Members t={t} loc={loc} members={pool.members} /> : null}
      <div className="grid grid-cols-2 gap-x-6 gap-y-3 sm:flex sm:flex-wrap sm:gap-x-8">
        {res ? (
          <>
            <Figure
              label={t["plan.result.paper"]}
              value={euros(res.paper, loc)}
              note={
                res.capture === null || res.capture === undefined
                  ? undefined
                  : t["plan.result.capture"](percent(String(res.capture), loc, 0))
              }
            />
            <Figure label={t["plan.result.perfect"]} value={euros(res.perfect, loc)} />
          </>
        ) : null}
        <Figure
          label={t["plan.expected"]}
          value={euros(pool.revenue.expected, loc)}
          note={`${t["plan.range"]}: ${euros(pool.revenue.p10, loc)} – ${euros(pool.revenue.p90, loc)}`}
        />
        <Figure label={t["plan.cvar"]} value={euros(pool.revenue.cvar10, loc)} />
      </div>
      <p className="m-0 max-w-3xl text-title3">
        {pool.idle
          ? t["plan.idle"]
          : t["plan.reason"](
              list(charge, t["plan.and"]),
              whole(avg("buy")),
              list(discharge, t["plan.and"]),
              whole(avg("sell")),
              whole(water),
            )}
      </p>
      <PoolChart t={t} loc={loc} pool={pool} />
      <OrdersTable t={t} loc={loc} pool={pool} onWhy={setWhy} />
      {why ? (
        <WhyDialog
          t={t}
          loc={loc}
          day={plan.day}
          model={plan.model}
          risk={plan.risk}
          pool={pool.pool}
          poolName={pool.name}
          start={why}
          whatIf={whatIf}
          onWhatIf={(wi) => setChoice({ wi })}
          onClose={() => setWhy(null)}
        />
      ) : null}
    </section>
  );
}

/** What the pool's batteries can carry (048): the power held back, or where they cannot follow. */
function Members({ t, loc, members }: { t: Catalogue; loc: string; members: MembersView }) {
  if (!members.follows) {
    return (
      <p role="alert" className="m-0 text-body font-semibold text-[var(--p1)]">
        {members.unproven
          ? t["plan.members.unproven"]
          : t["plan.members.short"](
              members.first_short ? berlinTime(members.first_short, loc) : "?",
            )}
      </p>
    );
  }
  if (members.held_back_mw < 0.01) return null;
  return (
    <p className="m-0 text-body text-[var(--text-2)]">
      {t["plan.members.shared"](
        amount(members.held_back_mw, loc, "MW"),
        amount(members.batteries, loc, "", 0),
      )}
    </p>
  );
}

function PoolChart({ t, loc, pool }: { t: Catalogue; loc: string; pool: PoolPlanView }) {
  const host = useRef<HTMLDivElement>(null);
  const powerHost = useRef<HTMLDivElement>(null);
  const socHost = useRef<HTMLDivElement>(null);
  const key = `${pool.pool}|${pool.steps.length}|${pool.steps[0]?.expected_price}|${pool.steps.at(-1)?.soc_percent}|${pool.steps[0]?.price}`;
  const ref = useRef(pool);
  ref.current = pool;
  // biome-ignore lint/correctness/useExhaustiveDependencies: rebuilt when the plan itself changes (key), not on every poll
  useEffect(() => {
    const p = ref.current;
    if (!host.current || !socHost.current) return;
    const xs = p.steps.map((s) => new Date(s.start).getTime() / 1000);
    const published = p.steps.some((s) => s.price !== null && s.price !== undefined);
    const stepped = uPlot.paths.stepped;
    const bars = uPlot.paths.bars;
    const step = stepped ? { paths: stepped({ align: 1 }) } : {};
    const bar = bars ? { paths: bars({ size: [1, 100], align: 1 }) } : {};
    const axis = {
      stroke: colour("--text-2"),
      grid: { stroke: colour("--separator") },
      ticks: { stroke: colour("--separator") },
    };
    const x = {
      ...axis,
      splits: (u: uPlot, _i: number, min: number, max: number) =>
        berlinHourSplits(min, max, u.width < 560 ? 6 : 3),
      values: (_u: uPlot, splits: number[]) => splits.map((s) => axisLabel(s, loc)),
    };
    const width = host.current.clientWidth;
    // Small multiples on one time axis: only the last panel labels the time.
    const quiet = { ...x, values: (_u: uPlot, splits: number[]) => splits.map(() => ""), size: 6 };
    const panel = (
      height: number,
      yAxis: uPlot.Axis,
      series: uPlot.Series[],
      data: (number | null)[][],
      into: HTMLElement,
      range?: uPlot.Scale["range"],
    ) =>
      new uPlot(
        {
          width,
          height,
          scales: { x: { time: false }, ...(range ? { y: { range } } : {}) },
          legend: { show: false },
          cursor: { y: false, sync: { key: p.pool } },
          axes: [range ? x : quiet, { ...axis, size: 56, ...yAxis }],
          series: [{}, ...series],
        },
        [xs, ...data] as uPlot.AlignedData,
        into,
      );
    const charts = [
      panel(
        150,
        { label: t["zeit.unit"] },
        [
          { stroke: colour("--chart-1"), width: 1.5, dash: [5, 4], ...step },
          { stroke: colour("--chart-1"), width: 2, show: published, ...step },
        ],
        [p.steps.map((s) => s.expected_price), p.steps.map((s) => s.price ?? null)],
        host.current,
      ),
      panel(
        100,
        { label: "MW" },
        [
          { fill: colour("--chart-3", 0.75), stroke: colour("--chart-3"), width: 0, ...bar },
          { fill: colour("--chart-2", 0.75), stroke: colour("--chart-2"), width: 0, ...bar },
        ],
        [
          p.steps.map((s) => (s.discharge_mw > 0 ? s.discharge_mw : null)),
          p.steps.map((s) => (s.charge_mw > 0 ? -s.charge_mw : null)),
        ],
        powerHost.current ?? host.current,
      ),
      panel(
        120,
        { label: "%", splits: () => [10, 90] },
        [{ stroke: colour("--chart-4"), fill: colour("--chart-4", 0.18), width: 2 }],
        [p.steps.map((s) => s.soc_percent)],
        socHost.current,
        [0, 100],
      ),
    ];
    const resize = () => {
      const w = host.current?.clientWidth ?? 600;
      for (const c of charts) c.setSize({ width: w, height: c.height });
    };
    window.addEventListener("resize", resize);
    return () => {
      window.removeEventListener("resize", resize);
      for (const c of charts) c.destroy();
    };
  }, [key, loc, t]);
  const published = pool.steps.some((s) => s.price !== null && s.price !== undefined);
  return (
    <div className="flex flex-col gap-1">
      <div ref={host} role="img" aria-label={t["plan.chart"](pool.name)} />
      <div ref={powerHost} role="img" aria-label={t["plan.power.chart"](pool.name)} />
      <div ref={socHost} role="img" aria-label={t["plan.soc.chart"](pool.name)} />
      <ul className="m-0 flex list-none flex-wrap gap-x-4 p-0 text-callout text-[var(--text-2)]">
        <li className="flex items-center gap-1.5">
          <span
            aria-hidden
            className="inline-block h-0 w-4 border-t-2 border-dashed border-[var(--chart-1)]"
          />
          {t["plan.legend.expected"]}
        </li>
        {published ? (
          <li className="flex items-center gap-1.5">
            <span aria-hidden className="inline-block h-0.5 w-4 bg-[var(--chart-1)]" />
            {t["plan.legend.price"]}
          </li>
        ) : null}
        <li className="flex items-center gap-1.5">
          <span aria-hidden className="inline-block h-3 w-3 bg-[var(--chart-3)]" />
          {t["plan.legend.discharge"]}
        </li>
        <li className="flex items-center gap-1.5">
          <span aria-hidden className="inline-block h-3 w-3 bg-[var(--chart-2)]" />
          {t["plan.legend.charge"]}
        </li>
        <li className="flex items-center gap-1.5">
          <span aria-hidden className="inline-block h-0.5 w-4 bg-[var(--chart-4)]" />
          {t["plan.legend.soc"]}
        </li>
      </ul>
    </div>
  );
}

function OrdersTable({
  t,
  loc,
  pool,
  onWhy,
}: {
  t: Catalogue;
  loc: string;
  pool: PoolPlanView;
  onWhy: (start: string) => void;
}) {
  const judged = pool.orders.some((o) => o.filled !== null && o.filled !== undefined);
  const soc = new Map(pool.steps.map((s) => [s.start, s.soc_percent]));
  const n = (v: number) => price(v.toFixed(2), loc, "");
  const head = "px-2 py-1 font-semibold";
  return (
    <details className="text-body">
      <summary className="cursor-pointer text-[var(--accent)]">
        {t["plan.orders"](pool.orders.length)}
      </summary>
      <p className="m-0 mt-2 text-callout text-[var(--text-2)]">{t["plan.limit.hint"]}</p>
      <div className="mt-2 overflow-x-auto">
        <table className="w-full border-collapse whitespace-nowrap tabular-nums">
          <caption className="sr-only">{`${pool.name}: ${t["plan.orders"](pool.orders.length)}`}</caption>
          <thead>
            <tr className="text-left text-[var(--text-2)]">
              <th scope="col" className={head}>
                {t["zeit.col.quarter"]}
              </th>
              <th scope="col" className={head}>
                {t["plan.col.side"]}
              </th>
              <th scope="col" className={`${head} text-right`}>
                {t["plan.col.mw"]}
              </th>
              <th scope="col" className={`${head} text-right`}>
                {t["plan.col.limit"]}
              </th>
              <th scope="col" className={`${head} text-right`}>
                {t["plan.col.expected"]}
              </th>
              <th scope="col" className={`${head} text-right`}>
                {t["plan.col.water"]}
              </th>
              <th scope="col" className={`${head} text-right`}>
                {t["plan.legend.soc"]}
              </th>
              {judged ? (
                <>
                  <th scope="col" className={`${head} text-right`}>
                    {t["plan.col.price"]}
                  </th>
                  <th scope="col" className={head}>
                    {t["plan.col.filled"]}
                  </th>
                </>
              ) : null}
              <th scope="col" className={head}>
                <span className="sr-only">{t["why.button"]}</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {pool.orders.map((o) => (
              <tr key={o.start} className="border-t border-[var(--separator)]">
                <td className="px-2 py-0.5">
                  <time dateTime={o.start} title={`UTC ${utc(o.start)}`}>
                    {berlinTime(o.start, loc)}
                  </time>
                </td>
                <td className="px-2 py-0.5">
                  {o.side === "buy" ? t["plan.side.buy"] : t["plan.side.sell"]}
                </td>
                <td className="px-2 py-0.5 text-right">{amount(Number(o.mw), loc, "", 1)}</td>
                <td className="px-2 py-0.5 text-right">{price(o.limit, loc, "")}</td>
                <td className="px-2 py-0.5 text-right">{n(o.expected_price)}</td>
                <td className="px-2 py-0.5 text-right">{n(o.water_value)}</td>
                <td className="px-2 py-0.5 text-right">
                  {percent(String((soc.get(o.start) ?? 0) / 100), loc, 0)}
                </td>
                {judged ? (
                  <>
                    <td className="px-2 py-0.5 text-right">
                      {o.price === null || o.price === undefined ? t.none : n(o.price)}
                    </td>
                    <td className="px-2 py-0.5">
                      {o.filled ? (
                        <span>
                          <Mark tone="done" />
                          {t["plan.filled.yes"]}
                        </span>
                      ) : (
                        <span className="text-[var(--text-2)]">
                          <Mark tone="critical" />
                          {t["plan.filled.no"]}
                        </span>
                      )}
                    </td>
                  </>
                ) : null}
                <td className="px-2 py-0.5">
                  <button
                    type="button"
                    onClick={() => onWhy(o.start)}
                    className="min-h-[var(--target)] text-[var(--accent)] underline"
                  >
                    {t["why.button"]}
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </details>
  );
}

/** Every forecast's bids over the same days, best capture first: the forecast's effect on the bid. */
function BidBoard({
  t,
  loc,
  b,
  onSelect,
}: {
  t: Catalogue;
  loc: string;
  b: BacktestView;
  onSelect: (m: string) => void;
}) {
  const best = b.models[0]?.model;
  return (
    <details className="rounded-xl border border-[var(--separator)] bg-[var(--surface)] text-body">
      <summary className="cursor-pointer px-4 py-2 text-[var(--accent)]">
        {t["plan.bids"](b.models.length)}
      </summary>
      <div className="overflow-x-auto px-4 pb-3">
        <p className="m-0 mb-2 max-w-3xl text-[var(--text-2)]">{t["plan.bids.hint"]}</p>
        <table className="w-full border-collapse whitespace-nowrap tabular-nums">
          <thead>
            <tr className="text-left text-[var(--text-2)]">
              <th scope="col" className="py-1 pr-3 font-semibold">
                {t["fc.col.model"]}
              </th>
              <th scope="col" className="py-1 pr-3 font-semibold">
                {t["plan.bids.capture"]}
              </th>
              <th scope="col" className="py-1 pr-3 text-right font-semibold">
                {t["plan.bids.paper"]}
              </th>
              <th scope="col" className="py-1 pr-3 text-right font-semibold">
                {t["plan.bids.perfect"]}
              </th>
              <th scope="col" className="py-1 text-right font-semibold">
                {t["fc.col.days"]}
              </th>
            </tr>
          </thead>
          <tbody>
            {b.models.map((m) => {
              const c = m.capture ?? undefined;
              const width = c === undefined ? 0 : Math.max(0, Math.min(1, c)) * 100;
              return (
                <tr
                  key={m.model}
                  className={`border-t border-[var(--separator)] ${m.current ? "bg-[var(--fill)]" : ""}`}
                >
                  <th scope="row" className="py-1.5 pr-3 text-left font-semibold">
                    <button
                      type="button"
                      aria-pressed={m.current}
                      onClick={() => onSelect(m.model)}
                      className="text-[var(--accent)]"
                    >
                      {m.model}
                    </button>
                    {m.current ? (
                      <span className="ml-2 text-callout text-[var(--text-2)]">
                        {t["plan.bids.current"]}
                      </span>
                    ) : null}
                    {m.model === best ? (
                      <span className="ml-2 text-callout text-[var(--done)]">
                        <Mark tone="done" />
                        {t["plan.bids.best"]}
                      </span>
                    ) : null}
                    {m.builtin ? null : (
                      <span className="ml-2 text-callout text-[var(--text-2)]">
                        {t["fc.external"]}
                      </span>
                    )}
                  </th>
                  <td className="py-1.5 pr-3">
                    <span className="flex items-center gap-2">
                      <span
                        aria-hidden
                        className="inline-block h-1.5 w-24 overflow-hidden rounded-full bg-[var(--fill)]"
                      >
                        <span
                          className="block h-full rounded-full bg-[var(--chart-2)]"
                          style={{ width: `${width}%` }}
                        />
                      </span>
                      {c === undefined ? t.none : percent(String(c), loc, 0)}
                    </span>
                  </td>
                  <td className="py-1.5 pr-3 text-right">{euros(m.paper, loc)}</td>
                  <td className="py-1.5 pr-3 text-right">{euros(m.perfect, loc)}</td>
                  <td className="py-1.5 text-right">{m.days.length}</td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
    </details>
  );
}
