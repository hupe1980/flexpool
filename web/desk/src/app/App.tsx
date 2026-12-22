// The shell: mode badge, test clock, connection banner, navigation, preferences, shortcuts.
import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api } from "../data/api.ts";
import { connectionLost, useNow, usePoll } from "../data/poll.ts";
import { Icon } from "../design/Icon.tsx";
import { berlinDateTime, berlinTime, utc } from "../format/time.ts";
import { catalogues, type Lang, LangContext, locale } from "../i18n/index.ts";
import { load, save } from "../state/storage.ts";
import { useScreen, type View } from "../state/url.ts";
import { Anlagen } from "./Anlagen.tsx";
import { Buch } from "./Buch.tsx";
import { Flex } from "./Flex.tsx";
import { Integrationen } from "./Integrationen.tsx";
import { Lage } from "./Lage.tsx";
import { Meldungen } from "./Meldungen.tsx";
import { Plan } from "./Plan.tsx";
import { Pq } from "./Pq.tsx";
import { problemTitle } from "./ProblemView.tsx";
import { eventLabel } from "./parts.tsx";
import { Shortcuts } from "./Shortcuts.tsx";
import { Mark } from "./Status.tsx";
import { Uebergabe } from "./Uebergabe.tsx";
import { Zeitstrahl } from "./Zeitstrahl.tsx";

// The gallery is for people building the desk: its own chunk, never in the main bundle.
const Gallery = lazy(() => import("./Gallery.tsx").then((m) => ({ default: m.Gallery })));

/** The model the daemon uses unless another is named. */
const DEFAULT_MODEL = "ensemble";

type Appearance = "system" | "light" | "dark";

function useAppearance(): [Appearance, (a: Appearance) => void] {
  const [a, setA] = useState<Appearance>(
    () => (load("flexpool.appearance") as Appearance | null) ?? "system",
  );
  useEffect(() => {
    if (a === "system") document.documentElement.removeAttribute("data-theme");
    else document.documentElement.setAttribute("data-theme", a);
    save("flexpool.appearance", a);
  }, [a]);
  return [a, setA];
}

/** Whether a key event belongs to a form control or an open dialog rather than to the app. */
function isOwnedByControl(e: KeyboardEvent): boolean {
  const el = e.target;
  if (el instanceof HTMLElement && (el.isContentEditable || el.closest("input, select, textarea")))
    return true;
  return document.querySelector("dialog[open]") !== null;
}

const LEADER_MS = 1500;

export function App() {
  const [screen, setScreen] = useScreen();
  const lang: Lang = screen.lang;
  const t = catalogues[lang];
  const loc = locale(lang);
  const now = useNow();
  const [appearance, setAppearance] = useAppearance();
  const [help, setHelp] = useState(false);
  const [keys, setKeys] = useState(() => load("flexpool.shortcuts") !== "off");
  const [toast, setToast] = useState("");
  const [searchFocus, setSearchFocus] = useState(0);

  const health = usePoll(api.health);
  const clock = usePoll(api.clock);
  const portfolio = usePoll(api.portfolio, 60_000);
  const telemetry = usePoll(api.telemetry, 5000, portfolio.data !== undefined);
  const connections = usePoll(api.connections, 5000, screen.view === "integrations");
  const deliveries = usePoll(api.deliveries, 5000, screen.view === "integrations");
  const alarms = usePoll(api.alarms, 5000, portfolio.data !== undefined);
  const [alarmsOverride, setAlarmsOverride] = useState<typeof alarms.data>(undefined);
  // An action's answer shows at once; the next poll always replaces it (review L5).
  // biome-ignore lint/correctness/useExhaustiveDependencies: reset exactly when a poll lands
  useEffect(() => setAlarmsOverride(undefined), [alarms.data]);
  const alarmsLive = alarmsOverride ? { ...alarms, data: alarmsOverride } : alarms;
  const [sound, setSound] = useState(() => load("flexpool.sound") === "on");
  const blocked = useAudioBlocked(sound);
  useAlarmSound(alarms.data, sound);
  const day = screen.day ?? clock.data?.day;
  const fetchDay = useCallback(() => api.dayAhead(day ?? ""), [day]);
  // Polls only once the day is known, and immediately when it becomes known.
  const dayAhead = usePoll(fetchDay, 5000, day !== undefined);
  const lost = connectionLost(health);
  // The kill switch, polled on every view: a halt is loud everywhere (book SC-004).
  const halt = usePoll(api.halt, 5000);
  const canAdvance = clock.data !== undefined && !clock.data.finished;

  useEffect(() => {
    document.documentElement.lang = lang;
    const title = {
      overview: "nav.lage",
      timeline: "nav.zeitstrahl",
      plan: "nav.plan",
      book: "nav.buch",
      flex: "nav.flex",
      pq: "nav.pq",
      assets: "nav.anlagen",
      integrations: "nav.integrationen",
      alarms: "nav.meldungen",
      handover: "nav.uebergabe",
      gallery: "gallery.title",
      notfound: "nav.lage",
    } as const;
    document.title = `${t[title[screen.view]]} · flexpool`;
  }, [lang, screen.view, t]);

  const next = useCallback(async () => {
    if (!canAdvance) return;
    const r = await api.advance("next-gate");
    if (r.ok) {
      setToast(t["action.next.fired"](r.data.fired.map((e) => eventLabel(t, e)).join(", ")));
      await Promise.all([
        clock.refresh(),
        dayAhead.refresh(),
        telemetry.refresh(),
        alarms.refresh(),
      ]);
    } else {
      setToast(t["action.next.failed"](r.problem.detail ?? problemTitle(t, r.problem)));
    }
  }, [canAdvance, clock, dayAhead, telemetry, alarms, t]);

  // One keyboard listener for the app's lifetime; the handlers it calls are read from a ref, so
  // re-renders (every second) never reset the `g` leader (review H1).
  const handlers = useRef({ next, setScreen, setAppearance, appearance, keys });
  handlers.current = { next, setScreen, setAppearance, appearance, keys };
  useEffect(() => {
    let leaderAt = 0;
    const onKey = (e: KeyboardEvent) => {
      const h = handlers.current;
      if (e.key === "?" && !(e.target instanceof HTMLInputElement)) {
        setHelp((open) => !open);
        e.preventDefault();
        return;
      }
      if (!h.keys || e.repeat || e.metaKey || e.ctrlKey || e.altKey || isOwnedByControl(e)) return;
      if (Date.now() - leaderAt < LEADER_MS) {
        leaderAt = 0;
        const view: Record<string, View> = {
          l: "overview",
          z: "timeline",
          p: "plan",
          b: "book",
          f: "flex",
          q: "pq",
          a: "assets",
          i: "integrations",
          m: "alarms",
          u: "handover",
        };
        const target = view[e.key];
        if (target) h.setScreen({ view: target });
        return;
      }
      if (e.key === "g") leaderAt = Date.now();
      else if (e.key === "n") void h.next();
      else if (e.key === "/") {
        e.preventDefault();
        h.setScreen({ view: "assets" });
        setSearchFocus((n) => n + 1);
      } else if (e.key === "t")
        h.setAppearance(
          h.appearance === "system" ? "dark" : h.appearance === "dark" ? "light" : "system",
        );
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  useEffect(() => {
    if (!toast) return;
    const id = window.setTimeout(() => setToast(""), 4000);
    return () => window.clearTimeout(id);
  }, [toast]);

  const gates = useMemo(
    () => (clock.data?.events ?? []).map((e) => ({ at: e.at, label: eventLabel(t, e) })),
    [clock.data?.events, t],
  );

  const unack = alarmsLive.data?.unacknowledged;
  const badge = unack ? unack.p1 + unack.p2 : 0;
  const nav = (view: Exclude<View, "notfound">, label: string, count = 0) => (
    <button
      type="button"
      aria-current={screen.view === view ? "page" : undefined}
      onClick={() => setScreen({ view, alarm: undefined })}
      className={`inline-flex items-center gap-1.5 rounded-md px-2 py-1 text-body ${screen.view === view ? "bg-[var(--fill-strong)] font-semibold" : "text-[var(--text-2)] hover:bg-[var(--fill)]"}`}
    >
      {label}
      {count > 0 ? (
        <span
          role="img"
          aria-label={t["nav.badge"](count)}
          className={`min-w-5 rounded-full px-1.5 text-center text-callout font-semibold ${unack && unack.p1 > 0 ? "bg-[var(--p1)] text-[var(--text-on-critical)]" : "bg-[var(--p2-fill)] text-[var(--p2)]"}`}
        >
          {count}
        </span>
      ) : null}
    </button>
  );

  const select =
    "rounded-md border border-[var(--separator)] bg-[var(--surface)] px-1.5 py-0.5 text-[var(--text)]";

  return (
    <LangContext.Provider value={lang}>
      <div className="flex min-h-screen flex-col">
        <header className="sticky top-0 z-10 flex print:hidden flex-wrap items-center gap-3 border-b border-[var(--separator)] bg-[var(--material)] px-4 py-2 backdrop-blur-xl">
          <span className="inline-flex items-center gap-1.5 font-semibold">
            <span className="text-[var(--accent)]">
              <Icon name="grid" />
            </span>
            {t["app.title"]}
          </span>
          <nav aria-label={t["nav.label"]} className="flex max-w-full flex-wrap gap-0.5">
            {nav("overview", t["nav.lage"])}
            {nav("timeline", t["nav.zeitstrahl"])}
            {nav("plan", t["nav.plan"])}
            {nav("book", t["nav.buch"])}
            {nav("flex", t["nav.flex"])}
            {nav("pq", t["nav.pq"])}
            {nav("assets", t["nav.anlagen"])}
            {nav("alarms", t["nav.meldungen"], badge)}
            {nav("handover", t["nav.uebergabe"])}
            {nav("integrations", t["nav.integrationen"])}
          </nav>
          <span className="flex-1" />
          {/* The trailing controls wrap as one group, never leaving one alone on a line; on a phone the group wraps inside itself. */}
          <div className="flex max-w-full flex-wrap items-center gap-x-3 gap-y-1">
            {clock.data ? (
              <span className="flex items-center gap-2 text-body">
                <span
                  title={t["mode.sandbox.hint"]}
                  className="rounded-md bg-[var(--mode-sandbox-fill)] px-2 py-0.5 font-semibold text-[var(--mode-sandbox)]"
                >
                  {t["mode.sandbox"]}
                </span>
                <span className="sr-only">{t["clock.label"]}</span>
                <time
                  dateTime={clock.data.now}
                  title={t["clock.utc"](utc(clock.data.now))}
                  className="font-semibold"
                >
                  {berlinDateTime(clock.data.now, loc)}
                </time>
              </span>
            ) : null}
            <label className="flex items-center gap-1 text-body text-[var(--text-2)]">
              <span className="sr-only">{t["prefs.language"]}</span>
              <select
                value={lang}
                onChange={(e) => setScreen({ lang: e.target.value as Lang })}
                className={select}
              >
                <option value="de" lang="de">
                  {t["lang.de"]}
                </option>
                <option value="en" lang="en">
                  {t["lang.en"]}
                </option>
              </select>
            </label>
            <label className="flex items-center gap-1 text-body text-[var(--text-2)]">
              <span className="sr-only">{t["prefs.appearance"]}</span>
              <select
                value={appearance}
                onChange={(e) => setAppearance(e.target.value as Appearance)}
                className={select}
              >
                <option value="system">{t["prefs.system"]}</option>
                <option value="light">{t["prefs.light"]}</option>
                <option value="dark">{t["prefs.dark"]}</option>
              </select>
            </label>
            <button
              type="button"
              aria-pressed={sound}
              title={t["sound.hint"]}
              onClick={() => {
                setSound(!sound);
                save("flexpool.sound", sound ? "off" : "on");
                if (!sound)
                  beep(); // the click unlocks audio and proves the tone works
                else unlockAudio();
              }}
              className="rounded-md px-1.5 py-0.5 text-body text-[var(--text-2)] hover:bg-[var(--fill)]"
            >
              {sound ? (blocked ? t["sound.blocked"] : t["sound.on"]) : t["sound.off"]}
            </button>
            <button
              type="button"
              onClick={() => setHelp(true)}
              aria-label={t["shortcuts.title"]}
              className="text-body"
            >
              <kbd>?</kbd>
            </button>
          </div>
        </header>

        {lost ? (
          <div
            role="alert"
            className="bg-[var(--p1-fill)] px-4 py-2 text-body font-semibold text-[var(--p1)]"
          >
            <Mark tone="critical" />
            {t["conn.lost"](
              health.fetchedAt
                ? berlinDateTime(new Date(health.fetchedAt).toISOString(), loc)
                : t.none,
            )}
          </div>
        ) : null}

        {halt.data?.halted ? (
          <div
            role="alert"
            className="flex flex-wrap items-center gap-x-3 bg-[var(--p1)] px-4 py-2 text-body font-semibold text-[var(--text-on-critical)]"
          >
            <span>
              <Mark icon="stop" />
              {t["book.halted"](
                halt.data.by ?? "",
                halt.data.since ? berlinTime(halt.data.since, loc) : "",
                halt.data.reason ?? "",
              )}
            </span>
            {screen.view !== "book" ? (
              <button
                type="button"
                className="underline"
                onClick={() => setScreen({ view: "book" })}
              >
                {t["nav.buch"]}
              </button>
            ) : null}
          </div>
        ) : null}

        <main className="flex-1">
          {screen.view === "overview" ? (
            <Lage
              lang={lang}
              now={now}
              lost={lost}
              health={health}
              clock={clock}
              dayAhead={dayAhead}
              portfolio={portfolio}
              telemetry={telemetry}
              alarms={alarmsLive}
              onOpenAlarms={() => setScreen({ view: "alarms" })}
              onNext={() => void next()}
              onOpenTimeline={() => setScreen({ view: "timeline" })}
              onOpenAssets={(quality) => setScreen({ view: "assets", quality, asset: undefined })}
            />
          ) : screen.view === "timeline" ? (
            <Zeitstrahl
              lang={lang}
              clock={clock}
              dayAhead={dayAhead}
              gates={gates}
              onNext={() => void next()}
              canAdvance={canAdvance}
              day={day}
              model={screen.model ?? DEFAULT_MODEL}
              setModel={(model) => setScreen({ model }, true)}
              risk={screen.risk ?? "balanced"}
              pool={screen.pool}
              wi={screen.wi}
              setChoice={(patch) => setScreen(patch, true)}
            />
          ) : screen.view === "plan" ? (
            <Plan
              lang={lang}
              day={day}
              clockNow={clock.data?.now}
              model={screen.model ?? DEFAULT_MODEL}
              risk={screen.risk ?? "balanced"}
              why={screen.why}
              whatIf={screen.wi}
              setChoice={(patch) => setScreen(patch, !("why" in patch))}
            />
          ) : screen.view === "book" ? (
            <Buch
              lang={lang}
              day={day}
              clockNow={clock.data?.now}
              model={screen.model ?? DEFAULT_MODEL}
              risk={screen.risk ?? "balanced"}
              halt={halt.data}
              onHaltChanged={() => void halt.refresh()}
              onOpenPlan={() => setScreen({ view: "plan" })}
            />
          ) : screen.view === "flex" ? (
            <Flex lang={lang} clockNow={clock.data?.now} />
          ) : screen.view === "pq" ? (
            <Pq lang={lang} clockNow={clock.data?.now} />
          ) : screen.view === "assets" ? (
            <Anlagen
              lang={lang}
              screen={screen}
              setScreen={setScreen}
              portfolio={portfolio}
              searchFocus={searchFocus}
            />
          ) : screen.view === "alarms" ? (
            <Meldungen
              lang={lang}
              alarms={alarmsLive}
              focus={screen.alarm}
              onChanged={setAlarmsOverride}
            />
          ) : screen.view === "handover" ? (
            <Uebergabe lang={lang} />
          ) : screen.view === "gallery" ? (
            <Suspense fallback={null}>
              <Gallery lang={lang} />
            </Suspense>
          ) : screen.view === "integrations" ? (
            <Integrationen
              lang={lang}
              connections={connections}
              deliveries={deliveries}
              onResent={() => void deliveries.refresh()}
            />
          ) : (
            <div className="mx-auto max-w-5xl p-6">
              <h1 className="m-0 mb-2 text-large-title font-semibold">{t.notfound}</h1>
              <button
                type="button"
                className="text-[var(--accent)]"
                onClick={() => setScreen({ view: "overview" })}
              >
                {t["notfound.back"]}
              </button>
            </div>
          )}
        </main>

        {/* Always mounted, so screen readers announce what is put into it. */}
        <div
          role="status"
          aria-live="polite"
          className={
            toast
              ? "fixed right-4 bottom-4 rounded-lg border border-[var(--separator)] bg-[var(--surface-raised)] px-4 py-2 text-body shadow-[var(--shadow-popover)]"
              : "sr-only"
          }
        >
          {toast}
        </div>
        {help ? (
          <Shortcuts
            onClose={() => setHelp(false)}
            enabled={keys}
            onToggle={(on) => {
              setKeys(on);
              save("flexpool.shortcuts", on ? "on" : "off");
            }}
          />
        ) : null}
      </div>
    </LangContext.Provider>
  );
}

/** One audio context for the app's lifetime; browsers start it suspended until a click. */
let audio: AudioContext | null = null;

function unlockAudio(): AudioContext | null {
  try {
    audio ??= new AudioContext();
    if (audio.state === "suspended") void audio.resume();
    return audio;
  } catch {
    return null; // no audio device: the badge still shows the alarm
  }
}

/** A short tone — no sound file, no autoplay before the operator arms it. */
function beep() {
  const ctx = unlockAudio();
  if (ctx?.state !== "running") return;
  const osc = ctx.createOscillator();
  const gain = ctx.createGain();
  osc.frequency.value = 880;
  gain.gain.value = 0.15;
  osc.connect(gain).connect(ctx.destination);
  osc.start();
  osc.stop(ctx.currentTime + 0.18);
}

/** Whether sound is armed but the browser still blocks it (a reload before any click, review M6). */
function useAudioBlocked(on: boolean): boolean {
  const [blocked, setBlocked] = useState(false);
  useEffect(() => {
    if (!on) {
      setBlocked(false);
      return;
    }
    const check = () => setBlocked(audio?.state !== "running");
    const unlock = () => {
      unlockAudio();
      window.setTimeout(check, 50);
    };
    check();
    window.addEventListener("pointerdown", unlock);
    window.addEventListener("keydown", unlock);
    const id = window.setInterval(check, 2000);
    return () => {
      window.removeEventListener("pointerdown", unlock);
      window.removeEventListener("keydown", unlock);
      window.clearInterval(id);
    };
  }, [on]);
  return blocked;
}

/** Sounds once for each new unacknowledged P1/P2 alarm while the operator has armed the sound. */
function useAlarmSound(
  data: { alarms: { id: string; priority: number; state: string }[] } | undefined,
  on: boolean,
) {
  const known = useRef<Set<string> | null>(null);
  useEffect(() => {
    if (!data) return;
    const loud = data.alarms.filter((a) => a.priority <= 2 && a.state === "active-unacknowledged");
    const fresh = known.current !== null && loud.some((a) => !known.current?.has(a.id));
    known.current = new Set(loud.map((a) => a.id));
    if (fresh && on) beep();
  }, [data, on]);
}
