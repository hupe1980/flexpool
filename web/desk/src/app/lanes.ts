// Pure helpers for the Zeitstrahl's lanes (043): the reserve held per unit and the lanes' summaries.
import type { ReserveView, StepView } from "../data/schema.ts";

/** MW held for balancing per unit: `up` limits selling (FCR + aFRR⁺), `down` buying (FCR + aFRR⁻). */
export type Headroom = { up: number[]; down: number[] };

const at = (s: string) => Date.parse(s);

/** Each unit carries the MW of the block it falls in, clamped to the rated power. */
export function reservedPerUnit(
  steps: Pick<StepView, "start">[],
  reserve: ReserveView[],
  powerMw: number,
): Headroom {
  const up: number[] = [];
  const down: number[] = [];
  for (const s of steps) {
    const t = at(s.start);
    const b = reserve.find((r) => at(r.start) <= t && t < at(r.end));
    up.push(Math.min(powerMw, b ? b.fcr_mw + b.afrr_pos_mw : 0));
    down.push(Math.min(powerMw, b ? b.fcr_mw + b.afrr_neg_mw : 0));
  }
  return { up, down };
}

/** One stretch of reserve in one direction: adjacent blocks with the same MW are one stretch. */
export type Held = { mw: number; from: string; to: string };

function stretches(reserve: ReserveView[], mw: (r: ReserveView) => number): Held[] {
  const out: Held[] = [];
  for (const r of reserve) {
    const v = mw(r);
    if (v <= 0) continue;
    const last = out.at(-1);
    if (last && last.mw === v && last.to === r.start) last.to = r.end;
    else out.push({ mw: v, from: r.start, to: r.end });
  }
  return out;
}

/** What the reserve takes from each direction, stretch by stretch, or null when nothing is held. */
export function reserveSummary(reserve: ReserveView[]): { up: Held[]; down: Held[] } | null {
  const up = stretches(reserve, (r) => r.fcr_mw + r.afrr_pos_mw);
  const down = stretches(reserve, (r) => r.fcr_mw + r.afrr_neg_mw);
  return up.length || down.length ? { up, down } : null;
}

/** The lowest and the highest state of charge of the day and when they are first reached. */
export function socSummary(
  steps: Pick<StepView, "start" | "soc_percent">[],
): { min: number; minAt: string; max: number; maxAt: string } | null {
  const first = steps[0];
  if (!first) return null;
  let lo = first;
  let hi = first;
  for (const s of steps) {
    if (s.soc_percent < lo.soc_percent) lo = s;
    if (s.soc_percent > hi.soc_percent) hi = s;
  }
  return { min: lo.soc_percent, minAt: lo.start, max: hi.soc_percent, maxAt: hi.start };
}
