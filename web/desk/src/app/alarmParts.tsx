// Alarm pieces shared by Meldungen, Übergabe and Lage: priority as shape + word (never colour
// alone), texts in the reader's language, journal records in words.
import type { AlarmView, RecordView } from "../data/schema.ts";
import { Icon, type IconName } from "../design/Icon.tsx";
import type { Catalogue, Lang } from "../i18n/index.ts";

/** Each priority its own shape: a triangle, a square, a circle (ISA-18.2). */
const SHAPE: Record<1 | 2 | 3, [IconName, string]> = {
  1: ["warn", "text-[var(--p1)] bg-[var(--p1-fill)]"],
  2: ["stop", "text-[var(--p2)] bg-[var(--p2-fill)]"],
  3: ["info", "text-[var(--p3)] bg-[var(--p3-fill)]"],
};

export function PriorityBadge({ t, priority }: { t: Catalogue; priority: number }) {
  const p = priority === 1 || priority === 2 ? priority : 3;
  const [shape, look] = SHAPE[p];
  return (
    <span
      className={`inline-flex shrink-0 items-center gap-1 rounded-md px-1.5 py-0.5 text-callout font-semibold ${look}`}
    >
      <Icon name={shape} size={14} />
      {t[`prio.${p as 1 | 2 | 3}`]}
    </span>
  );
}

export function textOf(lang: Lang, x: { de: string; en: string }): string {
  return lang === "en" ? x.en : x.de;
}

export function stateOf(t: Catalogue, a: AlarmView): string {
  const v = (t as unknown as Record<string, unknown>)[`alarm.state.${a.state}`];
  return typeof v === "string" ? v : a.state;
}

export function recordWord(t: Catalogue, r: RecordView): string {
  const v = (t as unknown as Record<string, unknown>)[`record.${r.kind}`];
  return typeof v === "string" ? v : r.kind;
}
