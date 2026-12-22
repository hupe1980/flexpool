// Meldungen: what needs attention, one cause at a time. Highest priority first; acknowledging is
// one tap; shelving needs a reason and a time and comes back by itself. Low alarms fold away in a
// flood. Works on a phone — it is where a page lands.
import { useEffect, useRef, useState } from "react";
import { api, type Problem } from "../data/api.ts";
import type { Live } from "../data/poll.ts";
import type { AlarmsView, AlarmView } from "../data/schema.ts";
import { Icon, STATUS_ICON } from "../design/Icon.tsx";
import { berlinDateTime, berlinTime } from "../format/time.ts";
import { type Catalogue, type Lang, locale, useT } from "../i18n/index.ts";
import { PriorityBadge, recordWord, stateOf, textOf } from "./alarmParts.tsx";
import { ProblemView } from "./ProblemView.tsx";
import { Mark } from "./Status.tsx";

type Props = {
  lang: Lang;
  alarms: Live<AlarmsView>;
  focus: string | undefined;
  onChanged: (v: AlarmsView) => void;
};

const LOW_FOLD = 10;

export function Meldungen({ lang, alarms, focus, onChanged }: Props) {
  const t = useT();
  const loc = locale(lang);
  const [shelving, setShelving] = useState<AlarmView | null>(null);
  const [showLow, setShowLow] = useState(false);
  const [error, setError] = useState<Problem | null>(null);
  const d = alarms.data;
  if (!d) {
    return (
      <div className="mx-auto max-w-4xl p-4 sm:p-6">
        <h1 className="m-0 mb-4 text-large-title font-semibold">{t["meld.heading"]}</h1>
        {alarms.problem ? <ProblemView problem={alarms.problem} /> : t.loading}
      </div>
    );
  }
  const act = async (
    p: Promise<{ ok: true; data: AlarmsView } | { ok: false; problem: Problem }>,
  ) => {
    const r = await p;
    if (r.ok) {
      setError(null);
      onChanged(r.data);
    } else setError(r.problem);
  };
  const high = d.alarms.filter((a) => a.priority < 3);
  const low = d.alarms.filter((a) => a.priority >= 3);
  const fold = low.length > LOW_FOLD && !showLow && !low.some((a) => a.id === focus);
  const card = (a: AlarmView) => (
    <AlarmCard
      key={a.id}
      t={t}
      lang={lang}
      loc={loc}
      a={a}
      open={a.id === focus}
      onAck={() => void act(api.acknowledge(a.id))}
      onShelve={() => setShelving(a)}
    />
  );
  return (
    <div className="mx-auto flex max-w-4xl flex-col gap-4 p-4 sm:p-6">
      <h1 tabIndex={-1} className="m-0 text-large-title font-semibold">
        {t["meld.heading"]}
      </h1>
      <Kpis t={t} loc={loc} d={d} />
      {error ? (
        <div role="alert" className="text-[var(--p1)]">
          {t["alarm.failed"](error.detail ?? error.title)}
        </div>
      ) : null}
      {d.alarms.length === 0 ? (
        <p className="m-0 flex items-center gap-2 text-title2 text-[var(--text-2)]">
          <span className="text-[var(--done)]">
            <Icon name={STATUS_ICON.done} />
          </span>
          {t["meld.calm"]}
        </p>
      ) : (
        <ul className="m-0 flex list-none flex-col gap-2 p-0">
          {high.map(card)}
          {fold ? (
            <li>
              <button
                type="button"
                onClick={() => setShowLow(true)}
                className="text-body text-[var(--accent)]"
              >
                {t["meld.low.show"](low.length)}
              </button>
            </li>
          ) : (
            low.map(card)
          )}
          {low.length > LOW_FOLD && showLow ? (
            <li>
              <button
                type="button"
                onClick={() => setShowLow(false)}
                className="text-body text-[var(--accent)]"
              >
                {t["meld.low.hide"]}
              </button>
            </li>
          ) : null}
        </ul>
      )}
      {d.shelved.length > 0 ? (
        <section aria-labelledby="shelved-h" className="flex flex-col gap-2">
          <h2 id="shelved-h" className="m-0 text-title3 font-semibold">
            {t["meld.shelved"]}
          </h2>
          <ul className="m-0 flex list-none flex-col gap-2 p-0">
            {d.shelved.map((a) => (
              <li
                key={a.id}
                className="flex flex-wrap items-center gap-x-3 gap-y-1 rounded-xl border border-dashed border-[var(--separator)] p-3"
              >
                <PriorityBadge t={t} priority={a.priority} />
                <span className="font-semibold">{textOf(lang, a.title)}</span>
                <span className="text-body text-[var(--text-2)]">
                  {a.shelved
                    ? t["meld.shelved.until"](
                        berlinTime(a.shelved.until, loc),
                        a.shelved.by,
                        a.shelved.reason,
                      )
                    : null}
                </span>
                <button
                  type="button"
                  onClick={() => void act(api.unshelve(a.id))}
                  className="ml-auto text-body text-[var(--accent)]"
                >
                  {t["alarm.unshelve"]}
                </button>
              </li>
            ))}
          </ul>
        </section>
      ) : null}
      <details>
        <summary className="cursor-pointer text-body">{t["meld.history"]}</summary>
        <ol className="m-0 mt-2 flex list-none flex-col gap-1 p-0 text-body">
          {d.recent.slice(0, 30).map((r) => (
            <li key={r.seq} className="flex flex-wrap gap-x-3">
              <time dateTime={r.at} className="text-[var(--text-2)] tabular-nums">
                {berlinDateTime(r.at, loc)}
              </time>
              <span className="font-semibold">{recordWord(t, r)}</span>
              {r.title ? (
                <span>{textOf(lang, r.title)}</span>
              ) : r.alarm ? (
                <span className="font-mono text-callout">{r.alarm}</span>
              ) : null}
              {r.who ? <span className="text-[var(--text-2)]">{r.who}</span> : null}
              {r.text ? <span className="whitespace-pre-wrap">{r.text}</span> : null}
            </li>
          ))}
        </ol>
      </details>
      {shelving ? (
        <ShelveDialog
          t={t}
          lang={lang}
          alarm={shelving}
          onClose={() => setShelving(null)}
          onShelve={async (minutes, reason) => {
            const r = await api.shelve(shelving.id, minutes, reason);
            if (r.ok) {
              onChanged(r.data);
              setShelving(null);
              return null;
            }
            return r.problem;
          }}
        />
      ) : null}
    </div>
  );
}

function Kpis({ t, loc, d }: { t: Catalogue; loc: string; d: AlarmsView }) {
  const k = d.kpis;
  const n = (v: number) => new Intl.NumberFormat(loc, { maximumFractionDigits: 2 }).format(v);
  return (
    <section
      aria-label={t["meld.kpi.label"]}
      className="flex flex-wrap gap-x-4 gap-y-1 text-body text-[var(--text-2)]"
    >
      <span>{t["meld.kpi.rate"](n(k.rate_per_10min), n(k.target_per_10min))}</span>
      <span className={k.flood ? "font-semibold text-[var(--p1)]" : ""}>
        {k.flood ? <Mark tone="critical" /> : null}
        {t["meld.kpi.peak"](k.peak_10min)}
        {k.flood ? ` · ${t["meld.kpi.flood"]}` : ""}
      </span>
      {k.standing > 0 ? <span>{t["meld.kpi.standing"](k.standing)}</span> : null}
      {k.top.some((x) => x.count > 1) ? (
        <span>
          {t["meld.kpi.top"]}:{" "}
          {k.top
            .filter((x) => x.count > 1)
            .slice(0, 3)
            .map(
              (x) =>
                `${x.alarm.split("/")[1] ?? x.alarm} ×${x.count}${x.chattering ? ` (${t["meld.kpi.chatter"]})` : ""}`,
            )
            .join(", ")}
        </span>
      ) : null}
    </section>
  );
}

function AlarmCard({
  t,
  lang,
  loc,
  a,
  open,
  onAck,
  onShelve,
}: {
  t: Catalogue;
  lang: Lang;
  loc: string;
  a: AlarmView;
  open: boolean;
  onAck: () => void;
  onShelve: () => void;
}) {
  const ref = useRef<HTMLLIElement>(null);
  useEffect(() => {
    if (open) ref.current?.scrollIntoView({ block: "center" });
  }, [open]);
  const unacked = a.state !== "active-acknowledged";
  const border =
    a.priority === 1
      ? "border-[var(--p1)]"
      : unacked
        ? "border-[var(--separator)]"
        : "border-transparent";
  return (
    <li
      ref={ref}
      aria-label={textOf(lang, a.title)}
      className={`flex flex-col gap-2 rounded-xl border bg-[var(--surface)] p-3 ${border} ${open ? "ring-2 ring-[var(--accent)]" : ""}`}
    >
      <div className="flex flex-wrap items-start gap-x-3 gap-y-2">
        <PriorityBadge t={t} priority={a.priority} />
        <div className="flex min-w-48 flex-1 flex-col">
          <span className={`font-semibold ${unacked ? "" : "text-[var(--text-2)]"}`}>
            {textOf(lang, a.title)}
          </span>
          <span className="text-body text-[var(--text-2)]">
            <time dateTime={a.raised_at}>{t["alarm.since"](berlinDateTime(a.raised_at, loc))}</time>
            {" · "}
            {stateOf(t, a)}
            {a.affected > 1 ? ` · ${t["alarm.affected"](a.affected)}` : ""}
          </span>
          {a.acknowledged_by && a.acknowledged_at ? (
            <span className="text-callout text-[var(--text-2)]">
              {t["alarm.acked"](a.acknowledged_by, berlinTime(a.acknowledged_at, loc))}
            </span>
          ) : null}
        </div>
        <div className="flex gap-2">
          {unacked ? (
            <button
              type="button"
              onClick={onAck}
              className="min-h-9 rounded-lg bg-[var(--accent)] px-3 text-body font-semibold text-[var(--text-on-accent)]"
            >
              {t["alarm.ack"]}
            </button>
          ) : null}
          {a.state !== "returned-unacknowledged" ? (
            <button
              type="button"
              onClick={onShelve}
              className="min-h-9 rounded-lg bg-[var(--fill-strong)] px-3 text-body"
            >
              {t["alarm.shelve"]}
            </button>
          ) : null}
        </div>
      </div>
      <details open={open}>
        <summary className="cursor-pointer text-body text-[var(--text-2)]">
          {t["alarm.details"]} · {t["alarm.respond"](a.respond_minutes)}
        </summary>
        <dl className="m-0 mt-2 grid gap-x-4 gap-y-1 text-body sm:grid-cols-[8rem_1fr]">
          <dt className="text-[var(--text-2)]">{t["alarm.action"]}</dt>
          <dd className="m-0 font-semibold">{textOf(lang, a.action)}</dd>
          <dt className="text-[var(--text-2)]">{t["alarm.cause"]}</dt>
          <dd className="m-0">{textOf(lang, a.cause)}</dd>
          <dt className="text-[var(--text-2)]">{t["alarm.consequence"]}</dt>
          <dd className="m-0">{textOf(lang, a.consequence)}</dd>
        </dl>
      </details>
    </li>
  );
}

function ShelveDialog({
  t,
  lang,
  alarm,
  onClose,
  onShelve,
}: {
  t: Catalogue;
  lang: Lang;
  alarm: AlarmView;
  onClose: () => void;
  onShelve: (minutes: number, reason: string) => Promise<Problem | null>;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const [reason, setReason] = useState("");
  const [hours, setHours] = useState(1);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    ref.current?.showModal();
    // The opener (the card's Shelve button) may be gone after shelving: then the page heading.
    return () => {
      if (opener?.isConnected) opener.focus();
      else document.querySelector<HTMLElement>("main h1")?.focus();
    };
  }, []);
  return (
    <dialog
      ref={ref}
      onClose={onClose}
      aria-labelledby="shelve-title"
      className="m-auto w-[min(32rem,calc(100vw-2rem))] rounded-xl border border-[var(--separator)] bg-[var(--surface-raised)] p-5 text-[var(--text)] shadow-[var(--shadow-popover)] backdrop:bg-[var(--scrim)]"
    >
      <h2 id="shelve-title" className="m-0 mb-1 text-title3 font-semibold">
        {t["shelve.title"]}
      </h2>
      <p className="m-0 mb-3 text-body text-[var(--text-2)]">{textOf(lang, alarm.title)}</p>
      <form
        className="flex flex-col gap-3"
        onSubmit={(e) => {
          e.preventDefault();
          if (busy) return;
          setBusy(true);
          void onShelve(hours * 60, reason).then((p) => {
            setBusy(false);
            setProblem(p);
          });
        }}
      >
        <label className="flex flex-col gap-1 text-body">
          <span>{t["shelve.reason"]}</span>
          <textarea
            required
            maxLength={500}
            rows={3}
            value={reason}
            onChange={(e) => setReason(e.target.value)}
            aria-describedby="shelve-hint"
            className="rounded-md border border-[var(--separator)] bg-[var(--surface)] p-2 text-[var(--text)]"
          />
          <span id="shelve-hint" className="text-callout text-[var(--text-2)]">
            {t["shelve.reason.hint"]}
          </span>
        </label>
        <label className="flex flex-col gap-1 text-body">
          <span>{t["shelve.duration"]}</span>
          <select
            value={hours}
            onChange={(e) => setHours(Number(e.target.value))}
            className="rounded-md border border-[var(--separator)] bg-[var(--surface)] px-2 py-1 text-[var(--text)]"
          >
            {[1, 2, 4, 8].map((h) => (
              <option key={h} value={h}>
                {t["shelve.hours"](h)}
              </option>
            ))}
          </select>
        </label>
        {problem ? (
          <p role="alert" className="m-0 text-body text-[var(--p1)]">
            {t["alarm.failed"](problem.detail ?? problem.title)}
          </p>
        ) : null}
        <div className="flex justify-end gap-2">
          <button
            type="button"
            onClick={() => ref.current?.close()}
            className="rounded-lg bg-[var(--fill-strong)] px-3 py-1 text-body"
          >
            {t["shelve.cancel"]}
          </button>
          <button
            type="submit"
            disabled={busy}
            aria-busy={busy}
            className="rounded-lg bg-[var(--accent)] px-3 py-1 text-body font-semibold text-[var(--text-on-accent)] disabled:opacity-60"
          >
            {t["shelve.submit"]}
          </button>
        </div>
      </form>
    </dialog>
  );
}
