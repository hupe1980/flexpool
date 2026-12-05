// Every instant is shown in Europe/Berlin — how operators read gate times — with UTC on hover.

const BERLIN = "Europe/Berlin";

function parts(iso: string, loc: string, opts: Intl.DateTimeFormatOptions): string {
  return new Intl.DateTimeFormat(loc, { timeZone: BERLIN, ...opts }).format(new Date(iso));
}

/** `12:00` in Berlin. */
export function berlinTime(iso: string, loc: string): string {
  return parts(iso, loc, { hour: "2-digit", minute: "2-digit", hourCycle: "h23" });
}

/** `Mi., 1. Okt., 12:00` in Berlin. */
export function berlinDateTime(iso: string, loc: string): string {
  return parts(iso, loc, {
    weekday: "short",
    day: "numeric",
    month: "short",
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  });
}

/** `2025-10-01 10:00` in UTC, for the title attribute. */
export function utc(iso: string): string {
  return `${new Date(iso).toISOString().slice(0, 16).replace("T", " ")}`;
}

/** A positive duration as `1 h 57 min` / `57 min` / `< 1 min`. */
export function duration(ms: number): string {
  const minutes = Math.floor(ms / 60_000);
  if (minutes < 1) return "< 1 min";
  const h = Math.floor(minutes / 60);
  const m = minutes % 60;
  return h > 0 ? (m > 0 ? `${h} h ${m} min` : `${h} h`) : `${m} min`;
}

/** The Berlin wall-clock label of a UTC instant in seconds — the timeline's x-axis. */
export function axisLabel(seconds: number, loc: string): string {
  return berlinTime(new Date(seconds * 1000).toISOString(), loc);
}

/** Instants (UTC seconds) in [min, max] where Berlin local time is a whole hour divisible by
 * `everyHours` — round, DST-correct axis ticks. */
export function berlinHourSplits(min: number, max: number, everyHours = 3): number[] {
  const out: number[] = [];
  const hourOf = (s: number) =>
    Number(
      new Intl.DateTimeFormat("en-GB", {
        timeZone: "Europe/Berlin",
        hour: "2-digit",
        hourCycle: "h23",
      }).format(new Date(s * 1000)),
    );
  for (let s = Math.ceil(min / 3600) * 3600; s <= max; s += 3600) {
    if (hourOf(s) % everyHours === 0) out.push(s);
  }
  return out;
}

/** The instant a Berlin delivery day starts, for `YYYY-MM-DD`; DST days included. */
export function berlinMidnight(date: string): number {
  const utcMidnight = Date.parse(`${date}T00:00:00Z`);
  const hour = new Intl.DateTimeFormat("en-GB", {
    timeZone: BERLIN,
    hour: "2-digit",
    hourCycle: "h23",
  });
  for (const offset of [2, 1]) {
    const t = utcMidnight - offset * 3_600_000;
    if (hour.format(new Date(t)) === "00") return t;
  }
  return utcMidnight - 3_600_000;
}

/** When ISP `isp` (from 1, `minutes` long) of a Berlin day starts, as ISO 8601. */
export function ispStart(date: string, isp: number, minutes = 15): string {
  return new Date(berlinMidnight(date) + (isp - 1) * minutes * 60_000).toISOString();
}

/** `12:00:07` in Berlin. */
export function berlinSeconds(iso: string, loc: string): string {
  return parts(iso, loc, {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hourCycle: "h23",
  });
}

/** A Berlin wall-clock `YYYY-MM-DDTHH:MM` (a datetime-local value) as an ISO instant; DST-correct,
 * the earlier instant when the hour repeats; undefined when it is not a valid time. */
export function berlinLocal(value: string): string | undefined {
  if (!/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}$/.test(value)) return undefined;
  const naive = Date.parse(`${value}:00Z`);
  if (Number.isNaN(naive)) return undefined;
  const fmt = new Intl.DateTimeFormat("sv-SE", {
    timeZone: BERLIN,
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  });
  for (const offset of [2, 1]) {
    const t = naive - offset * 3_600_000;
    if (fmt.format(new Date(t)).replace(" ", "T") === value) return new Date(t).toISOString();
  }
  return undefined;
}
