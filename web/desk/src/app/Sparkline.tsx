// The day so far as one bar per quarter hour: feed-in above the line, consumption below. Drawn by
// hand (no chart library for 100 bars); a quarter with little good data is drawn faint, so a gap
// looks like a gap. The numbers are in the label for screen readers.
import type { QuarterView } from "../data/schema.ts";
import { power } from "../format/number.ts";
import { useT } from "../i18n/index.ts";

type Props = {
  quarters: QuarterView[];
  dayStart: string;
  dayEnd: string;
  day: string;
  now: string;
  loc: string;
};

const H = 48;

/** A quarter's good share, judged against the part of it that has passed (review L4). */
function coverage(start: string, share: number, now: string): number {
  const elapsed = (Date.parse(now) - Date.parse(start)) / 900_000;
  return elapsed > 0 && elapsed < 1 ? Math.min(1, share / elapsed) : share;
}

export function Sparkline({ quarters, dayStart, dayEnd, day, now, loc }: Props) {
  const t = useT();
  const start = Date.parse(dayStart);
  const slots = Math.max(1, Math.round((Date.parse(dayEnd) - start) / 900_000));
  const values = quarters.flatMap((q) => (q.mean_power_kw == null ? [] : [q.mean_power_kw]));
  if (values.length === 0) return <p className="m-0 text-[var(--text-2)]">{t["live.day.empty"]}</p>;
  const scale = Math.max(...values.map(Math.abs), 1e-9);
  const zero = H / 2;
  const nowSlot = (Date.parse(now) - start) / 900_000;
  const label = `${t["live.day.chart"](day, quarters.length)}. ${t["live.day.range"](
    power(Math.min(...values), loc),
    power(Math.max(...values), loc),
  )}`;
  return (
    <svg
      role="img"
      aria-label={label}
      viewBox={`0 0 ${slots} ${H}`}
      preserveAspectRatio="none"
      className="h-12 w-full overflow-visible"
    >
      <line x1={0} x2={slots} y1={zero} y2={zero} stroke="var(--separator)" strokeWidth={0.5} />
      {quarters.map((q) => {
        if (q.mean_power_kw == null) return null;
        const x = (Date.parse(q.start) - start) / 900_000;
        const h = (Math.abs(q.mean_power_kw) / scale) * (H / 2 - 1);
        const up = q.mean_power_kw >= 0;
        return (
          <rect
            key={q.start}
            x={x + 0.1}
            width={0.8}
            y={up ? zero - h : zero}
            height={Math.max(h, 0.3)}
            fill={up ? "var(--series-1)" : "var(--series-2)"}
            opacity={0.35 + 0.65 * coverage(q.start, q.good_share, now)}
          />
        );
      })}
      {nowSlot >= 0 && nowSlot <= slots ? (
        <line x1={nowSlot} x2={nowSlot} y1={0} y2={H} stroke="var(--accent)" strokeWidth={0.4} />
      ) : null}
    </svg>
  );
}
