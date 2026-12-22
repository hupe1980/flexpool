// Small shared pieces: event labels, ages, the instant display, a tile.
import type { ReactNode } from "react";
import type { EventView } from "../data/schema.ts";
import { Icon, type IconName, STATUS_ICON } from "../design/Icon.tsx";
import { berlinTime, utc } from "../format/time.ts";
import type { Catalogue } from "../i18n/index.ts";

export function eventLabel(t: Catalogue, e: Pick<EventView, "kind" | "id">): string {
  const key = e.id ? `event.${e.id === "da.prices" ? "da.prices" : e.id}` : `event.${e.kind}`;
  const known = (t as unknown as Record<string, unknown>)[key];
  return typeof known === "string" ? known : t["event.unknown"](e.id ?? e.kind);
}

export function age(t: Catalogue, fetchedAt: number | undefined, now: number): string {
  if (fetchedAt === undefined) return "";
  const s = Math.max(0, Math.round((now - fetchedAt) / 1000));
  if (s < 2) return t["age.now"];
  if (s < 120) return t["age.seconds"](s);
  return t["age.minutes"](Math.round(s / 60));
}

/** A Berlin instant with its UTC twin in the title. */
export function Instant({ iso, loc }: { iso: string; loc: string }) {
  return (
    <time dateTime={iso} title={`UTC ${utc(iso)}`}>
      {berlinTime(iso, loc)}
    </time>
  );
}

export function Tile({
  title,
  stale,
  footer,
  children,
}: {
  title: string;
  stale: boolean;
  footer?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section
      aria-label={title}
      className={`flex min-h-36 flex-col gap-2 rounded-xl border border-[var(--separator)] bg-[var(--surface)] p-4 ${stale ? "stale" : ""}`}
    >
      <h2 className="m-0 text-callout font-semibold text-[var(--text-2)]">{title}</h2>
      <div className="flex-1 text-title3">{children}</div>
      {footer ? <div className="text-callout text-[var(--text-2)]">{footer}</div> : null}
    </section>
  );
}

export type QualityName = "good" | "stale" | "invalid" | "offline";

/** A value's quality as icon and word — never colour alone. */
export function QualityChip({ t, quality }: { t: Catalogue; quality: string }) {
  const q = (
    ["good", "stale", "invalid", "offline"].includes(quality) ? quality : "offline"
  ) as QualityName;
  const look: Record<QualityName, [IconName, string]> = {
    good: [STATUS_ICON.done, "text-[var(--done)]"],
    stale: [STATUS_ICON.soon, "text-[var(--quality-stale)]"],
    invalid: [STATUS_ICON.critical, "text-[var(--p2)]"],
    offline: ["unknown", "text-[var(--text-2)]"],
  };
  const [icon, colour] = look[q];
  return (
    <span className={`inline-flex items-center gap-1 text-callout font-semibold ${colour}`}>
      <Icon name={icon} size={14} />
      {t[`quality.${q}`]}
    </span>
  );
}

/** Power with its direction in words: feed-in, consumption or idle. */
export function powerWord(t: Catalogue, kw: number): string {
  if (Math.abs(kw) < 0.05) return t["live.idle"];
  return kw > 0 ? t["live.feedin"] : t["live.consumption"];
}

/** Seconds as a calm age: "gerade eben", "vor 12 s", "vor 3 min". */
export function ageSecs(t: Catalogue, secs: number): string {
  if (secs < 2) return t["age.now"];
  if (secs < 120) return t["age.seconds"](secs);
  return t["age.minutes"](Math.round(secs / 60));
}
