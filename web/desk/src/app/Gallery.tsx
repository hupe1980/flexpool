// The gallery (`?view=gallery`): the desk's shared parts in each state, light and dark side by
// side, on recorded fixtures. Review a change to a shared part here first. More contrast follows
// the system's setting (the end-to-end run checks it with axe too). Not in the navigation.
import alarms from "../../fixtures/alarms.json";
import portfolio from "../../fixtures/portfolio.json";
import telemetry from "../../fixtures/telemetry.json";
import type { Problem } from "../data/api.ts";
import type { AlarmsView, PortfolioView, TelemetryView } from "../data/schema.ts";
import { type Lang, locale, useT } from "../i18n/index.ts";
import { PriorityBadge } from "./alarmParts.tsx";
import { AlarmTile } from "./Lage.tsx";
import { ProblemView } from "./ProblemView.tsx";
import { Instant, QualityChip, Tile } from "./parts.tsx";
import { ModeChip } from "./Realtime.tsx";
import { Mark, StatusChip } from "./Status.tsx";

const A = alarms as AlarmsView;
const P = portfolio as PortfolioView;
const T = telemetry as TelemetryView;

/** The button looks the views use. */
const BUTTON = {
  primary:
    "rounded-lg bg-[var(--accent)] px-3 py-1.5 text-body font-semibold text-[var(--text-on-accent)] disabled:opacity-40",
  secondary:
    "rounded-lg border border-[var(--separator)] bg-[var(--surface)] px-3 py-1.5 text-body font-semibold",
  critical:
    "rounded-lg bg-[var(--p1)] px-3 py-1.5 text-body font-semibold text-[var(--text-on-critical)]",
  quiet: "text-body text-[var(--accent)]",
};

const PROBLEM: Problem = {
  title: "Overloaded",
  status: 503,
  code: "overloaded",
  detail: "Too many requests at once; the next poll retries.",
  type: "https://hupe1980.github.io/flexpool/problems/overloaded/",
  request_id: "01JF9Y4Z7Q",
};

function Column({ lang, scheme }: { lang: Lang; scheme: "light" | "dark" }) {
  const t = useT();
  const loc = locale(lang);
  const id = (s: string) => `gallery-${scheme}-${s}`;
  const total = T.total;
  const section = (key: string, title: string, children: React.ReactNode) => (
    <section aria-labelledby={id(key)} className="flex flex-col gap-2">
      <h3 id={id(key)} className="m-0 text-headline text-[var(--text-2)]">
        {title}
      </h3>
      {children}
    </section>
  );
  return (
    <section
      aria-labelledby={id("title")}
      style={{ colorScheme: scheme }}
      className="flex min-w-0 flex-1 flex-col gap-6 bg-[var(--bg)] p-6 text-[var(--text)]"
    >
      <h2 id={id("title")} className="m-0 text-title2 font-semibold">
        {scheme === "light" ? t["prefs.light"] : t["prefs.dark"]}
      </h2>

      {section(
        "status",
        t["gallery.status"],
        <div className="flex flex-wrap gap-2">
          <StatusChip tone="critical">{t["delivery.failed"]}</StatusChip>
          <StatusChip tone="soon">{t["gallery.soon"]}</StatusChip>
          <StatusChip tone="done">{t["delivery.delivered"]}</StatusChip>
          <StatusChip tone="info">{t["delivery.pending"]}</StatusChip>
          <StatusChip tone="neutral">{t["delivery.dropped"]}</StatusChip>
          <PriorityBadge t={t} priority={1} />
          <PriorityBadge t={t} priority={2} />
          <PriorityBadge t={t} priority={3} />
        </div>,
      )}

      {section(
        "quality",
        t["gallery.quality"],
        <div className="flex flex-wrap gap-3">
          {(["good", "stale", "invalid", "offline"] as const).map((q) => (
            <QualityChip key={q} t={t} quality={q} />
          ))}
          {["following", "setpoint-lost", "manual", "no-plan", "off"].map((m) => (
            <ModeChip key={m} t={t} mode={m} />
          ))}
        </div>,
      )}

      {section(
        "text",
        t["gallery.text"],
        <ul className="m-0 flex list-none flex-col gap-1 p-0 text-body">
          <li className="text-[var(--done)]">
            <Mark tone="done" />
            {t["book.passed"]}
          </li>
          <li className="font-semibold text-[var(--p1)]">
            <Mark tone="critical" />
            {t["book.failed.check"]}
          </li>
          <li>
            <Instant iso={A.at} loc={loc} />
          </li>
        </ul>,
      )}

      {section(
        "buttons",
        t["gallery.buttons"],
        <div className="flex flex-wrap items-center gap-2">
          <button type="button" className={BUTTON.primary}>
            {t["book.release"](4)}
          </button>
          <button type="button" className={BUTTON.primary} disabled>
            {t["book.release"](0)}
          </button>
          <button type="button" className={BUTTON.secondary}>
            {t["replay.button"]}
          </button>
          <button type="button" className={BUTTON.critical}>
            <Mark icon="stop" />
            {t["book.halt"]}
          </button>
          <button type="button" className={BUTTON.quiet}>
            {t["notfound.back"]}
          </button>
        </div>,
      )}

      {section(
        "tiles",
        t["gallery.tiles"],
        <div className="grid gap-3 sm:grid-cols-2">
          <AlarmTile lang={lang} d={A} stale={false} onOpen={() => {}} />
          <AlarmTile
            lang={lang}
            d={{ ...A, alarms: [], unacknowledged: { p1: 0, p2: 0, p3: 0 } }}
            stale={false}
            onOpen={() => {}}
          />
          <Tile
            title={t["lage.portfolio"]}
            stale={false}
            footer={t["gallery.partial"](
              total.by_quality.stale + total.by_quality.invalid + total.by_quality.offline,
            )}
          >
            <div className="flex flex-col gap-1">
              <span className="font-semibold">{t["gallery.assets"](P.assets)}</span>
              {(["good", "stale", "offline"] as const).map((q) => (
                <span key={q} className="flex items-center gap-2">
                  <QualityChip t={t} quality={q} />
                  <data value={total.by_quality[q]}>{total.by_quality[q]}</data>
                </span>
              ))}
            </div>
          </Tile>
          <Tile title={t["lage.connection"]} stale>
            {t["conn.down"]}
          </Tile>
          <Tile title={t["lage.portfolio"]} stale={false}>
            {t.loading}
          </Tile>
          <Tile title={t["lage.portfolio"]} stale={false}>
            <span className="text-[var(--text-2)]">{t["live.day.empty"]}</span>
          </Tile>
          <Tile title={t["lage.portfolio"]} stale={false}>
            <ProblemView problem={PROBLEM} />
          </Tile>
        </div>,
      )}
    </section>
  );
}

export function Gallery({ lang }: { lang: Lang }) {
  const t = useT();
  return (
    <div className="flex flex-col">
      <div className="px-6 pt-6">
        <h1 className="m-0 text-large-title font-semibold">{t["gallery.title"]}</h1>
        <p className="measure m-0 text-body text-[var(--text-2)]">{t["gallery.lead"]}</p>
      </div>
      <div className="flex flex-col lg:flex-row">
        <Column lang={lang} scheme="light" />
        <Column lang={lang} scheme="dark" />
      </div>
    </div>
  );
}
