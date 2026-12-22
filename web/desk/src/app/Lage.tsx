// Lage: what matters now — connection, mode, the next gate, the day's prices, the portfolio.
// Calm by default; a disturbed connection is said in every tile it affects.
import type { Problem } from "../data/api.ts";
import type { Live } from "../data/poll.ts";
import { quality } from "../data/poll.ts";
import type {
  AlarmsView,
  ClockView,
  DayAheadView,
  Health,
  PortfolioView,
  TelemetryView,
} from "../data/schema.ts";
import { Icon, STATUS_ICON } from "../design/Icon.tsx";
import { mega, power } from "../format/number.ts";
import { berlinTime, duration, utc } from "../format/time.ts";
import { type Lang, locale, useT } from "../i18n/index.ts";
import { PriorityBadge, textOf } from "./alarmParts.tsx";
import { PriceDay } from "./PriceDay.tsx";
import { ProblemView } from "./ProblemView.tsx";
import { age, eventLabel, Instant, Tile } from "./parts.tsx";
import { Mark } from "./Status.tsx";

type Props = {
  lang: Lang;
  now: number;
  lost: boolean;
  health: Live<Health>;
  clock: Live<ClockView>;
  dayAhead: Live<DayAheadView>;
  portfolio: Live<PortfolioView>;
  telemetry: Live<TelemetryView>;
  alarms: Live<AlarmsView>;
  onOpenAlarms: () => void;
  onNext: () => void;
  onOpenTimeline: () => void;
  onOpenAssets: (quality?: string) => void;
};

/** When pending data becomes known — stated by the daemon, never parsed from text. */
function availableAt(problem: Problem | undefined): string | undefined {
  return problem?.code === "not-yet-known" ? (problem.available_at ?? undefined) : undefined;
}

export function Lage(props: Props) {
  const { lang, now, lost, health, clock, dayAhead, portfolio, telemetry } = props;
  const t = useT();
  const loc = locale(lang);
  const c = clock.data;
  const sandbox = c !== undefined;
  const testNow = c ? new Date(c.now).getTime() : undefined;
  const pendingAt = availableAt(dayAhead.problem);
  const p = portfolio.data;
  const live = telemetry.data?.total;
  const noData = live
    ? live.by_quality.offline + live.by_quality.invalid + live.by_quality.stale
    : 0;

  return (
    <div className="mx-auto flex max-w-5xl flex-col gap-4 p-6">
      <h1 className="m-0 text-large-title font-semibold">{t["lage.heading"]}</h1>
      <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
        {props.alarms.data ? (
          <AlarmTile
            lang={lang}
            d={props.alarms.data}
            stale={lost || quality(props.alarms, now) === "stale"}
            onOpen={props.onOpenAlarms}
          />
        ) : null}
        <Tile
          title={t["lage.connection"]}
          stale={lost || quality(health, now) !== "live"}
          footer={age(t, health.fetchedAt, now)}
        >
          {lost ? (
            <span className="inline-flex items-center gap-2 font-semibold text-[var(--p1)]">
              <Icon name={STATUS_ICON.critical} />
              {t["conn.down"]}
            </span>
          ) : health.data ? (
            <span className="inline-flex items-center gap-2">
              <span className="text-[var(--done)]">
                <Icon name={STATUS_ICON.done} />
              </span>
              {t["conn.ok"]} · {t["lage.connection.value"](health.data.version)}
            </span>
          ) : health.problem ? (
            <ProblemView problem={health.problem} />
          ) : (
            t.loading
          )}
        </Tile>

        <Tile title={t["lage.mode"]} stale={lost || quality(clock, now) === "stale"}>
          {sandbox ? (
            <span>
              <span className="mr-2 rounded-md bg-[var(--mode-sandbox-fill)] px-2 py-0.5 text-body font-semibold text-[var(--mode-sandbox)]">
                {t["mode.sandbox"]}
              </span>
              {t["lage.mode.sandbox"](c.scenario, c.day)}
              <span className="mt-2 block text-body text-[var(--text-2)]">
                {t["mode.sandbox.hint"]}
              </span>
            </span>
          ) : clock.problem?.code === "not-found" ? (
            <span className="text-[var(--text-2)]">{t["lage.mode.none"]}</span>
          ) : (
            t.loading
          )}
        </Tile>

        <Tile
          title={t["lage.next"]}
          stale={lost || quality(clock, now) === "stale"}
          footer={sandbox ? age(t, clock.fetchedAt, now) : undefined}
        >
          {c?.next && testNow !== undefined ? (
            <div className="flex flex-col gap-3">
              <span className="text-title2 font-semibold">
                {eventLabel(t, c.next)} · <Instant iso={c.next.at} loc={loc} />
              </span>
              <span className="text-[var(--text-2)]">
                {t["lage.next.in"](duration(new Date(c.next.at).getTime() - testNow))}
              </span>
              <button
                type="button"
                onClick={props.onNext}
                className="self-start rounded-lg bg-[var(--accent)] px-3 py-1.5 text-body font-semibold text-[var(--text-on-accent)]"
              >
                {t["action.next"]} <kbd>n</kbd>
              </button>
            </div>
          ) : sandbox ? (
            <span className="text-[var(--text-2)]">{t["lage.next.none"]}</span>
          ) : (
            <span className="text-[var(--text-2)]">{t.none}</span>
          )}
        </Tile>

        <Tile
          title={t["lage.dayahead"]}
          stale={sandbox && (lost || quality(dayAhead, now) === "stale")}
          footer={
            dayAhead.data ? (
              <button type="button" onClick={props.onOpenTimeline} className="text-[var(--accent)]">
                {t["lage.dayahead.open"]} <kbd>g</kbd> <kbd>z</kbd>
              </button>
            ) : undefined
          }
        >
          {dayAhead.data ? (
            <PriceDay
              prices={dayAhead.data.prices}
              mtuMinutes={dayAhead.data.mtu_minutes}
              now={testNow ?? now}
              loc={loc}
            />
          ) : pendingAt ? (
            <time dateTime={pendingAt} title={`UTC ${utc(pendingAt)}`}>
              {t["lage.dayahead.pending"](berlinTime(pendingAt, loc))}
            </time>
          ) : sandbox && dayAhead.problem ? (
            <ProblemView problem={dayAhead.problem} />
          ) : (
            <span className="text-[var(--text-2)]">{t.none}</span>
          )}
        </Tile>

        <Tile
          title={t["lage.portfolio"]}
          stale={lost || (live !== undefined && quality(telemetry, now) === "stale")}
          footer={
            p ? (
              <button
                type="button"
                onClick={() => props.onOpenAssets()}
                className="text-[var(--accent)]"
              >
                {t["lage.portfolio.open"]} <kbd>g</kbd> <kbd>a</kbd>
              </button>
            ) : undefined
          }
        >
          {p ? (
            <div className="flex flex-col gap-1">
              <span className="text-title2 font-semibold">
                {t["lage.portfolio.value"](p.pools.length, p.assets)}
              </span>
              <span className="text-[var(--text-2)]">
                {mega(p.rated_kw, loc, "MW")} · {mega(p.energy_kwh, loc, "MWh")}
              </span>
              {live ? (
                <>
                  <span className="mt-2 tabular-nums">
                    {t["lage.portfolio.live"](
                      power(live.feed_in_kw, loc),
                      power(live.consumption_kw, loc),
                    )}
                  </span>
                  <span className="text-[var(--text-2)] tabular-nums">
                    {t["lage.portfolio.stored"](mega(String(live.stored_kwh), loc, "MWh"))} ·{" "}
                    {t["lage.portfolio.included"](live.included, live.assets)}
                  </span>
                  {live.by_quality.offline > 0 ? (
                    <button
                      type="button"
                      onClick={() => props.onOpenAssets("offline")}
                      className="self-start font-semibold text-[var(--p2)]"
                    >
                      <Mark tone="critical" />
                      {t["lage.portfolio.nodata"](live.by_quality.offline)}
                    </button>
                  ) : null}
                  {noData > live.by_quality.offline ? (
                    <span className="text-body text-[var(--text-2)]">
                      {[
                        live.by_quality.stale
                          ? t["lage.portfolio.stale"](live.by_quality.stale)
                          : "",
                        live.by_quality.invalid
                          ? t["lage.portfolio.invalid"](live.by_quality.invalid)
                          : "",
                      ]
                        .filter(Boolean)
                        .join(" · ")}
                    </span>
                  ) : null}
                </>
              ) : null}
            </div>
          ) : portfolio.problem?.code === "not-found" ? (
            <span className="text-[var(--text-2)]">{t["lage.portfolio.none"]}</span>
          ) : portfolio.problem ? (
            <ProblemView problem={portfolio.problem} />
          ) : (
            t.loading
          )}
        </Tile>
      </div>
    </div>
  );
}

/** Alarms first on Lage — calm when there are none, loud only for what is unacknowledged. */
export function AlarmTile({
  lang,
  d,
  stale,
  onOpen,
}: {
  lang: Lang;
  d: AlarmsView;
  stale: boolean;
  onOpen: () => void;
}) {
  const t = useT();
  const u = d.unacknowledged;
  const top = d.alarms[0];
  return (
    <Tile
      title={t["lage.alarms"]}
      stale={stale}
      footer={
        <button type="button" onClick={onOpen} className="text-[var(--accent)]">
          {t["lage.alarms.open"]} <kbd>g</kbd> <kbd>m</kbd>
        </button>
      }
    >
      {top ? (
        <div className="flex flex-col gap-2">
          <span className="flex flex-wrap items-center gap-2">
            <PriorityBadge t={t} priority={top.priority} />
            <span className="font-semibold">{textOf(lang, top.title)}</span>
          </span>
          <span className="text-body text-[var(--text-2)]">
            {t["lage.alarms.counts"](u.p1, u.p2, u.p3)}
          </span>
        </div>
      ) : (
        <span className="inline-flex items-center gap-2 text-[var(--text-2)]">
          <span className="text-[var(--done)]">
            <Icon name={STATUS_ICON.done} />
          </span>
          {t["lage.alarms.calm"]}
        </span>
      )}
    </Tile>
  );
}
