// Zeitstrahl: the replayed day on one time axis — the forecast fan (what was expected, with its
// uncertainty), the prices once published, the now line and every gate; below, how good the
// forecasts have been. Nothing is drawn that was not known at the test clock.
import { useCallback, useEffect, useRef, useState } from "react";
import uPlot from "uplot";
import "uplot/dist/uPlot.min.css";
import { api } from "../data/api.ts";
import type { Live } from "../data/poll.ts";
import { quality, useNow, usePoll } from "../data/poll.ts";
import type { ClockView, DayAheadView, ForecastView, LadderView } from "../data/schema.ts";
import { percent, price } from "../format/number.ts";
import { axisLabel, berlinHourSplits, berlinTime, utc } from "../format/time.ts";
import type { Catalogue } from "../i18n/index.ts";
import { type Lang, locale, useT } from "../i18n/index.ts";
import { colour, markers } from "./chart.ts";
import { Lanes, SYNC, Y_AXIS } from "./Lanes.tsx";
import { ProblemView } from "./ProblemView.tsx";
import { age } from "./parts.tsx";

function ruleStatus(t: Catalogue, status: string): string {
  return status === "checked"
    ? t["rule.checked"]
    : status === "unverified"
      ? t["rule.unverified"]
      : status;
}

type Props = {
  lang: Lang;
  clock: Live<ClockView>;
  dayAhead: Live<DayAheadView>;
  gates: { at: string; label: string }[];
  onNext: () => void;
  canAdvance: boolean;
  day: string | undefined;
  model: string;
  setModel: (m: string) => void;
  /** The lanes' pool, risk and what-if, from the URL (042). */
  risk: string;
  pool: string | undefined;
  wi: string | undefined;
  setChoice: (patch: { pool?: string | undefined; wi?: string | undefined }) => void;
};

/** The nine deciles q10…q90; the fifth is the median. */
const DECILES = [0, 1, 2, 3, 4, 5, 6, 7, 8] as const;
const MEDIAN = 4;

export function Zeitstrahl(props: Props) {
  const { lang, clock, dayAhead, gates, onNext, canAdvance, model, setModel } = props;
  const { risk, pool, wi, setChoice } = props;
  const t = useT();
  const loc = locale(lang);
  const now = useNow();
  const stale = dayAhead.data !== undefined && quality(dayAhead, now) === "stale";
  const host = useRef<HTMLDivElement>(null);
  const plot = useRef<uPlot | null>(null);
  const [hover, setHover] = useState<string | undefined>();
  const nowRef = useRef<number | undefined>(undefined);
  const gatesRef = useRef<number[]>([]);
  nowRef.current = clock.data ? new Date(clock.data.now).getTime() / 1000 : undefined;
  gatesRef.current = gates.map((g) => new Date(g.at).getTime() / 1000);

  const day = props.day ?? dayAhead.data?.day;
  const fetchForecast = useCallback(() => api.forecast(day ?? "", model), [day, model]);
  const forecast = usePoll(fetchForecast, 15_000, day !== undefined);
  const ladder = usePoll(api.ladder, 30_000);
  // A new clock instant means a new forecast and new scores: refresh at once.
  const clockNow = clock.data?.now;
  const refreshForecast = forecast.refresh;
  const refreshLadder = ladder.refresh;
  useEffect(() => {
    if (clockNow !== undefined) {
      void refreshForecast();
      void refreshLadder();
    }
  }, [clockNow, refreshForecast, refreshLadder]);

  const da = dayAhead.data;
  const fc = forecast.data;
  // Each poll returns a new object; the chart is rebuilt only when the data itself changes.
  const dataKey = `${da?.day}|${da?.known_at}|${da?.prices.length}|${fc?.model}|${fc?.issued_at}|${fc?.day}`;
  const dataRef = useRef({ da, fc });
  dataRef.current = { da, fc };
  const pending =
    dayAhead.problem?.code === "not-yet-known" ? dayAhead.problem.available_at : undefined;
  const drawable = Boolean(da || fc);

  // biome-ignore lint/correctness/useExhaustiveDependencies: rebuilt when the data itself changes (dataKey), not on every poll
  useEffect(() => {
    const { da, fc } = dataRef.current;
    if (!host.current || (!da && !fc)) return;
    // The forecast's intervals carry the axis; published prices are placed on it by start.
    const starts = fc ? fc.intervals.map((i) => i.start) : (da?.prices ?? []).map((p) => p.start);
    const xs = starts.map((s) => new Date(s).getTime() / 1000);
    const priceAt = new Map((da?.prices ?? []).map((p) => [p.start, Number(p.price)]));
    // Display only: the chart needs numbers; the exact decimals are in the table.
    const ys = starts.map((s) => priceAt.get(s) ?? null);
    const qs = DECILES.map((k) => (fc ? fc.intervals.map((i) => i.q[k] ?? null) : []));
    const stepped = uPlot.paths.stepped;
    const step = stepped ? { paths: stepped({ align: 1 }) } : {};
    // Four nested central intervals, each a thin wash: the fan darkens towards the median.
    const band = colour("--series-2", 0.11);
    const series: uPlot.Series[] = [{}, { stroke: colour("--series-1"), width: 2, ...step }];
    const data: uPlot.AlignedData = [xs, ys];
    if (fc) {
      for (const k of DECILES) {
        series.push(
          k === MEDIAN
            ? { stroke: colour("--series-2"), width: 1.5, dash: [5, 4], ...step }
            : { stroke: "transparent", width: 0, ...step },
        );
        data.push(qs[k] ?? []);
      }
    }
    const opts: uPlot.Options = {
      width: host.current.clientWidth,
      height: 320,
      scales: { x: { time: false } },
      legend: { show: false },
      cursor: { y: false, points: { size: 7 }, sync: { key: SYNC } },
      axes: [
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
          label: t["zeit.unit"],
          size: Y_AXIS,
        },
      ],
      series,
      // Series indexes: 1 price, 2…10 q10…q90 (6 the median); bands 80, 60, 40 and 20 %.
      bands: fc
        ? [
            { series: [10, 2], fill: band },
            { series: [9, 3], fill: band },
            { series: [8, 4], fill: band },
            { series: [7, 5], fill: band },
          ]
        : [],
      plugins: [
        markers(
          () => nowRef.current,
          () => gatesRef.current,
        ),
      ],
      hooks: {
        setCursor: [
          (u) => {
            const i = u.cursor.idx;
            if (i === null || i === undefined) return setHover(undefined);
            const start = starts[i];
            const p = da?.prices.find((x) => x.start === start);
            const q = fc?.intervals[i]?.q;
            const parts = [
              start ? berlinTime(start, loc) : "",
              p ? price(p.price, loc) : "",
              q
                ? `${t["zeit.col.q50"]} ${price(String(q[MEDIAN]), loc)} (${price(String(q[0]), loc, "")}–${price(String(q[8]), loc, "")})`
                : "",
            ].filter(Boolean);
            setHover(parts.join(" · "));
          },
        ],
      },
    };
    plot.current = new uPlot(opts, data, host.current);
    const resize = () =>
      plot.current?.setSize({ width: host.current?.clientWidth ?? 600, height: 320 });
    window.addEventListener("resize", resize);
    return () => {
      window.removeEventListener("resize", resize);
      plot.current?.destroy();
      plot.current = null;
    };
  }, [dataKey, loc, t]);

  // Redraw the markers when the clock moves, without rebuilding the chart.
  useEffect(() => {
    if (clockNow !== undefined) plot.current?.redraw(false);
  }, [clockNow]);

  const row = ladder.data?.rows.find((r) => r.model === model);
  const dayScore = row?.scores.find((s) => s.day === day);
  // The day against the reference's: one ratio, as the board's, not a mean of quarter-hours.
  const reference = ladder.data?.reference ?? "";
  const refDay = ladder.data?.rows
    .find((r) => r.model === reference)
    ?.scores.find((s) => s.day === day);
  const relDay =
    dayScore && refDay && refDay.mae > 0 && model !== reference
      ? t["fc.rel"](
          percent(String(Math.abs(1 - dayScore.mae / refDay.mae)), loc, 0),
          dayScore.mae <= refDay.mae,
          reference,
        )
      : "";

  return (
    <div className="mx-auto flex max-w-5xl flex-col gap-4 p-4 sm:p-6">
      <div className="flex flex-wrap items-baseline justify-between gap-3">
        <h1 className="m-0 text-2xl font-semibold tracking-tight">{t["zeit.heading"]}</h1>
        <div className="flex flex-wrap items-end gap-3">
          {fc ? (
            <label className="flex flex-col gap-1 text-sm">
              <span className="text-[var(--text-2)]">{t["fc.model"]}</span>
              <select
                value={model}
                onChange={(e) => setModel(e.target.value)}
                className="rounded-md border border-[var(--separator)] bg-[var(--surface)] px-2 py-1 text-[var(--text)]"
              >
                {fc.models.map((m) => (
                  <option key={m} value={m}>
                    {m}
                  </option>
                ))}
              </select>
            </label>
          ) : null}
          {clock.data ? (
            <button
              type="button"
              onClick={onNext}
              disabled={!canAdvance}
              title={canAdvance ? undefined : t["action.next.ended"]}
              className="rounded-lg bg-[var(--accent)] px-3 py-1.5 text-sm font-medium text-[var(--text-on-accent)] disabled:opacity-40"
            >
              {t["action.next"]} <kbd>n</kbd>
            </button>
          ) : null}
        </div>
      </div>

      <section
        aria-label={day ? t["fc.chart"](day) : t["zeit.heading"]}
        className={`rounded-xl border border-[var(--separator)] bg-[var(--surface)] p-4 ${stale ? "stale" : ""}`}
        data-quality={stale ? "stale" : "live"}
      >
        {!fc && forecast.problem && da ? (
          <p className="m-0 mb-2 text-sm text-[var(--text-2)]">{t["fc.none"]}</p>
        ) : null}
        {fc ? (
          <p className="m-0 mb-2 flex flex-wrap gap-x-3 text-sm text-[var(--text-2)]">
            <span>{t["fc.issued"](fc.model, berlinTime(fc.issued_at, loc))}</span>
            {fc.late ? <span className="font-medium text-[var(--p2)]">{t["fc.late"]}</span> : null}
            {dayScore ? (
              <span className="font-medium text-[var(--text)]">
                {t["fc.quality"](
                  percent(String(dayScore.coverage80), loc),
                  price(dayScore.mae.toFixed(2), loc),
                  relDay,
                )}
              </span>
            ) : pending ? (
              <span>{t["fc.pending"](berlinTime(pending, loc))}</span>
            ) : null}
          </p>
        ) : null}
        {drawable ? (
          <>
            <div ref={host} role="img" aria-label={day ? t["fc.chart"](day) : t["zeit.heading"]} />
            {fc ? (
              <ul className="m-0 mt-2 flex list-none flex-wrap gap-x-4 p-0 text-xs text-[var(--text-2)]">
                <li className="flex items-center gap-1.5">
                  <span aria-hidden className="inline-block h-0.5 w-4 bg-[var(--series-1)]" />
                  {t["fc.legend.price"]}
                </li>
                <li className="flex items-center gap-1.5">
                  <span
                    aria-hidden
                    className="inline-block h-0 w-4 border-t-2 border-dashed border-[var(--series-2)]"
                  />
                  {t["fc.legend.median"]}
                </li>
                <li className="flex items-center gap-1.5">
                  <span
                    aria-hidden
                    className="inline-block h-3 w-4 bg-[var(--series-2)] opacity-15"
                  />
                  {t["fc.legend.band80"]}
                </li>
                <li className="flex items-center gap-1.5">
                  <span aria-hidden className="inline-flex h-3 w-4">
                    <span className="h-full w-1/3 bg-[var(--series-2)] opacity-25" />
                    <span className="h-full w-1/3 bg-[var(--series-2)] opacity-35" />
                    <span className="h-full w-1/3 bg-[var(--series-2)] opacity-45" />
                  </span>
                  {t["fc.legend.inner"]}
                </li>
              </ul>
            ) : null}
            {/* No live region: the hover text follows the mouse and the age ticks every second;
                keyboard and screen-reader users read the table below. */}
            <p className="m-0 mt-2 flex flex-wrap justify-between gap-2 text-sm text-[var(--text-2)]">
              <span>{hover ?? " "}</span>
              {da ? (
                <span>
                  {t["zeit.rule"](da.mtu_rule.rule, ruleStatus(t, da.mtu_rule.status))} ·{" "}
                  {age(t, dayAhead.fetchedAt, now)}
                </span>
              ) : null}
            </p>
            {fc && day ? (
              <div className="mt-4 border-t border-[var(--separator)] pt-4">
                <Lanes
                  t={t}
                  loc={loc}
                  day={day}
                  model={model}
                  risk={risk}
                  clockNow={clockNow}
                  pool={pool}
                  wi={wi}
                  setChoice={setChoice}
                  now={() => nowRef.current}
                  gates={() => gatesRef.current}
                />
              </div>
            ) : null}
            <DataTable t={t} loc={loc} da={da} fc={fc} day={day} />
          </>
        ) : pending ? (
          <p className="m-0 py-16 text-center text-[var(--text-2)]">
            <time dateTime={pending} title={`UTC ${utc(pending)}`}>
              {t["zeit.pending"](berlinTime(pending, loc))}
            </time>
          </p>
        ) : dayAhead.problem ? (
          <ProblemView problem={dayAhead.problem} />
        ) : (
          <p className="m-0 py-16 text-center text-[var(--text-2)]">{t.loading}</p>
        )}
      </section>

      {gates.length > 0 ? (
        <ol className="m-0 flex list-none flex-wrap gap-x-6 gap-y-1 p-0 text-sm text-[var(--text-2)]">
          {gates.map((g) => (
            <li key={g.at + g.label}>
              <time dateTime={g.at} title={`UTC ${utc(g.at)}`}>
                {berlinTime(g.at, loc)}
              </time>{" "}
              {g.label}
            </li>
          ))}
        </ol>
      ) : null}

      {ladder.data && ladder.data.rows.length > 0 ? (
        <LadderTable t={t} loc={loc} l={ladder.data} selected={model} onSelect={setModel} />
      ) : null}
    </div>
  );
}

function DataTable({
  t,
  loc,
  da,
  fc,
  day,
}: {
  t: Catalogue;
  loc: string;
  da: DayAheadView | undefined;
  fc: ForecastView | undefined;
  day: string | undefined;
}) {
  const starts = fc ? fc.intervals.map((i) => i.start) : (da?.prices ?? []).map((p) => p.start);
  const prices = new Map((da?.prices ?? []).map((p) => [p.start, p.price]));
  const q = new Map((fc?.intervals ?? []).map((i) => [i.start, i.q]));
  const n = (v: number | undefined) => (v === undefined ? t.none : price(String(v), loc, ""));
  return (
    <details className="mt-3 text-sm">
      <summary className="cursor-pointer text-[var(--accent)]">{t["zeit.table"]}</summary>
      <table className="mt-2 w-full border-collapse tabular-nums">
        <caption className="sr-only">{day ? t["fc.chart"](day) : ""}</caption>
        <thead>
          <tr className="text-left text-[var(--text-2)]">
            <th scope="col" className="py-1 font-medium">
              {t["zeit.col.quarter"]}
            </th>
            <th scope="col" className="py-1 text-right font-medium">
              {t["zeit.col.price"]}
            </th>
            {fc ? (
              <>
                <th scope="col" className="py-1 text-right font-medium">
                  {t["zeit.col.q10"]}
                </th>
                <th scope="col" className="py-1 text-right font-medium">
                  {t["zeit.col.q50"]}
                </th>
                <th scope="col" className="py-1 text-right font-medium">
                  {t["zeit.col.q90"]}
                </th>
              </>
            ) : null}
          </tr>
        </thead>
        <tbody>
          {starts.map((s) => {
            const p = prices.get(s);
            const qs = q.get(s);
            return (
              <tr key={s} className="border-t border-[var(--separator)]">
                <td className="py-0.5">
                  <time dateTime={s} title={`UTC ${utc(s)}`}>
                    {berlinTime(s, loc)}
                  </time>
                </td>
                <td className="py-0.5 text-right">{p ? price(p, loc) : t.none}</td>
                {qs ? (
                  <>
                    <td className="py-0.5 text-right">{n(qs[0])}</td>
                    <td className="py-0.5 text-right">{n(qs[MEDIAN])}</td>
                    <td className="py-0.5 text-right">{n(qs[8])}</td>
                  </>
                ) : null}
              </tr>
            );
          })}
        </tbody>
      </table>
    </details>
  );
}

function LadderTable({
  t,
  loc,
  l,
  selected,
  onSelect,
}: {
  t: Catalogue;
  loc: string;
  l: LadderView;
  selected: string;
  onSelect: (m: string) => void;
}) {
  const days = l.days.length;
  const num = (v: number) => new Intl.NumberFormat(loc, { maximumFractionDigits: 2 }).format(v);
  const ratio = (v: number | null | undefined) =>
    v === null || v === undefined
      ? t.none
      : new Intl.NumberFormat(loc, { minimumFractionDigits: 3, maximumFractionDigits: 3 }).format(
          v,
        );
  const pct = (v: number) => percent(String(v), loc);
  // Ratings are read as whole points, without grouping: 1157, not 1,157.
  const elo = (v: number) =>
    new Intl.NumberFormat(loc, { useGrouping: false }).format(Math.round(v));
  const best = l.rows.find((r) => r.days > 0)?.model;
  const cols = [
    "fc.col.model",
    "fc.col.elo",
    "fc.col.relmae",
    "fc.col.relrmse",
    "fc.col.relwis",
    "fc.col.mae",
    "fc.col.bias",
    "fc.col.c80",
    "fc.col.winkler",
    "fc.col.days",
  ] as const;
  return (
    <section aria-labelledby="ladder-h" className="flex flex-col gap-2">
      <h2 id="ladder-h" className="m-0 text-base font-semibold">
        {t["fc.ladder"](days)}
      </h2>
      <p className="m-0 max-w-3xl text-sm text-[var(--text-2)]">
        {t["fc.ladder.hint"](l.cutoff_minutes, l.reference)}
      </p>
      <div className="overflow-x-auto rounded-xl border border-[var(--separator)] bg-[var(--surface)]">
        <table className="w-full border-collapse text-sm whitespace-nowrap tabular-nums">
          <thead>
            <tr className="text-left text-[var(--text-2)]">
              {cols.map((k, i) => (
                <th
                  key={k}
                  scope="col"
                  className={`px-3 py-2 font-medium ${i > 0 ? "text-right" : ""}`}
                >
                  {t[k]}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {l.rows.map((r) => {
              const scored = r.days > 0;
              const reference = r.model === l.reference;
              return (
                <tr
                  key={r.model}
                  className={`border-t border-[var(--separator)] ${r.model === selected ? "bg-[var(--fill)]" : ""}`}
                >
                  <th scope="row" className="px-3 py-1.5 text-left font-medium">
                    <button
                      type="button"
                      aria-pressed={r.model === selected}
                      onClick={() => onSelect(r.model)}
                      className="text-[var(--accent)]"
                    >
                      {r.model}
                    </button>
                    {r.model === best ? (
                      <span className="ml-2 text-xs text-[var(--done)]">
                        <span aria-hidden>★ </span>
                        {t["fc.best"]}
                      </span>
                    ) : null}
                    {reference ? (
                      <span className="ml-2 text-xs text-[var(--text-2)]">{t["fc.reference"]}</span>
                    ) : null}
                    {r.builtin ? null : (
                      <span className="ml-2 text-xs text-[var(--text-2)]">{t["fc.external"]}</span>
                    )}
                  </th>
                  <td className="px-3 py-1.5 text-right">
                    {r.elo ? (
                      <span title={t["fc.elo.range"](elo(r.elo.low), elo(r.elo.high))}>
                        {elo(r.elo.rating)}
                        <span className="ml-1 text-xs text-[var(--text-2)]">
                          {elo(r.elo.low)}–{elo(r.elo.high)}
                        </span>
                        {r.elo.provisional ? (
                          <span className="ml-1 text-xs text-[var(--p2)]">
                            {t["fc.provisional"]}
                          </span>
                        ) : null}
                      </span>
                    ) : (
                      t.none
                    )}
                  </td>
                  <td
                    className={`px-3 py-1.5 text-right font-medium ${
                      r.rel_mae !== null && r.rel_mae !== undefined && r.rel_mae < 1 && !reference
                        ? "text-[var(--done)]"
                        : ""
                    }`}
                  >
                    {ratio(r.rel_mae)}
                  </td>
                  <td className="px-3 py-1.5 text-right">{ratio(r.rel_rmse)}</td>
                  <td className="px-3 py-1.5 text-right">{ratio(r.rel_wis)}</td>
                  <td className="px-3 py-1.5 text-right">{scored ? num(r.mae) : t.none}</td>
                  <td className="px-3 py-1.5 text-right">
                    {scored
                      ? `${r.bias > 0 ? "+" : r.bias < 0 ? "−" : ""}${num(Math.abs(r.bias))}`
                      : t.none}
                  </td>
                  <td className="px-3 py-1.5 text-right">{scored ? pct(r.coverage80) : t.none}</td>
                  <td className="px-3 py-1.5 text-right">{scored ? num(r.winkler80) : t.none}</td>
                  <td className="px-3 py-1.5 text-right">{r.days}</td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
      <p className="m-0 text-xs text-[var(--text-2)]">{l.protocol}</p>
    </section>
  );
}
