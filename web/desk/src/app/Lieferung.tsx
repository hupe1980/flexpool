// Lieferung: did each pool deliver what was traded? Fahrplan against the batteries' measured power,
// quarter by quarter, the deviation and its value — loud only where a quarter is off.
import { useCallback, useEffect, useRef } from "react";
import uPlot from "uplot";
import "uplot/dist/uPlot.min.css";
import { api } from "../data/api.ts";
import { usePoll } from "../data/poll.ts";
import type { OutlookView, PoolDeliveryView } from "../data/schema.ts";
import { amount, euros, percent, price } from "../format/number.ts";
import { axisLabel, berlinHourSplits, berlinTime, utc } from "../format/time.ts";
import type { Catalogue } from "../i18n/index.ts";
import { colour } from "./chart.ts";
import { Mark } from "./Status.tsx";

/** A quarter is notable when it deviates by more than 1 % of the pool's power or was not fully measured. */
function notable(p: PoolDeliveryView, u: PoolDeliveryView["units"][number]): boolean {
  const dev =
    u.deviation_mwh === null || u.deviation_mwh === undefined ? null : Math.abs(u.deviation_mwh);
  return u.share < 1 || dev === null || dev / 0.25 > 0.01 * p.power_mw;
}

export function Lieferung({
  t,
  loc,
  day,
  clockNow,
}: {
  t: Catalogue;
  loc: string;
  day: string;
  clockNow: string | undefined;
}) {
  const fetchDelivery = useCallback(() => api.delivery(day), [day]);
  const delivery = usePoll(fetchDelivery, 10_000);
  const refresh = delivery.refresh;
  useEffect(() => {
    if (clockNow !== undefined) void refresh();
  }, [clockNow, refresh]);
  const d = delivery.data;
  if (!d) return null;
  return (
    <section aria-labelledby="book-delivery" className="flex flex-col gap-3">
      <h2 id="book-delivery" className="m-0 text-title2 font-semibold">
        {t["book.delivery"]}
      </h2>
      {d.pools.every((p) => p.completed === 0 && !p.outlook) ? (
        <p className="m-0 text-body text-[var(--text-2)]">
          {t["book.delivery.begins"](berlinTime(d.begins, loc))}
        </p>
      ) : (
        d.pools.map((p) => <PoolDelivery key={p.pool} t={t} loc={loc} pool={p} />)
      )}
    </section>
  );
}

function Figure({
  label,
  value,
  tone,
  hint,
}: {
  label: string;
  value: string;
  tone?: "bad" | undefined;
  hint?: string | undefined;
}) {
  return (
    <div className="flex min-w-32 flex-col gap-0.5" title={hint}>
      <span className="text-callout font-semibold text-[var(--text-2)]">{label}</span>
      <span
        className={`text-title2 font-semibold tabular-nums ${tone === "bad" ? "text-[var(--p1)]" : ""}`}
      >
        {value}
      </span>
    </div>
  );
}

function PoolDelivery({ t, loc, pool }: { t: Catalogue; loc: string; pool: PoolDeliveryView }) {
  const marked = pool.units.filter((u) => notable(pool, u));
  const off = pool.short_mwh > 0.01 * pool.scheduled_mwh || pool.lowest_share < 0.9;
  // The accepted aFRR energy is schedule, not deviation (035): shown only when there was an Abruf.
  const afrr = pool.afrr_mwh !== null && pool.afrr_mwh !== undefined;
  return (
    <div className="flex flex-col gap-3 rounded-xl border border-[var(--separator)] bg-[var(--surface)] p-4">
      <h3 className="m-0 flex flex-wrap items-baseline gap-x-2 text-title3 font-semibold">
        {pool.name}
        <span className="text-body font-normal text-[var(--text-2)]">
          {t["book.delivery.progress"](pool.completed, pool.of)}
        </span>
      </h3>
      {pool.outlook ? <Now t={t} loc={loc} pool={pool} o={pool.outlook} /> : null}
      <div className="grid grid-cols-2 gap-x-6 gap-y-3 sm:flex sm:flex-wrap sm:gap-x-8">
        <Figure
          label={t["book.delivery.short"]}
          value={amount(pool.short_mwh, loc, "MWh", 2)}
          tone={off ? "bad" : undefined}
        />
        <Figure label={t["book.delivery.long"]} value={amount(pool.long_mwh, loc, "MWh", 2)} />
        <Figure
          label={t["book.delivery.value"]}
          value={`≈ ${euros(pool.value_eur, loc)}`}
          hint={t["book.delivery.value.hint"]}
        />
        <Figure
          label={t["book.delivery.share"]}
          value={percent(String(pool.lowest_share), loc, 0)}
          tone={pool.lowest_share < 0.9 ? "bad" : undefined}
        />
        {afrr ? (
          <Figure
            label={t["book.delivery.afrr"]}
            value={amount(pool.afrr_mwh ?? 0, loc, "MWh", 2)}
            hint={t["book.delivery.afrr.hint"]}
          />
        ) : null}
      </div>
      <p className="m-0 text-callout text-[var(--text-2)]">{t["book.delivery.value.hint"]}</p>
      <DeliveryChart t={t} loc={loc} pool={pool} />
      {marked.length === 0 ? (
        <p className="m-0 text-body">{t["book.delivery.ok"]}</p>
      ) : (
        <details className="text-body" open={off}>
          <summary className="cursor-pointer text-[var(--accent)]">
            {t["book.delivery.table"](marked.length)}
          </summary>
          <div className="mt-2 overflow-x-auto">
            <table className="w-full border-collapse whitespace-nowrap tabular-nums">
              <caption className="sr-only">{`${pool.name}: ${t["book.delivery.table"](marked.length)}`}</caption>
              <thead>
                <tr className="text-left text-[var(--text-2)]">
                  <th scope="col" className="px-2 py-1 font-semibold">
                    {t["zeit.col.quarter"]}
                  </th>
                  <th scope="col" className="px-2 py-1 text-right font-semibold">
                    {t["book.col.scheduled"]}
                  </th>
                  <th scope="col" className="px-2 py-1 text-right font-semibold">
                    {t["book.col.measured"]}
                  </th>
                  {afrr ? (
                    <th scope="col" className="px-2 py-1 text-right font-semibold">
                      {t["book.col.afrr"]}
                    </th>
                  ) : null}
                  <th scope="col" className="px-2 py-1 text-right font-semibold">
                    {t["book.col.deviation"]}
                  </th>
                  <th scope="col" className="px-2 py-1 text-right font-semibold">
                    {t["book.col.share"]}
                  </th>
                </tr>
              </thead>
              <tbody>
                {marked.map((u) => (
                  <tr key={u.start} className="border-t border-[var(--separator)]">
                    <td className="px-2 py-0.5">
                      <time dateTime={u.start} title={`UTC ${utc(u.start)}`}>
                        {berlinTime(u.start, loc)}
                      </time>
                    </td>
                    <td className="px-2 py-0.5 text-right">{amount(u.scheduled_mw, loc, "MW")}</td>
                    <td className="px-2 py-0.5 text-right">
                      {u.measured_mw === null || u.measured_mw === undefined
                        ? t.none
                        : amount(u.measured_mw, loc, "MW")}
                    </td>
                    {afrr ? (
                      <td className="px-2 py-0.5 text-right">
                        {u.afrr_mwh === null || u.afrr_mwh === undefined
                          ? t.none
                          : amount(u.afrr_mwh, loc, "MWh", 2)}
                      </td>
                    ) : null}
                    <td className="px-2 py-0.5 text-right font-semibold">
                      {u.deviation_mwh === null || u.deviation_mwh === undefined
                        ? t.none
                        : amount(u.deviation_mwh, loc, "MWh", 2)}
                    </td>
                    <td className="px-2 py-0.5 text-right">{percent(String(u.share), loc, 0)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </details>
      )}
    </div>
  );
}

function DeliveryChart({ t, loc, pool }: { t: Catalogue; loc: string; pool: PoolDeliveryView }) {
  const host = useRef<HTMLDivElement>(null);
  const devHost = useRef<HTMLDivElement>(null);
  const key = `${pool.pool}|${pool.completed}|${pool.short_mwh}|${pool.long_mwh}`;
  const ref = useRef(pool);
  ref.current = pool;
  // biome-ignore lint/correctness/useExhaustiveDependencies: rebuilt when the delivery itself changes (key)
  useEffect(() => {
    const p = ref.current;
    if (!host.current || !devHost.current || p.units.length === 0) return;
    const xs = p.units.map((u) => new Date(u.start).getTime() / 1000);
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
    const width = host.current.clientWidth;
    const charts = [
      new uPlot(
        {
          width,
          height: 150,
          scales: { x: { time: false } },
          legend: { show: false },
          cursor: { y: false, sync: { key: `d-${p.pool}` } },
          axes: [quiet, { ...axis, label: "MW", size: 56 }],
          series: [
            {},
            { stroke: colour("--chart-1"), width: 1.5, dash: [5, 4], ...step },
            { stroke: colour("--chart-3"), width: 2, ...step },
          ],
        },
        [xs, p.units.map((u) => u.scheduled_mw), p.units.map((u) => u.measured_mw ?? null)],
        host.current,
      ),
      new uPlot(
        {
          width,
          height: 100,
          legend: { show: false },
          cursor: { y: false, sync: { key: `d-${p.pool}` } },
          axes: [x, { ...axis, label: "MWh", size: 56 }],
          // A day on schedule keeps a small symmetric scale instead of uPlot's default 0…100.
          scales: {
            x: { time: false },
            y: { range: (_u, min, max) => [Math.min(min, -0.5), Math.max(max, 0.5)] },
          },
          series: [
            {},
            {
              fill: colour("--p2", 0.75),
              stroke: colour("--p2"),
              width: 0,
              points: { show: false },
              ...bar,
            },
          ],
        },
        [xs, p.units.map((u) => u.deviation_mwh ?? null)],
        devHost.current,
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
  return (
    <div className="flex flex-col gap-1">
      <div ref={host} role="img" aria-label={t["book.delivery.chart"](pool.name)} />
      <div ref={devHost} role="img" aria-label={t["book.delivery.dev.chart"](pool.name)} />
      <ul className="m-0 flex list-none flex-wrap gap-x-4 p-0 text-callout text-[var(--text-2)]">
        <li className="flex items-center gap-1.5">
          <span
            aria-hidden
            className="inline-block h-0 w-4 border-t-2 border-dashed border-[var(--chart-1)]"
          />
          {t["book.legend.schedule"]}
        </li>
        <li className="flex items-center gap-1.5">
          <span aria-hidden className="inline-block h-0.5 w-4 bg-[var(--chart-3)]" />
          {t["book.legend.measured"]}
        </li>
        <li className="flex items-center gap-1.5">
          <span aria-hidden className="inline-block h-3 w-3 bg-[var(--p2)]" />
          {t["book.legend.deviation"]}
        </li>
      </ul>
    </div>
  );
}

/** The running quarter and the next hour: who is off, what to trade back. */
function Now({
  t,
  loc,
  pool,
  o,
}: {
  t: Catalogue;
  loc: string;
  pool: PoolDeliveryView;
  o: OutlookView;
}) {
  const mw = (v: number) => amount(v, loc, "MW");
  const off =
    Math.abs(o.projected_deviation_mwh) / 0.25 > 0.1 * pool.power_mw ||
    o.unknown_mw > 0.1 * pool.power_mw;
  const proposals = o.units.filter((u) => u.proposal);
  return (
    <div
      className={`flex flex-col gap-2 rounded-lg p-3 ${off ? "bg-[var(--p1-fill)]" : "bg-[var(--fill)]"}`}
    >
      <p className="m-0 flex flex-wrap items-baseline gap-x-2 text-body">
        <span className="text-callout font-semibold text-[var(--text-2)]">{t["now.heading"]}</span>
        <span>{t["now.running"](berlinTime(o.unit_start, loc))}:</span>
        <span className={`font-semibold ${off ? "text-[var(--p1)]" : ""}`}>
          {off || Math.abs(o.projected_deviation_mwh) >= 0.05
            ? t["now.projected"](amount(o.projected_deviation_mwh, loc, "MWh", 2))
            : t["now.on"]}
        </span>
        {o.unknown_mw > 0 ? <span>· {t["now.unknown"](mw(o.unknown_mw))}</span> : null}
      </p>
      {o.impaired.length > 0 ? (
        <ul className="m-0 flex list-none flex-col gap-0.5 p-0 text-body">
          {o.impaired.map((i) => (
            <li key={i.asset}>
              <Mark
                icon={i.measured_mw === null || i.measured_mw === undefined ? "unknown" : "warn"}
              />
              {i.measured_mw === null || i.measured_mw === undefined
                ? t["now.impaired.silent"](i.asset, mw(i.setpoint_mw))
                : t["now.impaired.off"](i.asset, mw(i.measured_mw), mw(i.setpoint_mw))}
            </li>
          ))}
        </ul>
      ) : null}
      {o.impaired.length > 0 ? (
        <div>
          <h4 className="m-0 mb-1 text-body font-semibold">{t["now.proposals"]}</h4>
          {proposals.length === 0 ? (
            <p className="m-0 text-body">{t["now.nothing"]}</p>
          ) : (
            <div className="overflow-x-auto">
              <table className="w-full border-collapse text-body whitespace-nowrap tabular-nums">
                <thead>
                  <tr className="text-left text-[var(--text-2)]">
                    <th scope="col" className="px-2 py-1 font-semibold">
                      {t["zeit.col.quarter"]}
                    </th>
                    <th scope="col" className="px-2 py-1 text-right font-semibold">
                      {t["now.col.expected"]}
                    </th>
                    <th scope="col" className="px-2 py-1 font-semibold">
                      {t["now.col.proposal"]}
                    </th>
                    <th scope="col" className="px-2 py-1 text-right font-semibold">
                      {t["now.col.price"]}
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {proposals.map((u) => (
                    <tr key={u.start} className="border-t border-[var(--separator)]">
                      <td className="px-2 py-0.5">{berlinTime(u.start, loc)}</td>
                      <td className="px-2 py-0.5 text-right">{mw(u.expected_deviation_mw)}</td>
                      <td className="px-2 py-0.5 font-semibold">
                        {u.proposal?.side === "buy"
                          ? t["now.side.buy"](mw(Number(u.proposal.mw)))
                          : t["now.side.sell"](mw(Number(u.proposal?.mw ?? 0)))}
                      </td>
                      <td className="px-2 py-0.5 text-right">
                        {price(String(u.proposal?.price ?? 0), loc)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          <p className="m-0 mt-1 text-callout text-[var(--text-2)]">{t["now.proposals.hint"]}</p>
        </div>
      ) : null}
    </div>
  );
}
