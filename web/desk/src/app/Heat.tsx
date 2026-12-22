// The heat site's day (047): when its CHP or heat pump runs against the day's power prices, what the
// tank holds, and what the tank saves against running without it. The plan is the server's; the
// desk shows it and explains it from its own numbers.
import { useCallback, useEffect, useRef } from "react";
import uPlot from "uplot";
import type { Problem } from "../data/api.ts";
import { api } from "../data/api.ts";
import { usePoll } from "../data/poll.ts";
import type { HeatPlanView } from "../data/schema.ts";
import { amount, euros, percent } from "../format/number.ts";
import { axisLabel, berlinHourSplits, berlinTime, utc } from "../format/time.ts";
import type { Catalogue } from "../i18n/index.ts";
import { colour } from "./chart.ts";
import { ProblemView } from "./ProblemView.tsx";
import { Mark } from "./Status.tsx";

/** Whether the daemon plans a heat site at all: without `heat.site` the panel stays away. */
export function configured(problem: Problem | undefined): boolean {
  return !(problem?.status === 404 && problem.detail?.includes("heat.site"));
}

/** The price the unit ran at, weighted by its electric power (fed in by a CHP, drawn by a heat pump:
 * either way its size), and the day's mean price. */
export function prices(v: HeatPlanView): { run: number | undefined; day: number } {
  const n = v.intervals.length || 1;
  const day = v.intervals.reduce((a, i) => a + i.price_eur_mwh, 0) / n;
  const mw = v.intervals.reduce((a, i) => a + Math.abs(i.electric_mw), 0);
  const run =
    mw > 1e-6
      ? v.intervals.reduce((a, i) => a + i.price_eur_mwh * Math.abs(i.electric_mw), 0) / mw
      : undefined;
  return { run, day };
}

export type HourRow = {
  start: string;
  price: number;
  demand: number;
  unit: number;
  boiler: number;
  load: number;
  /** The tank at the hour's end. */
  tank: number;
};

/** One row per hour: the means of its intervals, the tank at its end. */
export function hours(v: HeatPlanView): HourRow[] {
  const per = Math.max(1, Math.round(60 / v.minutes));
  const rows: HourRow[] = [];
  for (let h = 0; h < v.intervals.length; h += per) {
    const chunk = v.intervals.slice(h, h + per);
    const mean = (f: (i: (typeof chunk)[number]) => number) =>
      chunk.reduce((a, i) => a + f(i), 0) / chunk.length;
    const first = chunk[0];
    const last = chunk.at(-1);
    if (!first || !last) continue;
    rows.push({
      start: first.start,
      price: mean((i) => i.price_eur_mwh),
      demand: mean((i) => i.demand_mw),
      unit: mean((i) => i.unit_heat_mw),
      boiler: mean((i) => i.boiler_mw),
      load: mean((i) => i.load),
      tank: last.tank_mwh,
    });
  }
  return rows;
}

export function Heat({
  t,
  loc,
  day,
  model,
  clockNow,
}: {
  t: Catalogue;
  loc: string;
  day: string | undefined;
  model: string;
  clockNow: string | undefined;
}) {
  const fetchHeat = useCallback(() => api.heat(day ?? "", model), [day, model]);
  const heat = usePoll(fetchHeat, 60_000, day !== undefined);
  const refresh = heat.refresh;
  // Publication moves the plan from the forecast to the prices: refresh at once.
  useEffect(() => {
    if (clockNow !== undefined) void refresh();
  }, [clockNow, refresh]);
  if (!configured(heat.problem)) return null;
  const v = heat.data;
  if (!v) {
    return heat.problem ? (
      <section className="rounded-xl border border-[var(--separator)] bg-[var(--surface)] p-4">
        <ProblemView problem={heat.problem} />
      </section>
    ) : null;
  }
  return <HeatCard t={t} loc={loc} v={v} />;
}

function Figure({ label, value, note }: { label: string; value: string; note?: string }) {
  return (
    <div className="flex min-w-36 flex-col gap-0.5">
      <span className="text-callout font-semibold text-[var(--text-2)]">{label}</span>
      <span className="text-title1 font-semibold tabular-nums">{value}</span>
      {note ? <span className="text-callout text-[var(--text-2)]">{note}</span> : null}
    </div>
  );
}

function HeatCard({ t, loc, v }: { t: Catalogue; loc: string; v: HeatPlanView }) {
  const mw = (x: number) => amount(x, loc, "MW");
  const mwh = (x: number) => amount(x, loc, "MWh");
  const perMwh = (x: number) => amount(x, loc, "€/MWh", 0);
  const unit =
    v.unit.kind === "chp"
      ? t["heat.chp"](mw(v.unit.electric_mw), mw(v.unit.heat_mw))
      : t["heat.pump"](mw(v.unit.electric_mw), amount(v.unit.cop ?? 0, loc, "", 1).trim());
  const parts = [unit, t["heat.tank"](mwh(v.tank_mwh))];
  if (v.boiler_mw !== undefined && v.boiler_mw !== null)
    parts.push(t["heat.boiler"](mw(v.boiler_mw)));
  const saves = v.saving_eur >= 0;
  const { run, day } = prices(v);
  const levels = v.intervals.map((i) => i.tank_mwh);
  const lo = Math.min(v.start_mwh, ...levels);
  const hi = Math.max(v.start_mwh, ...levels);
  const end = levels.at(-1) ?? v.start_mwh;
  return (
    <section
      aria-labelledby="heat-site"
      className="flex flex-col gap-3 rounded-xl border border-[var(--separator)] bg-[var(--surface)] p-4"
    >
      <h2
        id="heat-site"
        className="m-0 flex flex-wrap items-baseline gap-x-2 text-title2 font-semibold"
      >
        {t["heat.heading"](v.name)}
        <span className="text-body font-normal text-[var(--text-2)]">{parts.join(" · ")}</span>
      </h2>
      <p className="m-0 text-body text-[var(--text-2)]">
        {v.prices === "published" || !v.issued_at
          ? t["heat.prices.published"]
          : t["heat.prices.forecast"](v.model, berlinTime(v.issued_at, loc))}
      </p>
      <div className="grid grid-cols-2 gap-x-6 gap-y-3 sm:flex sm:flex-wrap sm:gap-x-8">
        <Figure label={t["heat.with"]} value={euros(v.with_tank.cost_eur, loc)} />
        <Figure label={t["heat.without"]} value={euros(v.without_tank.cost_eur, loc)} />
        <Figure
          label={saves ? t["heat.saves"] : t["heat.costs"]}
          value={euros(Math.abs(v.saving_eur), loc)}
          note={
            saves
              ? t["heat.share"](percent(String(Math.abs(v.saving_share)), loc, 0))
              : t["heat.loss"]
          }
        />
      </div>
      {run !== undefined ? (
        <p className="m-0 max-w-3xl text-title3">
          {v.unit.kind === "chp"
            ? t["heat.reason.chp"](perMwh(run), perMwh(day))
            : t["heat.reason.pump"](perMwh(run), perMwh(day))}
        </p>
      ) : null}
      <HeatChart t={t} loc={loc} v={v} lo={mwh(lo)} hi={mwh(hi)} />
      <p className="m-0 text-body">
        <span className="text-[var(--done)]">
          <Mark tone="done" />
        </span>
        {t["heat.met"](mwh(lo), mwh(hi), mwh(end), mwh(v.start_mwh))}
      </p>
      {v.unit.kind === "chp" ? (
        <p className="m-0 text-callout text-[var(--text-2)]">{t["heat.minload"]}</p>
      ) : null}
      <HoursTable t={t} loc={loc} v={v} />
    </section>
  );
}

function HeatChart({
  t,
  loc,
  v,
  lo,
  hi,
}: {
  t: Catalogue;
  loc: string;
  v: HeatPlanView;
  lo: string;
  hi: string;
}) {
  const priceHost = useRef<HTMLDivElement>(null);
  const heatHost = useRef<HTMLDivElement>(null);
  const tankHost = useRef<HTMLDivElement>(null);
  const key = `${v.day}|${v.prices}|${v.issued_at}|${v.intervals.length}|${v.saving_eur}`;
  const ref = useRef(v);
  ref.current = v;
  // biome-ignore lint/correctness/useExhaustiveDependencies: rebuilt when the plan changes (key), not on every poll
  useEffect(() => {
    const p = ref.current;
    if (!priceHost.current || !heatHost.current || !tankHost.current) return;
    const xs = p.intervals.map((i) => new Date(i.start).getTime() / 1000);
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
    const quiet = { ...x, values: (_u: uPlot, splits: number[]) => splits.map(() => ""), size: 6 };
    const width = priceHost.current.clientWidth;
    const panel = (
      height: number,
      label: string,
      series: uPlot.Series[],
      data: (number | null)[][],
      into: HTMLElement,
      last = false,
      range?: uPlot.Scale["range"],
    ) =>
      new uPlot(
        {
          width,
          height,
          scales: { x: { time: false }, ...(range ? { y: { range } } : {}) },
          legend: { show: false },
          cursor: { y: false, sync: { key: `heat-${p.site}` } },
          axes: [last ? x : quiet, { ...axis, size: 56, label }],
          series: [{}, ...series],
        },
        [xs, ...data] as uPlot.AlignedData,
        into,
      );
    const charts = [
      panel(
        110,
        "€/MWh",
        [{ stroke: colour("--chart-1"), width: 2, ...step }],
        [p.intervals.map((i) => i.price_eur_mwh)],
        priceHost.current,
      ),
      // The boiler stacked on the unit: the taller bar first, the unit drawn over it.
      panel(
        120,
        "MW",
        [
          { fill: colour("--chart-3", 0.75), stroke: colour("--chart-3"), width: 0, ...bar },
          { fill: colour("--chart-2", 0.75), stroke: colour("--chart-2"), width: 0, ...bar },
          { stroke: colour("--text"), width: 1.5, ...step },
        ],
        [
          p.intervals.map((i) => (i.boiler_mw > 1e-4 ? i.unit_heat_mw + i.boiler_mw : null)),
          p.intervals.map((i) => (i.unit_heat_mw > 1e-4 ? i.unit_heat_mw : null)),
          p.intervals.map((i) => i.demand_mw),
        ],
        heatHost.current,
      ),
      panel(
        90,
        "MWh",
        [{ stroke: colour("--chart-4"), fill: colour("--chart-4", 0.18), width: 2 }],
        [p.intervals.map((i) => i.tank_mwh)],
        tankHost.current,
        true,
        [0, p.tank_mwh],
      ),
    ];
    const resize = () => {
      const w = priceHost.current?.clientWidth ?? 600;
      for (const c of charts) c.setSize({ width: w, height: c.height });
    };
    window.addEventListener("resize", resize);
    return () => {
      window.removeEventListener("resize", resize);
      for (const c of charts) c.destroy();
    };
  }, [key, loc, t]);
  const swatch = (cls: string, label: string) => (
    <li className="flex items-center gap-1.5">
      <span aria-hidden className={cls} />
      {label}
    </li>
  );
  return (
    <div className="flex flex-col gap-1">
      <div ref={priceHost} role="img" aria-label={t["heat.chart.price"](v.name)} />
      <div ref={heatHost} role="img" aria-label={t["heat.chart.heat"](v.name)} />
      <div ref={tankHost} role="img" aria-label={t["heat.chart.tank"](v.name, lo, hi)} />
      <ul className="m-0 flex list-none flex-wrap gap-x-4 p-0 text-callout text-[var(--text-2)]">
        {swatch("inline-block h-0.5 w-4 bg-[var(--chart-1)]", t["heat.legend.price"])}
        {swatch("inline-block h-3 w-3 bg-[var(--chart-2)]", t["heat.legend.unit"])}
        {v.boiler_mw
          ? swatch("inline-block h-3 w-3 bg-[var(--chart-3)]", t["heat.legend.boiler"])
          : null}
        {swatch("inline-block h-0.5 w-4 bg-[var(--text)]", t["heat.legend.demand"])}
        {swatch("inline-block h-3 w-3 bg-[var(--chart-4)] opacity-60", t["heat.legend.tank"])}
      </ul>
    </div>
  );
}

function HoursTable({ t, loc, v }: { t: Catalogue; loc: string; v: HeatPlanView }) {
  const n = (x: number, d = 2) => amount(x, loc, "", d).trim();
  const head = "px-2 py-1 font-semibold";
  return (
    <details className="text-body">
      <summary className="cursor-pointer text-[var(--accent)]">{t["heat.table"]}</summary>
      <div className="overflow-x-auto">
        <table className="mt-2 w-full border-collapse whitespace-nowrap tabular-nums">
          <thead>
            <tr className="text-left text-[var(--text-2)]">
              <th scope="col" className={head}>
                {t["heat.col.hour"]}
              </th>
              {(["price", "demand", "unit", "boiler", "tank"] as const).map((c) => (
                <th key={c} scope="col" className={`${head} text-right`}>
                  {t[`heat.col.${c}`]}
                </th>
              ))}
              <th scope="col" className={`${head} text-right`}>
                {t["heat.col.load"]}
              </th>
            </tr>
          </thead>
          <tbody>
            {hours(v).map((h) => (
              <tr key={h.start} className="border-t border-[var(--separator)]">
                <td className="px-2 py-0.5">
                  <time dateTime={h.start} title={`UTC ${utc(h.start)}`}>
                    {berlinTime(h.start, loc)}
                  </time>
                </td>
                <td className="px-2 py-0.5 text-right">{n(h.price, 1)}</td>
                <td className="px-2 py-0.5 text-right">{n(h.demand)}</td>
                <td className="px-2 py-0.5 text-right">{n(h.unit)}</td>
                <td className="px-2 py-0.5 text-right">{n(h.boiler)}</td>
                <td className="px-2 py-0.5 text-right">{n(h.tank, 1)}</td>
                <td className="px-2 py-0.5 text-right">{percent(String(h.load), loc, 0)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </details>
  );
}
