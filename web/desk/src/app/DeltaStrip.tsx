// The what-if as a delta strip (036): one bar per unit of the day, the variant's net position
// minus the plan's — above the line it sells more or buys less. The asked unit is outlined. Drawn
// by hand like the Sparkline; screen readers get the largest change as a sentence.
import type { WhatIfUnitView } from "../data/schema.ts";
import { amount } from "../format/number.ts";
import { berlinTime } from "../format/time.ts";
import type { Catalogue } from "../i18n/index.ts";

type Props = { t: Catalogue; loc: string; units: WhatIfUnitView[]; at: string };

const H = 56;
const EPS = 0.005;

export function DeltaStrip({ t, loc, units, at }: Props) {
  const deltas = units.map((u) => u.variant_mw - u.plan_mw);
  const changed = deltas.filter((d) => Math.abs(d) > EPS).length;
  const scale = Math.max(...deltas.map(Math.abs), EPS);
  const zero = H / 2;
  let most = 0;
  deltas.forEach((d, i) => {
    if (Math.abs(d) > Math.abs(deltas[most] ?? 0)) most = i;
  });
  const label =
    changed === 0
      ? t["whatif.strip.none"]
      : t["whatif.strip"](
          amount(deltas[most] ?? 0, loc, "MW", 2),
          berlinTime(units[most]?.start ?? at, loc),
          changed,
        );
  const asked = units.findIndex((u) => Date.parse(u.start) === Date.parse(at));
  // Ticks every six hours of the Berlin day.
  const ticks = units.flatMap((u, i) => {
    const hm = berlinTime(u.start, loc);
    return /^(00|06|12|18):00$/.test(hm) ? [{ i, hm: hm.slice(0, 2) }] : [];
  });
  return (
    <figure className="m-0 flex flex-col gap-1">
      <svg
        role="img"
        aria-label={label}
        viewBox={`0 0 ${units.length} ${H}`}
        preserveAspectRatio="none"
        className="h-14 w-full overflow-visible"
      >
        <line
          x1={0}
          x2={units.length}
          y1={zero}
          y2={zero}
          stroke="var(--separator)"
          strokeWidth={0.5}
        />
        {deltas.map((d, i) => {
          if (Math.abs(d) <= EPS) return null;
          const h = (Math.abs(d) / scale) * (H / 2 - 2);
          return (
            <rect
              key={units[i]?.start}
              x={i + 0.12}
              width={0.76}
              y={d > 0 ? zero - h : zero}
              height={Math.max(h, 0.4)}
              fill={d > 0 ? "var(--chart-1)" : "var(--chart-2)"}
            />
          );
        })}
        {asked >= 0 ? (
          <rect
            data-asked=""
            x={asked}
            width={1}
            y={0.5}
            height={H - 1}
            fill="none"
            stroke="var(--text)"
            strokeWidth={0.25}
            vectorEffect="non-scaling-stroke"
          />
        ) : null}
      </svg>
      <div
        aria-hidden="true"
        className="relative h-4 text-caption text-[var(--text-2)] tabular-nums"
      >
        {ticks.map(({ i, hm }) => (
          <span
            key={i}
            className="absolute -translate-x-1/2"
            style={{ left: `${(i / units.length) * 100}%` }}
          >
            {hm}
          </span>
        ))}
      </div>
      <figcaption className="text-callout text-[var(--text-2)]">{t["whatif.legend"]}</figcaption>
    </figure>
  );
}
