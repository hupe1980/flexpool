// The day-ahead day at a glance on Lage: the price now, the day's low and high with their times, and
// the day as a step line with a now marker. Drawn by hand (no chart library for 96 steps); prices
// are shown as the exact decimals the daemon sent and turned into numbers only to draw.
import type { PriceView } from "../data/schema.ts";
import { price } from "../format/number.ts";
import { berlinTime } from "../format/time.ts";
import { useT } from "../i18n/index.ts";

type Props = {
  prices: PriceView[];
  mtuMinutes: number;
  /** The instant to mark: the test clock in the sandbox, the wall clock otherwise (ms). */
  now: number;
  loc: string;
};

const H = 40;

/** Index of the price whose interval holds `now`, if the day holds it. */
function current(prices: PriceView[], mtuMs: number, now: number): number | undefined {
  const i = prices.findIndex((p) => {
    const s = Date.parse(p.start);
    return now >= s && now < s + mtuMs;
  });
  return i < 0 ? undefined : i;
}

export function PriceDay({ prices, mtuMinutes, now, loc }: Props) {
  const t = useT();
  const days = prices.map((p) => ({ ...p, value: Number(p.price) }));
  const [first, ...rest] = days;
  if (!first) return <span className="text-[var(--text-2)]">{t.none}</span>;
  const lo = rest.reduce((a, b) => (b.value < a.value ? b : a), first);
  const hi = rest.reduce((a, b) => (b.value > a.value ? b : a), first);
  const min = Math.min(lo.value, 0);
  const span = Math.max(hi.value - min, 1e-9);
  const y = (v: number) => H - ((v - min) / span) * (H - 2) - 1;
  const n = days.length;
  const at = current(prices, mtuMinutes * 60_000, now);
  const nowPrice = at === undefined ? undefined : prices[at];
  // One step per interval: across at its price, then down or up to the next.
  const path = `M0 ${y(first.value)} ${days.map((d, i) => `V${y(d.value)} H${i + 1}`).join(" ")}`;
  const low = t["lage.dayahead.low"](price(lo.price, loc), berlinTime(lo.start, loc));
  const high = t["lage.dayahead.high"](price(hi.price, loc), berlinTime(hi.start, loc));
  return (
    <div className="flex flex-col gap-1.5">
      {nowPrice ? (
        <p className="m-0">
          {t["lage.dayahead.now"]}{" "}
          <span className="text-title2 font-semibold tabular-nums">
            {price(nowPrice.price, loc)}
          </span>
        </p>
      ) : null}
      <svg
        role="img"
        aria-label={`${low} · ${high}`}
        viewBox={`0 0 ${n} ${H}`}
        preserveAspectRatio="none"
        className="h-10 w-full overflow-visible"
      >
        {min < 0 ? (
          <line x1={0} x2={n} y1={y(0)} y2={y(0)} stroke="var(--separator)" strokeWidth={0.5} />
        ) : null}
        <path d={`${path} V${y(min)} H0 Z`} fill="var(--chart-1)" opacity={0.12} stroke="none" />
        <path
          d={path}
          fill="none"
          stroke="var(--chart-1)"
          strokeWidth={1.5}
          vectorEffect="non-scaling-stroke"
        />
        {at !== undefined ? (
          <line
            x1={at + 0.5}
            x2={at + 0.5}
            y1={0}
            y2={H}
            stroke="var(--accent)"
            strokeWidth={1.5}
            vectorEffect="non-scaling-stroke"
          />
        ) : null}
      </svg>
      <p className="m-0 text-body text-[var(--text-2)] tabular-nums">
        {low} · {high}
      </p>
    </div>
  );
}
