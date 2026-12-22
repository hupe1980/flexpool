// Übergabe: the shift handover, generated from the journal — what is active, what rests on the
// shelf until when, what happened during the shift, and the notes. The incoming operator accepts
// it; that is on the record. Notes are shown as written text, never as markup.
import { useCallback, useState } from "react";
import { api, type Problem } from "../data/api.ts";
import { usePoll } from "../data/poll.ts";
import type { AlarmView, RecordView } from "../data/schema.ts";
import { berlinDateTime, berlinTime } from "../format/time.ts";
import { type Catalogue, type Lang, locale, useT } from "../i18n/index.ts";
import { PriorityBadge, recordWord, textOf } from "./alarmParts.tsx";
import { ProblemView } from "./ProblemView.tsx";
import { Mark } from "./Status.tsx";

export function Uebergabe({ lang }: { lang: Lang }) {
  const t = useT();
  const loc = locale(lang);
  const [hours, setHours] = useState(8);
  const fetch = useCallback(() => api.handover(hours), [hours]);
  const h = usePoll(fetch, 15_000);
  const [note, setNote] = useState("");
  const [problem, setProblem] = useState<Problem | null>(null);
  const d = h.data;
  const section = (title: string, body: React.ReactNode) => (
    <section className="flex flex-col gap-2 break-inside-avoid">
      <h2 className="m-0 text-title3 font-semibold">{title}</h2>
      {body}
    </section>
  );
  const alarms = (list: AlarmView[], shelved: boolean) =>
    list.length === 0 ? (
      <p className="m-0 text-[var(--text-2)]">{t["ueb.none"]}</p>
    ) : (
      <ul className="m-0 flex list-none flex-col gap-1 p-0">
        {list.map((a) => (
          <li key={a.id} className="flex flex-wrap items-center gap-x-2">
            <PriorityBadge t={t} priority={a.priority} />
            <span>{textOf(lang, a.title)}</span>
            {shelved && a.shelved ? (
              <span className="text-body text-[var(--text-2)]">
                {t["meld.shelved.until"](
                  berlinTime(a.shelved.until, loc),
                  a.shelved.by,
                  a.shelved.reason,
                )}
              </span>
            ) : null}
          </li>
        ))}
      </ul>
    );
  const records = (list: RecordView[]) =>
    list.length === 0 ? (
      <p className="m-0 text-[var(--text-2)]">{t["ueb.none"]}</p>
    ) : (
      <ol className="m-0 flex list-none flex-col gap-1 p-0 text-body">
        {list.map((r) => (
          <li key={r.seq} className="flex flex-wrap gap-x-3">
            <time dateTime={r.at} className="text-[var(--text-2)] tabular-nums">
              {berlinDateTime(r.at, loc)}
            </time>
            <span className="text-[var(--text-2)]">{recordWord(t, r)}</span>
            {r.title ? (
              <span>{textOf(lang, r.title)}</span>
            ) : (
              <span className="font-mono text-callout">{r.alarm}</span>
            )}
          </li>
        ))}
      </ol>
    );
  return (
    <div className="mx-auto flex max-w-4xl flex-col gap-5 p-4 sm:p-6">
      <div className="flex flex-wrap items-end gap-3">
        <h1 className="m-0 flex-1 text-large-title font-semibold">{t["ueb.heading"]}</h1>
        <label className="flex flex-col gap-1 text-body print:hidden">
          <span className="text-[var(--text-2)]">{t["ueb.period"]}</span>
          <select
            value={hours}
            onChange={(e) => setHours(Number(e.target.value))}
            className="rounded-md border border-[var(--separator)] bg-[var(--surface)] px-2 py-1 text-[var(--text)]"
          >
            {[8, 12, 24].map((x) => (
              <option key={x} value={x}>
                {t["ueb.hours"](x)}
              </option>
            ))}
          </select>
        </label>
        <button
          type="button"
          onClick={() => window.print()}
          className="rounded-lg bg-[var(--fill-strong)] px-3 py-1 text-body print:hidden"
        >
          {t["ueb.print"]}
        </button>
      </div>
      {!d ? (
        h.problem ? (
          <ProblemView problem={h.problem} />
        ) : (
          t.loading
        )
      ) : (
        <>
          <p className="m-0 text-[var(--text-2)]">
            {berlinDateTime(d.from, loc)} – {berlinDateTime(d.to, loc)} ·{" "}
            {t["ueb.counts"](
              d.raised_by_priority[0] ?? 0,
              d.raised_by_priority[1] ?? 0,
              d.raised_by_priority[2] ?? 0,
            )}
          </p>
          {section(t["ueb.active"], alarms(d.active, false))}
          {section(t["ueb.shelved"], alarms(d.shelved, true))}
          {section(t["ueb.raised"], records(d.raised))}
          {section(t["ueb.cleared"], records(d.cleared))}
          {d.trading.length > 0
            ? section(
                t["ueb.trading"],
                <ul className="m-0 flex list-none flex-col gap-2 p-0">
                  {d.trading.map((r) => (
                    <li key={r.seq} className="rounded-lg bg-[var(--surface)] p-3">
                      <p className="m-0 font-semibold">
                        {t[`ueb.kind.${r.kind}` as "ueb.kind.halted"] ?? r.kind}
                      </p>
                      <p className="m-0 whitespace-pre-wrap break-words">{r.text}</p>
                      <p className="m-0 mt-1 text-callout text-[var(--text-2)]">
                        {r.who} · {berlinDateTime(r.at, loc)}
                      </p>
                    </li>
                  ))}
                </ul>,
              )
            : null}
          {section(
            t["ueb.notes"],
            <>
              {d.notes.length === 0 ? (
                <p className="m-0 text-[var(--text-2)]">{t["ueb.none"]}</p>
              ) : (
                <ul className="m-0 flex list-none flex-col gap-2 p-0">
                  {d.notes.map((n) => (
                    <li key={n.seq} className="rounded-lg bg-[var(--surface)] p-3">
                      <p className="m-0 whitespace-pre-wrap">{n.text}</p>
                      <p className="m-0 mt-1 text-callout text-[var(--text-2)]">
                        {n.who} · {berlinDateTime(n.at, loc)}
                      </p>
                    </li>
                  ))}
                </ul>
              )}
              <form
                className="flex flex-col gap-2 print:hidden"
                onSubmit={(e) => {
                  e.preventDefault();
                  void api.note(note).then((r) => {
                    if (r.ok) {
                      setNote("");
                      setProblem(null);
                      void h.refresh();
                    } else setProblem(r.problem);
                  });
                }}
              >
                <label className="flex flex-col gap-1 text-body">
                  <span>{t["ueb.note.label"]}</span>
                  <textarea
                    required
                    maxLength={2000}
                    rows={3}
                    value={note}
                    onChange={(e) => setNote(e.target.value)}
                    className="rounded-md border border-[var(--separator)] bg-[var(--surface)] p-2 text-[var(--text)]"
                  />
                </label>
                <div className="flex items-center gap-3">
                  <button
                    type="submit"
                    className="rounded-lg bg-[var(--fill-strong)] px-3 py-1 text-body"
                  >
                    {t["ueb.note.save"]}
                  </button>
                  <span className="text-callout text-[var(--text-2)]">
                    {t["ueb.note.count"](note.length)}
                  </span>
                </div>
                {problem ? (
                  <p role="alert" className="m-0 text-body text-[var(--p1)]">
                    {t["alarm.failed"](problem.detail ?? problem.title)}
                  </p>
                ) : null}
              </form>
            </>,
          )}
          <Accept
            t={t}
            loc={loc}
            accepted={d.accepted ?? null}
            onAccepted={() => void h.refresh()}
          />
        </>
      )}
    </div>
  );
}

function Accept({
  t,
  loc,
  accepted,
  onAccepted,
}: {
  t: Catalogue;
  loc: string;
  accepted: RecordView | null;
  onAccepted: () => void;
}) {
  return (
    <div className="flex flex-wrap items-center gap-3 border-t border-[var(--separator)] pt-4">
      {accepted ? (
        <p className="m-0 font-semibold">
          <span className="text-[var(--done)]">
            <Mark tone="done" />
          </span>
          {t["ueb.accepted"](accepted.who ?? "", berlinTime(accepted.at, loc))}
        </p>
      ) : null}
      <button
        type="button"
        onClick={() => void api.accept().then(onAccepted)}
        className="rounded-lg bg-[var(--accent)] px-3 py-1.5 text-body font-semibold text-[var(--text-on-accent)] print:hidden"
      >
        {t["ueb.accept"]}
      </button>
    </div>
  );
}
