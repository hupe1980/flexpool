// The Zeitstrahl's lanes (042): under the prices, one pool's planned position and, once asked,
// a what-if's variant and its delta — on the price chart's time axis, with one shared cursor.
// The what-if is a question the server answers on the plan's own scenarios (036); the desk asks
// it once per change of pool, model, risk or change, never per poll (042-zeitstrahl-lanes/SR-001).
import { useCallback, useEffect, useRef, useState } from "react";
import uPlot from "uplot";
import type { Problem } from "../data/api.ts";
import { api } from "../data/api.ts";
import { usePoll } from "../data/poll.ts";
import type { PoolPlanView, WhatIfView } from "../data/schema.ts";
import { amount, euros, signedEuros } from "../format/number.ts";
import { axisLabel, berlinHourSplits, berlinTime } from "../format/time.ts";
import type { Catalogue } from "../i18n/index.ts";
import { colour, markers } from "./chart.ts";
import { reservedPerUnit, reserveSummary, socSummary } from "./lanes.ts";
import { ProblemView } from "./ProblemView.tsx";
import { verdict } from "./Warum.tsx";

/** The cursor sync key every chart on the Zeitstrahl shares. */
export const SYNC = "zeitstrahl";
/** The y axis's width on every lane, so their plot areas line up with the price chart's. */
export const Y_AXIS = 56;
const EPS = 0.005;

type Props = {
  t: Catalogue;
  loc: string;
  day: string;
  model: string;
  risk: string;
  clockNow: string | undefined;
  pool: string | undefined;
  wi: string | undefined;
  setChoice: (patch: { pool?: string | undefined; wi?: string | undefined }) => void;
  /** The now instant and the gates, drawn on every lane as on the price chart. */
  now: () => number | undefined;
  gates: () => number[];
};

const secs = (s: string) => new Date(s).getTime() / 1000;
const net = (s: { charge_mw: number; discharge_mw: number }) => s.discharge_mw - s.charge_mw;

/** One lane: a uPlot on the shared axis, rebuilt only when `dataKey` changes. */
function Lane({
  label,
  height,
  dataKey,
  build,
  onHover,
  plugin,
  clockNow,
}: {
  label: string;
  height: number;
  dataKey: string;
  build: () => { opts: Omit<uPlot.Options, "width" | "height">; data: uPlot.AlignedData };
  onHover: (i: number | undefined) => void;
  /** The now line and the gates (`markers`), shared with the price chart. */
  plugin: uPlot.Plugin;
  /** A new clock instant redraws the markers without rebuilding the lane. */
  clockNow: string | undefined;
}) {
  const host = useRef<HTMLDivElement>(null);
  const plot = useRef<uPlot | null>(null);
  const pluginRef = useRef(plugin);
  pluginRef.current = plugin;
  const buildRef = useRef(build);
  buildRef.current = build;
  const hoverRef = useRef(onHover);
  hoverRef.current = onHover;
  // biome-ignore lint/correctness/useExhaustiveDependencies: rebuilt when the data itself changes (dataKey)
  useEffect(() => {
    if (!host.current) return;
    const { opts, data } = buildRef.current();
    const chart = new uPlot(
      {
        ...opts,
        plugins: [pluginRef.current],
        width: host.current.clientWidth,
        height,
        legend: { show: false },
        cursor: { y: false, points: { size: 6 }, sync: { key: SYNC } },
        hooks: { setCursor: [(u) => hoverRef.current(u.cursor.idx ?? undefined)] },
      },
      data,
      host.current,
    );
    plot.current = chart;
    const resize = () => chart.setSize({ width: host.current?.clientWidth ?? 600, height });
    window.addEventListener("resize", resize);
    return () => {
      window.removeEventListener("resize", resize);
      chart.destroy();
      plot.current = null;
    };
  }, [dataKey, height]);
  useEffect(() => {
    if (clockNow !== undefined) plot.current?.redraw(false);
  }, [clockNow]);
  return <div ref={host} role="img" aria-label={label} className="w-full" />;
}

function axes(loc: string, unit: string): uPlot.Axis[] {
  return [
    {
      stroke: colour("--text-2"),
      grid: { stroke: colour("--separator") },
      ticks: { stroke: colour("--separator") },
      splits: (u, _i, min, max) => berlinHourSplits(min, max, u.width < 560 ? 6 : 3),
      values: (_u, splits) => splits.map((s) => axisLabel(s, loc)),
    },
    {
      stroke: colour("--text-2"),
      grid: { stroke: colour("--separator") },
      ticks: { stroke: colour("--separator") },
      label: unit,
      size: Y_AXIS,
    },
  ];
}

/** "Sells in 12 quarter hours (up to 4 MW), buys in 9 (up to 3.5 MW)": the lane in words. */
function summary(t: Catalogue, loc: string, p: PoolPlanView): string {
  const nets = p.steps.map(net);
  const sells = nets.filter((n) => n > EPS);
  const buys = nets.filter((n) => n < -EPS);
  const position = t["lanes.summary"](
    p.name,
    sells.length,
    amount(Math.max(0, ...sells), loc, "MW"),
    buys.length,
    amount(Math.max(0, ...buys.map(Math.abs)), loc, "MW"),
  );
  const r = reserveSummary(p.reserve);
  const held = (hs: { mw: number; from: string; to: string }[]) =>
    hs
      .map((h) =>
        t["lanes.reserve.held"](
          amount(h.mw, loc, "MW"),
          berlinTime(h.from, loc),
          berlinTime(h.to, loc),
        ),
      )
      .join(", ");
  return r ? `${position} ${t["lanes.reserve.summary"](held(r.up), held(r.down))}` : position;
}

/** "Charge between 10 % (03:45) and 90 % (09:00)": the state-of-charge lane in words. */
function socLabel(t: Catalogue, loc: string, p: PoolPlanView): string {
  const s = socSummary(p.steps);
  return s
    ? t["lanes.soc.summary"](
        amount(s.min, loc, "%", 0),
        berlinTime(s.minAt, loc),
        amount(s.max, loc, "%", 0),
        berlinTime(s.maxAt, loc),
      )
    : t["lanes.soc.title"];
}

export function Lanes(props: Props) {
  const { t, loc, day, model, risk, clockNow, pool, wi, setChoice } = props;
  const instants = useRef({ now: props.now, gates: props.gates });
  instants.current = { now: props.now, gates: props.gates };
  const [plugin] = useState(() =>
    markers(
      () => instants.current.now(),
      () => instants.current.gates(),
    ),
  );
  const fetchPlan = useCallback(() => api.plan(day, model, risk), [day, model, risk]);
  const plan = usePoll(fetchPlan, 15_000);
  const refresh = plan.refresh;
  useEffect(() => {
    if (clockNow !== undefined) void refresh();
  }, [clockNow, refresh]);

  const pools = plan.data?.pools ?? [];
  const current = pools.find((p) => p.pool === pool) ?? pools[0];
  const offered = current?.what_ifs ?? [];
  const asked = wi && offered.includes(wi) ? wi : undefined;
  // A re-issued plan is a change; a poll returning the same plan is not.
  const issued = plan.data?.issued_at;

  const [answer, setAnswer] = useState<WhatIfView | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);
  const poolId = current?.pool;
  // biome-ignore lint/correctness/useExhaustiveDependencies: `issued` re-asks for a re-issued plan only
  useEffect(() => {
    setAnswer(null);
    setProblem(null);
    if (!asked || !poolId) return;
    let live = true;
    void api.whatIf(day, model, risk, poolId, undefined, asked).then((r) => {
      if (!live) return;
      if (r.ok) setAnswer(r.data);
      else setProblem(r.problem);
    });
    return () => {
      live = false;
    };
  }, [day, model, risk, poolId, asked, issued]);

  const [hover, setHover] = useState<number | undefined>();
  if (!current) return null;
  const steps = current.steps;
  const xs = steps.map((s) => secs(s.start));
  const variant = answer && answer.pool === current.pool ? answer : null;
  const deltas = variant ? variant.units.map((u) => u.variant_mw - u.plan_mw) : [];
  const changed = deltas.some((d) => Math.abs(d) > EPS);
  const most = Math.max(EPS, ...deltas.map(Math.abs));
  const reach = most * 1.15;
  const label = (c: string) => t[`whatif.change.${c}` as "whatif.change.no-reserve"] ?? c;

  const steppedPaths = uPlot.paths.stepped?.({ align: 1 });
  const barPaths = uPlot.paths.bars?.({ size: [0.7, 24] });
  const stepped = steppedPaths ? { paths: steppedPaths } : {};
  const bars = barPaths ? { paths: barPaths } : {};
  const positionKey = `${current.pool}|${issued}|${variant?.change ?? ""}|${current.reserve.length}|${loc}`;
  // The headroom (043): the plannable power at ±P (048), and inside it what the reserve leaves.
  const power = current.power_mw;
  const reserved = reservedPerUnit(steps, current.reserve, power);
  const holds = current.reserve.length > 0;

  const hoverText = (() => {
    if (hover === undefined) return "";
    const s = steps[hover];
    if (!s) return "";
    const parts = [
      berlinTime(s.start, loc),
      `${t["lanes.plan"]} ${amount(net(s), loc, "MW")}`,
      variant?.units[hover]
        ? `${t["lanes.variant"]} ${amount(variant.units[hover].variant_mw, loc, "MW")}`
        : "",
      (reserved.up[hover] ?? 0) > 0 || (reserved.down[hover] ?? 0) > 0
        ? t["lanes.reserve.hover"](
            amount(reserved.up[hover] ?? 0, loc, "MW"),
            amount(reserved.down[hover] ?? 0, loc, "MW"),
          )
        : "",
      t["lanes.soc"](amount(s.soc_percent, loc, "%", 0)),
    ];
    return parts.filter(Boolean).join(" · ");
  })();

  return (
    <section aria-labelledby="lanes-h" className="flex flex-col gap-2">
      <div className="flex flex-wrap items-end justify-between gap-3">
        <h2 id="lanes-h" className="m-0 text-base font-semibold">
          {t["lanes.title"](current.name)}
        </h2>
        {pools.length > 1 ? (
          <label className="flex flex-col gap-1 text-sm">
            <span className="text-[var(--text-2)]">{t["lanes.pool"]}</span>
            <select
              value={current.pool}
              aria-label={t["lanes.pool"]}
              onChange={(e) => setChoice({ pool: e.target.value, wi: undefined })}
              className="rounded-md border border-[var(--separator)] bg-[var(--surface)] px-2 py-1 text-[var(--text)]"
            >
              {pools.map((p) => (
                <option key={p.pool} value={p.pool}>
                  {p.name}
                </option>
              ))}
            </select>
          </label>
        ) : null}
      </div>
      <Lane
        label={summary(t, loc, current)}
        height={150}
        dataKey={positionKey}
        onHover={setHover}
        plugin={plugin}
        clockNow={clockNow}
        build={() => {
          const limit = { stroke: colour("--text-2", 0.35), width: 1, dash: [2, 3], ...stepped };
          const edge = { stroke: "transparent", width: 0, ...stepped };
          // 1 +P, 2 +P minus reserve up, 3 −P plus reserve down, 4 −P; then the plan and the variant.
          const series: uPlot.Series[] = [{}, limit, edge, edge, limit];
          const data: uPlot.AlignedData = [
            xs,
            xs.map(() => power),
            reserved.up.map((r) => power - r),
            reserved.down.map((r) => r - power),
            xs.map(() => -power),
          ];
          series.push({
            stroke: colour("--series-1"),
            fill: colour("--series-1", 0.12),
            width: 2,
            ...stepped,
          });
          data.push(steps.map(net));
          if (variant) {
            series.push({ stroke: colour("--series-2"), width: 1.5, dash: [5, 4], ...stepped });
            data.push(variant.units.map((u) => u.variant_mw));
          }
          const band = colour("--series-3", 0.22);
          return {
            opts: {
              scales: { x: { time: false } },
              axes: axes(loc, "MW"),
              series,
              bands: holds
                ? [
                    { series: [1, 2], fill: band },
                    { series: [3, 4], fill: band },
                  ]
                : [],
            },
            data,
          };
        }}
      />
      <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-[var(--text-2)]">
        <span className="flex items-center gap-1.5">
          <span aria-hidden className="inline-block h-0.5 w-4 bg-[var(--series-1)]" />
          {t["lanes.legend.plan"]}
        </span>
        {variant ? (
          <span className="flex items-center gap-1.5">
            <span
              aria-hidden
              className="inline-block h-0 w-4 border-t-2 border-dashed border-[var(--series-2)]"
            />
            {t["lanes.legend.variant"](label(variant.change))}
          </span>
        ) : null}
        <span className="flex items-center gap-1.5">
          <span
            aria-hidden
            className="inline-block h-0 w-4 border-t border-dotted border-[var(--text-2)]"
          />
          {t["lanes.legend.power"](amount(power, loc, "MW"))}
        </span>
        {holds ? (
          <span className="flex items-center gap-1.5">
            <span aria-hidden className="inline-block h-3 w-4 bg-[var(--series-3)] opacity-25" />
            {t["lanes.legend.reserve"]}
          </span>
        ) : null}
        <span aria-live="polite" className="tabular-nums">
          {hoverText}
        </span>
      </div>
      <Lane
        label={socLabel(t, loc, current)}
        height={100}
        dataKey={`${current.pool}|${issued}|soc|${loc}`}
        onHover={setHover}
        plugin={plugin}
        clockNow={clockNow}
        build={() => {
          const [x, y] = axes(loc, "%");
          return {
            opts: {
              scales: { x: { time: false }, y: { range: () => [0, 100] } },
              // The usable window, as on *Plan*: 10 % to 90 %.
              axes: [x ?? {}, { ...y, splits: () => [10, 90] }],
              series: [
                {},
                {
                  stroke: colour("--series-4"),
                  fill: colour("--series-4", 0.18),
                  width: 2,
                },
              ],
            },
            data: [xs, steps.map((s) => s.soc_percent)],
          };
        }}
      />
      {offered.length > 0 ? (
        <div className="flex flex-col gap-2">
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-sm text-[var(--text-2)]">{t["whatif.title"]}</span>
            {offered.map((c) => (
              <button
                key={c}
                type="button"
                aria-pressed={asked === c}
                onClick={() => setChoice({ wi: asked === c ? undefined : c })}
                className="rounded-full border border-[var(--separator)] px-3 py-0.5 text-sm aria-pressed:border-[var(--accent)] aria-pressed:bg-[var(--fill-strong)]"
              >
                {label(c)}
              </button>
            ))}
          </div>
          <div role="status" aria-live="polite" className="flex flex-col gap-2">
            {!asked ? null : variant ? (
              <>
                <p className="m-0 text-[15px] leading-relaxed">{verdict(t, loc, variant)}</p>
                <p className="m-0 flex flex-wrap gap-x-4 text-sm text-[var(--text-2)] tabular-nums">
                  {(
                    [
                      [t["whatif.expected"], variant.plan.expected, variant.variant.expected],
                      [t["whatif.cvar"], variant.plan.cvar10, variant.variant.cvar10],
                    ] as const
                  ).map(([name, before, after]) => (
                    <span key={name}>
                      {name} {euros(before, loc)} → {euros(after, loc)}{" "}
                      <span className="font-medium text-[var(--text)]">
                        ({signedEuros(after - before, loc)})
                      </span>
                    </span>
                  ))}
                </p>
                {changed ? (
                  <Lane
                    label={t["lanes.delta.label"](label(variant.change))}
                    height={130}
                    dataKey={`${positionKey}|delta`}
                    onHover={setHover}
                    plugin={plugin}
                    clockNow={clockNow}
                    build={() => ({
                      opts: {
                        // Symmetric around zero, sized to the largest change: up and down read alike.
                        scales: {
                          x: { time: false },
                          y: { range: () => [-reach, reach] },
                        },
                        axes: (() => {
                          const [x, y] = axes(loc, t["lanes.delta"]);
                          return [
                            x ?? {},
                            {
                              ...y,
                              splits: () => [-most, 0, most],
                              values: (_u, splits) =>
                                splits.map((v) => amount(v, loc, "", 1).trim()),
                            },
                          ];
                        })(),
                        series: [
                          {},
                          { fill: colour("--series-1"), stroke: colour("--series-1"), ...bars },
                          { fill: colour("--series-2"), stroke: colour("--series-2"), ...bars },
                        ],
                      },
                      data: [
                        xs,
                        deltas.map((d) => (d > EPS ? d : null)),
                        deltas.map((d) => (d < -EPS ? d : null)),
                      ],
                    })}
                  />
                ) : null}
                <p className="m-0 text-xs text-[var(--text-2)]">{t["lanes.delta.legend"]}</p>
              </>
            ) : problem ? (
              <ProblemView problem={problem} />
            ) : (
              <p className="m-0 text-sm text-[var(--text-2)]">{t["whatif.calculating"]}</p>
            )}
          </div>
        </div>
      ) : null}
    </section>
  );
}
