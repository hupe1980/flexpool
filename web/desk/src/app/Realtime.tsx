// Real-time reserve: what flexrtd, the real-time core, does with the aFRR — as its signed reports
// show it. Read only: the desk never sets a setpoint; a manual one is a person's act on the core's own
// page (033-afrr-loop/SR-002). Quiet while the core follows the TSO, loud when a setpoint is missing
// or the core falls silent.
import { useCallback } from "react";
import { api } from "../data/api.ts";
import { usePoll } from "../data/poll.ts";
import type { RtGroup, RtSeries, RtView } from "../data/schema.ts";
import { Icon, type IconName } from "../design/Icon.tsx";
import { amount } from "../format/number.ts";
import { berlinDateTime, berlinSeconds, berlinTime } from "../format/time.ts";
import type { Catalogue } from "../i18n/index.ts";
import { ageSecs } from "./parts.tsx";
import { Mark } from "./Status.tsx";

/** Seconds without a report before the core counts as silent (flexpoold's `alarm.rt-silent`). */
export const SILENT_S = 30;

type Mode = "following" | "setpoint-lost" | "manual" | "no-plan" | "off";

const look: Record<Mode, { icon: IconName; className: string }> = {
  following: { icon: "check", className: "bg-[var(--done-fill)] text-[var(--done)]" },
  "setpoint-lost": { icon: "warn", className: "bg-[var(--p1-fill)] text-[var(--p1)]" },
  manual: { icon: "person", className: "bg-[var(--mode-manual-fill)] text-[var(--mode-manual)]" },
  "no-plan": { icon: "clock", className: "bg-[var(--p2-fill)] text-[var(--p2)]" },
  off: { icon: "stop", className: "bg-[var(--fill)] text-[var(--text-2)]" },
};

function modeOf(m: string): Mode {
  return (m in look ? m : "off") as Mode;
}

/** A mode as icon and word — never colour alone. */
export function ModeChip({ t, mode }: { t: Catalogue; mode: string }) {
  const m = modeOf(mode);
  return (
    <span
      className={`inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-callout font-semibold ${look[m].className}`}
    >
      <Icon name={look[m].icon} size={14} />
      {t[`rt.mode.${m}`]}
    </span>
  );
}

/** Whether the core is silent: no report, or none for more than {@link SILENT_S} seconds. */
export function silent(v: RtView): boolean {
  return !v.core || v.core.received_s_ago > SILENT_S;
}

export function Realtime({ t, loc }: { t: Catalogue; loc: string }) {
  const fetch = useCallback(() => api.realtime(), []);
  const rt = usePoll(fetch, 5_000);
  const v = rt.data;
  // Not set up (no `rt.core_public_key`): nothing to show, nothing to worry about.
  if (!v?.configured) return null;
  const quiet = silent(v);
  return (
    <section aria-labelledby="book-realtime" className="flex flex-col gap-3">
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <h2 id="book-realtime" className="m-0 text-title2 font-semibold">
          {t["rt.title"]}
        </h2>
        {v.core && !quiet ? (
          <span className="text-callout text-[var(--text-2)] tabular-nums">
            {v.core.id}
            {v.core.voters > 1 ? ` · ${t["rt.node"](v.core.node, v.core.voters)}` : ""} ·{" "}
            {t["rt.report"](ageSecs(t, v.core.received_s_ago))}
          </span>
        ) : null}
      </div>
      <p className="m-0 max-w-prose text-body text-[var(--text-2)]">{t["rt.lead"]}</p>
      {v.core && !quiet && v.core.reachable < v.core.voters ? (
        <p className="m-0 rounded-lg bg-[var(--p2-fill)] px-3 py-2 text-body font-semibold text-[var(--p2)]">
          <Mark tone="critical" />
          {t["rt.spare"](v.core.voters - v.core.reachable, v.core.voters)}
        </p>
      ) : null}
      {quiet ? (
        <p
          role="alert"
          className="m-0 rounded-lg bg-[var(--p1-fill)] px-3 py-2 text-body font-semibold text-[var(--p1)]"
        >
          <Mark tone="critical" />
          {v.core ? t["rt.silent"](ageSecs(t, v.core.received_s_ago)) : t["rt.never"]}
        </p>
      ) : null}
      {v.groups.map((g) => (
        <GroupCard key={g.id} t={t} loc={loc} group={g} stale={quiet} />
      ))}
      {v.events.length > 0 ? (
        <details className="text-body">
          <summary className="cursor-pointer text-[var(--text-2)]">{t["rt.events"]}</summary>
          <ol className="m-0 mt-2 flex list-none flex-col gap-1 p-0">
            {v.events.slice(0, 12).map((e) => (
              <li key={`${e.at}-${e.kind}-${e.group ?? ""}`} className="flex gap-3">
                <time dateTime={e.at} className="text-[var(--text-2)] tabular-nums">
                  {berlinSeconds(e.at, loc)}
                </time>
                <span>{e.text}</span>
              </li>
            ))}
          </ol>
        </details>
      ) : null}
    </section>
  );
}

export function GroupCard({
  t,
  loc,
  group: g,
  stale,
}: {
  t: Catalogue;
  loc: string;
  group: RtGroup;
  stale: boolean;
}) {
  const mw = (v: number) => amount(v, loc, "MW");
  return (
    <article
      aria-label={g.name}
      className={`flex flex-col gap-2 rounded-xl border border-[var(--separator)] bg-[var(--surface)] p-4 ${stale ? "opacity-60" : ""}`}
    >
      <header className="flex flex-wrap items-center gap-x-3 gap-y-1">
        <h3 className="m-0 text-title3 font-semibold">{g.name}</h3>
        <ModeChip t={t} mode={g.mode} />
        <span className="text-callout text-[var(--text-2)]">
          {t["rt.since"](berlinTime(g.since, loc))}
        </span>
        <span className="ml-auto flex gap-4 text-body tabular-nums">
          <span>
            <span className="text-[var(--text-2)]">{t["rt.award.label"]} </span>
            {t["rt.award"](mw(g.afrr_pos_mw), mw(g.afrr_neg_mw))}
          </span>
          <span className="text-[var(--text-2)]">
            {g.plan_valid_until
              ? t["rt.plan.until"](berlinDateTime(g.plan_valid_until, loc))
              : t["rt.plan.none"]}
          </span>
        </span>
      </header>
      {g.mode === "setpoint-lost" && !stale ? (
        <p
          role="alert"
          className="m-0 rounded-lg bg-[var(--p1-fill)] px-3 py-2 text-body font-semibold text-[var(--p1)]"
        >
          <Mark tone="critical" />
          {t["rt.lost"]}
        </p>
      ) : null}
      {g.manual ? (
        <p className="m-0 rounded-lg bg-[var(--mode-manual-fill)] px-3 py-2 text-body text-[var(--mode-manual)]">
          <Mark icon="person" />
          {t["rt.manual"](mw(g.manual.mw), g.manual.by, g.manual.reason)}
        </p>
      ) : null}
      <Corridor t={t} name={g.name} series={g.series} />
      {g.quarter ? (
        <p
          className={`m-0 text-body ${g.quarter.passed ? "text-[var(--text-2)]" : "font-semibold text-[var(--p1)]"}`}
        >
          <Mark tone={g.quarter.passed ? "done" : "critical"} />
          {t["rt.quarter"](g.quarter.passed, g.quarter.allowed, g.quarter.seconds)}
        </p>
      ) : null}
      {g.quarter && g.quarter.requested_mwh !== 0 ? (
        <p className="m-0 text-body text-[var(--text-2)] tabular-nums">
          {t["rt.energy"](
            amount(g.quarter.requested_mwh, loc, "MWh", 3),
            amount(g.quarter.delivered_mwh, loc, "MWh", 3),
            amount(g.quarter.accepted_mwh, loc, "MWh", 3),
          )}
        </p>
      ) : null}
    </article>
  );
}

const H = 120;

/** A path through `values`, broken where a value is missing. */
export function path(values: (number | null)[], y: (v: number) => number): string {
  let d = "";
  let open = false;
  values.forEach((v, i) => {
    if (v === null || v === undefined) {
      open = false;
      return;
    }
    d += `${open ? "L" : "M"}${i},${y(v).toFixed(2)}`;
    open = true;
  });
  return d;
}

/** The last minutes: the corridor as a band, the setpoint and the measured reserve as lines. */
function Corridor({ t, name, series: s }: { t: Catalogue; name: string; series: RtSeries }) {
  const n = s.setpoint_mw.length;
  if (n < 2) return null;
  const all = [
    ...s.high_mw,
    ...s.low_mw,
    ...s.setpoint_mw,
    ...s.reserve_mw.filter((v): v is number => v !== null),
  ];
  const span = Math.max(...all.map(Math.abs), 0.1) * 1.1;
  const y = (v: number) => H / 2 - (v / span) * (H / 2);
  const band = `${s.high_mw.map((v, i) => `${i},${y(v).toFixed(2)}`).join(" ")} ${s.low_mw
    .map((v, i) => `${i},${y(v).toFixed(2)}`)
    .reverse()
    .join(" ")}`;
  const minutes = Math.round(n / 60);
  const line = { fill: "none", vectorEffect: "non-scaling-stroke" as const };
  return (
    <figure className="m-0 flex flex-col gap-1">
      <svg
        role="img"
        aria-label={t["rt.chart"](name, minutes)}
        viewBox={`0 0 ${n - 1} ${H}`}
        preserveAspectRatio="none"
        className="h-28 w-full"
      >
        <line
          x1={0}
          x2={n - 1}
          y1={H / 2}
          y2={H / 2}
          stroke="var(--separator)"
          strokeWidth={1}
          vectorEffect="non-scaling-stroke"
        />
        <polygon points={band} fill="var(--chart-band)" />
        <path
          d={path(s.target_mw, y)}
          {...line}
          stroke="var(--text-2)"
          strokeWidth={1}
          strokeDasharray="3 3"
        />
        <path d={path(s.setpoint_mw, y)} {...line} stroke="var(--chart-1)" strokeWidth={2} />
        <path d={path(s.reserve_mw, y)} {...line} stroke="var(--chart-3)" strokeWidth={1.5} />
      </svg>
      <figcaption className="flex flex-wrap gap-4 text-callout text-[var(--text-2)]">
        <Key colour="var(--chart-1)" label={t["rt.legend.setpoint"]} />
        <Key colour="var(--chart-3)" label={t["rt.legend.reserve"]} />
        <Key colour="var(--chart-band)" label={t["rt.legend.corridor"]} wide />
        <Key colour="var(--text-2)" label={t["rt.legend.target"]} dashed />
      </figcaption>
    </figure>
  );
}

function Key({
  colour,
  label,
  wide,
  dashed,
}: {
  colour: string;
  label: string;
  wide?: boolean;
  dashed?: boolean;
}) {
  return (
    <span className="inline-flex items-center gap-1.5">
      <span
        aria-hidden
        className={`inline-block w-4 ${wide ? "h-2.5 rounded-sm" : "h-0.5"}`}
        style={dashed ? { borderTop: `1px dashed ${colour}` } : { background: colour }}
      />
      {label}
    </span>
  );
}
