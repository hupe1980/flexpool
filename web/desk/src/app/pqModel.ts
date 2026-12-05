// The PQ view's arithmetic, kept pure so it is tested without a browser: the nine phases of the
// programme from the two directions, a min/max envelope of the seconds for drawing, and the first
// failure in words. The evaluation itself is the server's (032); nothing here judges.
import type { FailureView, PhaseView, RehearsalView } from "../data/schema.ts";
import { amount } from "../format/number.ts";
import type { Catalogue } from "../i18n/index.ts";

/** R, A+, R, A+, R, A−, R, A−, R: the operating test's programme. */
export const SYMBOLS = ["R", "A+", "R", "A+", "R", "A−", "R", "A−", "R"] as const;

export type Phase = PhaseView & {
  /** First second of the phase in the series. */
  from: number;
  /** One past its last second. */
  to: number;
  /** The setpoint the phase holds, MW. */
  setpoint: number;
  direction: "positive" | "negative";
};

/** The nine phases in order: 1–5 from the positive direction, 6–9 from the negative. Phase 5
 * belongs to both; it is shown failed when either direction failed it. */
export function phases(r: RehearsalView): Phase[] {
  const pos = r.directions.find((d) => d.direction === "positive")?.phases ?? [];
  const neg = r.directions.find((d) => d.direction === "negative")?.phases ?? [];
  const t0 = Date.parse(r.series.start);
  const n = r.series.setpoint_mw.length;
  const out: Phase[] = [];
  for (let i = 1; i <= 9; i++) {
    const a = pos.find((p) => p.phase === i);
    const b = neg.find((p) => p.phase === i);
    const p = a && b ? (a.passed ? b : a) : (a ?? b);
    if (!p) continue;
    const from = Math.max(0, Math.round((Date.parse(p.start) - t0) / 1000));
    out.push({ ...p, from, to: n, setpoint: 0, direction: p === a ? "positive" : "negative" });
  }
  for (const [k, p] of out.entries()) {
    p.to = out[k + 1]?.from ?? n;
    p.setpoint = r.series.setpoint_mw[Math.floor((p.from + p.to) / 2)] ?? 0;
  }
  return out;
}

/** Min, max and mean of `values[from..to)` in `buckets` equal slices: a spike stays visible at
 * any zoom. */
export function envelope(
  values: number[],
  from: number,
  to: number,
  buckets: number,
): { at: number; min: number; max: number; mean: number }[] {
  const len = Math.max(0, to - from);
  const size = Math.max(1, Math.ceil(len / Math.max(1, buckets)));
  const out = [];
  for (let s = from; s < to; s += size) {
    let min = Number.POSITIVE_INFINITY;
    let max = Number.NEGATIVE_INFINITY;
    let sum = 0;
    const e = Math.min(to, s + size);
    for (let i = s; i < e; i++) {
      const v = values[i] ?? 0;
      if (v < min) min = v;
      if (v > max) max = v;
      sum += v;
    }
    out.push({ at: s, min, max, mean: sum / (e - s) });
  }
  return out;
}

/** The first failure as one sentence. */
export function failureText(t: Catalogue, f: FailureView, loc: string): string {
  const mw = (v: number) => amount(v, loc, "MW", 3);
  const mwh = (v: number) => amount(v, loc, "MWh", 1);
  const where = f.phase
    ? t["pq.fail.where"](
        f.phase,
        SYMBOLS[f.phase - 1] ?? "",
        f.direction === "negative" ? t["pq.dir.negative"] : t["pq.dir.positive"],
      )
    : "";
  switch (f.check) {
    case "outside":
      return t["pq.fail.outside"](where, f.value);
    case "allowed-share":
      return t["pq.fail.allowed-share"](
        where,
        amount(f.value * 100, loc, "%", 1),
        amount(f.limit * 100, loc, "%", 0),
      );
    case "reaction":
      return t["pq.fail.reaction"](where, f.value, f.limit);
    case "not-reached":
      return t["pq.fail.not-reached"](where, mw(f.value), mw(f.limit));
    case "over-fulfilment":
      return t["pq.fail.over-fulfilment"](where, mw(f.value), mw(f.limit));
    case "no-power":
      return t["pq.fail.no-power"](
        f.direction === "negative" ? t["pq.dir.negative"] : t["pq.dir.positive"],
      );
    case "claimed-power":
      return t["pq.fail.claimed-power"](mw(f.value), mw(f.limit));
    case "fcr-power":
      return t["pq.fail.fcr-power"](mw(f.value), mw(f.limit));
    case "fcr-energy":
    case "afrr-energy":
    case "afrr-pq-energy":
      return t["pq.fail.energy"](mwh(f.value), mwh(f.limit));
    default:
      return t["pq.fail.other"](f.check);
  }
}
