// Buch: between plan and market — the pre-trade checks, the release, the kill switch, and after the
// auction the positions and the Fahrplan. Paper only. Every decision here is the server's: the desk
// shows the checks it got and sends the trader's intent.
import { Fragment, useCallback, useEffect, useRef, useState } from "react";
import type { Problem } from "../data/api.ts";
import { api } from "../data/api.ts";
import { usePoll } from "../data/poll.ts";
import type { HaltView, ReplayView } from "../data/schema.ts";
import { amount, euros } from "../format/number.ts";
import { berlinTime } from "../format/time.ts";
import type { Catalogue } from "../i18n/index.ts";
import { type Lang, locale, useT } from "../i18n/index.ts";
import { Acceptance } from "./Acceptance.tsx";
import { Balancing } from "./Balancing.tsx";
import { CheckList } from "./Checks.tsx";
import { Controls } from "./Controls.tsx";
import { auctionName, Ida } from "./Ida.tsx";
import { Lieferung } from "./Lieferung.tsx";
import { ProblemView } from "./ProblemView.tsx";
import { Realtime } from "./Realtime.tsx";
import { Routes } from "./Routes.tsx";
import { Mark } from "./Status.tsx";

type Props = {
  lang: Lang;
  day: string | undefined;
  clockNow: string | undefined;
  model: string;
  risk: string;
  halt: HaltView | undefined;
  onHaltChanged: () => void;
  onOpenPlan: () => void;
};

const RISK_WORD = {
  neutral: "plan.risk.neutral",
  balanced: "plan.risk.balanced",
  cautious: "plan.risk.cautious",
} as const;

export function Buch({ lang, day, clockNow, model, risk, halt, onHaltChanged, onOpenPlan }: Props) {
  const t = useT();
  const loc = locale(lang);
  const fetchBook = useCallback(() => api.book(day ?? "", model, risk), [day, model, risk]);
  const book = usePoll(fetchBook, 10_000, day !== undefined);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [busy, setBusy] = useState(false);
  const [dialog, setDialog] = useState<"halt" | "resume" | null>(null);
  const refresh = book.refresh;
  const halting = halt?.halted;
  // A new clock instant or a changed halt can change every check: refresh at once.
  useEffect(() => {
    if (clockNow !== undefined || halting !== undefined) void refresh();
  }, [clockNow, halting, refresh]);

  const b = book.data;
  const capacity = b?.positions.some(
    (p) => p.capacity_eur !== null && p.capacity_eur !== undefined,
  );
  const halted = halt?.halted ?? b?.halt.halted ?? false;

  const release = async () => {
    if (!day || busy) return;
    setBusy(true);
    const r = await api.release(day, model, risk);
    setBusy(false);
    setProblem(r.ok ? null : r.problem);
    await refresh();
  };

  return (
    <div className="mx-auto flex max-w-5xl flex-col gap-4 p-4 sm:p-6">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h1 tabIndex={-1} className="m-0 text-large-title font-semibold">
          {t["book.heading"]}
        </h1>
        <div className="flex flex-wrap items-center gap-3">
          <span
            className={`rounded-md px-2 py-0.5 text-body font-semibold ${halted ? "bg-[var(--p1-fill)] text-[var(--p1)]" : "bg-[var(--done-fill)] text-[var(--done)]"}`}
          >
            <Mark icon={halted ? "stop" : "check"} />
            {halted ? t["book.halted.short"] : t["book.trading"]}
          </span>
          {halted ? (
            <button
              type="button"
              onClick={() => setDialog("resume")}
              className="rounded-lg border border-[var(--separator)] bg-[var(--surface)] px-3 py-1.5 text-body font-semibold"
            >
              {t["book.resume"]}
            </button>
          ) : (
            <button
              type="button"
              onClick={() => setDialog("halt")}
              className="rounded-lg bg-[var(--p1)] px-3 py-1.5 text-body font-semibold text-[var(--text-on-critical)]"
            >
              <Mark icon="stop" />
              {t["book.halt"]}
            </button>
          )}
        </div>
      </div>
      <p className="m-0 text-body text-[var(--text-2)]">{t["book.paper"]}</p>

      {b ? (
        <>
          {b.balancing ? (
            <Balancing
              t={t}
              loc={loc}
              day={b.day}
              model={model}
              risk={risk}
              bal={b.balancing}
              onChanged={refresh}
            />
          ) : null}
          <section
            aria-labelledby="book-day"
            className="flex flex-col gap-3 rounded-xl border border-[var(--separator)] bg-[var(--surface)] p-4"
          >
            <h2 id="book-day" className="m-0 text-title2 font-semibold">
              {t["book.day"](b.day)}
            </h2>
            {b.plan ? (
              <p className="m-0 flex flex-wrap gap-x-2 text-body text-[var(--text-2)]">
                <span>
                  {t["book.plan"](
                    b.plan.model,
                    t[RISK_WORD[b.plan.risk as keyof typeof RISK_WORD] ?? "plan.risk.balanced"],
                    berlinTime(b.plan.issued_at, loc),
                  )}
                </span>
                <button
                  type="button"
                  onClick={onOpenPlan}
                  className="text-[var(--accent)] underline"
                >
                  {t["book.plan.open"]}
                </button>
              </p>
            ) : b.plan_problem ? (
              <p className="m-0 text-body text-[var(--p2)]">{b.plan_problem}</p>
            ) : null}
            {b.checks.length > 0 && !b.gate_passed ? (
              <CheckList
                t={t}
                loc={loc}
                checks={b.checks}
                auction="da"
                heading={t["book.checks"]}
              />
            ) : null}
            {b.release ? (
              <div className="rounded-lg bg-[var(--fill)] p-3 text-body">
                <p className="m-0 font-semibold">
                  {t["book.released"](
                    b.release.by,
                    berlinTime(b.release.at, loc),
                    b.release.orders,
                    amount(b.release.mwh, loc, "MWh"),
                  )}
                  {" · "}
                  {t["book.released.buy"](euros(b.release.buy_eur, loc))}
                </p>
                <p className="m-0 mt-1 font-mono text-callout break-all text-[var(--text-2)]">
                  {t["book.digest"]} {b.release.digest}
                </p>
                <Replay t={t} day={b.day} digest={b.release.digest} />
                {b.release.withdrawn_at ? (
                  <p className="m-0 mt-1 font-semibold text-[var(--p1)]">
                    {t["book.withdrawn"](
                      b.release.withdrawn_by ?? "",
                      berlinTime(b.release.withdrawn_at, loc),
                    )}
                  </p>
                ) : null}
              </div>
            ) : (
              <p className="m-0 text-body font-semibold">
                {b.published ? t["book.none.after"] : t["book.none"]}
              </p>
            )}
            {!b.gate_passed && b.plan ? (
              <div className="flex flex-wrap items-center gap-3">
                <button
                  type="button"
                  disabled={!b.can_release || busy}
                  aria-busy={busy}
                  aria-describedby="release-hint"
                  onClick={() => void release()}
                  className="rounded-lg bg-[var(--accent)] px-4 py-2 text-body font-semibold text-[var(--text-on-accent)] disabled:opacity-40"
                >
                  {t["book.release"](b.plan.orders)}
                </button>
                <span id="release-hint" className="max-w-xl text-callout text-[var(--text-2)]">
                  {t["book.release.hint"]}
                </span>
              </div>
            ) : null}
            {problem ? (
              <p role="alert" className="m-0 text-body text-[var(--p1)]">
                {t["book.failed"](problem.detail ?? problem.title)}
              </p>
            ) : null}
          </section>

          {b.intraday.length > 0 && b.release && !b.release.withdrawn_at ? (
            <Ida
              t={t}
              loc={loc}
              day={b.day}
              model={b.release.model}
              risk={b.release.risk}
              auctions={b.intraday}
              onChanged={refresh}
            />
          ) : null}

          {b.positions.length > 0 ? (
            <section aria-labelledby="book-positions" className="flex flex-col gap-2">
              <div className="flex flex-wrap items-baseline justify-between gap-2">
                <h2 id="book-positions" className="m-0 text-title2 font-semibold">
                  {t["book.positions"]}
                </h2>
                <div className="flex flex-wrap gap-4">
                  <a
                    href={api.scheduleUrl(b.day)}
                    download
                    className="text-body text-[var(--accent)] underline"
                  >
                    {t["book.fahrplan"]}
                  </a>
                  <a
                    href={api.nominationUrl(b.day)}
                    download={`nominierung-${b.day}.json`}
                    className="text-body text-[var(--accent)] underline"
                  >
                    {t["book.nomination"]}
                  </a>
                </div>
              </div>
              <div className="overflow-x-auto rounded-xl border border-[var(--separator)] bg-[var(--surface)]">
                <table className="w-full border-collapse text-body whitespace-nowrap tabular-nums">
                  <thead>
                    <tr className="text-left text-[var(--text-2)]">
                      <th scope="col" className="px-3 py-2 font-semibold">
                        {t["book.col.pool"]}
                      </th>
                      <th scope="col" className="px-3 py-2 text-right font-semibold">
                        {t["book.col.bought"]}
                      </th>
                      <th scope="col" className="px-3 py-2 text-right font-semibold">
                        {t["book.col.sold"]}
                      </th>
                      <th scope="col" className="px-3 py-2 text-right font-semibold">
                        {t["book.col.pnl"]}
                      </th>
                      <th scope="col" className="px-3 py-2 text-right font-semibold">
                        {t["book.col.filled"]}
                      </th>
                      {capacity ? (
                        <th scope="col" className="px-3 py-2 text-right font-semibold">
                          {t["book.col.capacity"]}
                        </th>
                      ) : null}
                    </tr>
                  </thead>
                  <tbody>
                    {b.positions.map((p) => (
                      <Fragment key={p.pool}>
                        <tr className="border-t border-[var(--separator)]">
                          <th scope="row" className="px-3 py-1.5 text-left font-semibold">
                            {p.name}
                          </th>
                          <td className="px-3 py-1.5 text-right">
                            {amount(p.bought_mwh, loc, "MWh")}
                          </td>
                          <td className="px-3 py-1.5 text-right">
                            {amount(p.sold_mwh, loc, "MWh")}
                          </td>
                          <td className="px-3 py-1.5 text-right font-semibold">
                            {euros(p.pnl, loc)}
                          </td>
                          <td className="px-3 py-1.5 text-right">
                            {t["book.filled"](p.filled, p.orders)}
                          </td>
                          {capacity ? (
                            <td className="px-3 py-1.5 text-right">
                              {p.capacity_eur === null || p.capacity_eur === undefined
                                ? "–"
                                : euros(p.capacity_eur, loc)}
                            </td>
                          ) : null}
                        </tr>
                        {p.auctions.length > 1
                          ? p.auctions.map((a) => (
                              <tr key={a.auction} className="text-callout text-[var(--text-2)]">
                                <th scope="row" className="py-0.5 pr-3 pl-6 text-left font-normal">
                                  {auctionName(t, a.auction)}
                                </th>
                                <td className="px-3 py-0.5 text-right">
                                  {amount(a.bought_mwh, loc, "MWh")}
                                </td>
                                <td className="px-3 py-0.5 text-right">
                                  {amount(a.sold_mwh, loc, "MWh")}
                                </td>
                                <td className="px-3 py-0.5 text-right">{euros(a.pnl, loc)}</td>
                                <td className="px-3 py-0.5 text-right">
                                  {t["book.filled"](a.filled, a.orders)}
                                </td>
                                {capacity ? <td /> : null}
                              </tr>
                            ))
                          : null}
                      </Fragment>
                    ))}
                  </tbody>
                </table>
              </div>
              <Routes t={t} positions={b.positions} />
            </section>
          ) : null}
          {b.release && !b.release.withdrawn_at && b.published ? (
            <Acceptance t={t} loc={loc} day={b.day} clockNow={clockNow} />
          ) : null}
          {b.release && !b.release.withdrawn_at && b.published ? (
            <Lieferung t={t} loc={loc} day={b.day} clockNow={clockNow} />
          ) : null}
          <Realtime t={t} loc={loc} />
          <Controls t={t} loc={loc} day={b.day} />
        </>
      ) : book.problem ? (
        <ProblemView problem={book.problem} />
      ) : (
        <p className="m-0 py-16 text-center text-[var(--text-2)]">{t.loading}</p>
      )}

      {dialog ? (
        <ReasonDialog
          t={t}
          kind={dialog}
          onClose={() => setDialog(null)}
          onSubmit={async (reason) => {
            const r =
              dialog === "halt" ? await api.haltTrading(reason) : await api.resumeTrading(reason);
            if (!r.ok) return r.problem;
            setDialog(null);
            onHaltChanged();
            await refresh();
            return null;
          }}
        />
      ) : null}
    </div>
  );
}

function ReasonDialog({
  t,
  kind,
  onClose,
  onSubmit,
}: {
  t: Catalogue;
  kind: "halt" | "resume";
  onClose: () => void;
  onSubmit: (reason: string) => Promise<Problem | null>;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const [reason, setReason] = useState("");
  const [problem, setProblem] = useState<Problem | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    ref.current?.showModal();
    return () => {
      if (opener?.isConnected) opener.focus();
      else document.querySelector<HTMLElement>("main h1")?.focus();
    };
  }, []);
  const title = kind === "halt" ? t["book.halt"] : t["book.resume"];
  return (
    <dialog
      ref={ref}
      onClose={onClose}
      aria-labelledby="reason-title"
      className="m-auto w-[min(32rem,calc(100vw-2rem))] rounded-xl border border-[var(--separator)] bg-[var(--surface-raised)] p-5 text-[var(--text)] shadow-[var(--shadow-popover)] backdrop:bg-[var(--scrim)]"
    >
      <h2 id="reason-title" className="m-0 mb-1 text-title3 font-semibold">
        {title}
      </h2>
      <p className="m-0 mb-3 text-body text-[var(--text-2)]">
        {kind === "halt" ? t["book.halt.hint"] : t["book.resume.hint"]}
      </p>
      <form
        className="flex flex-col gap-3"
        onSubmit={(e) => {
          e.preventDefault();
          if (busy) return;
          setBusy(true);
          void onSubmit(reason).then((p) => {
            setBusy(false);
            setProblem(p);
          });
        }}
      >
        <label className="flex flex-col gap-1 text-body">
          <span>{t["book.reason"]}</span>
          <textarea
            required
            maxLength={500}
            rows={3}
            value={reason}
            onChange={(e) => setReason(e.target.value)}
            className="rounded-md border border-[var(--separator)] bg-[var(--surface)] p-2 text-[var(--text)]"
          />
        </label>
        {problem ? (
          <p role="alert" className="m-0 text-body text-[var(--p1)]">
            {t["book.failed"](problem.detail ?? problem.title)}
          </p>
        ) : null}
        <div className="flex justify-end gap-2">
          <button
            type="button"
            onClick={() => ref.current?.close()}
            className="rounded-lg bg-[var(--fill-strong)] px-3 py-1 text-body"
          >
            {t["book.cancel"]}
          </button>
          <button
            type="submit"
            disabled={busy}
            aria-busy={busy}
            className={`rounded-lg px-3 py-1 text-body font-semibold disabled:opacity-60 ${kind === "halt" ? "bg-[var(--p1)] text-[var(--text-on-critical)]" : "bg-[var(--accent)] text-[var(--text-on-accent)]"}`}
          >
            {title}
          </button>
        </div>
      </form>
    </dialog>
  );
}

/** Nachrechnen: the orders recomputed from the journal record alone. */
function Replay({ t, day, digest }: { t: Catalogue; day: string; digest: string }) {
  const [verdict, setVerdict] = useState<ReplayView | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [busy, setBusy] = useState(false);
  // A new release is a new record: the old verdict no longer applies.
  // biome-ignore lint/correctness/useExhaustiveDependencies: reset when the released digest changes
  useEffect(() => {
    setVerdict(null);
    setProblem(null);
  }, [digest]);
  const why = (d: string) =>
    d.startsWith("rules")
      ? t["replay.diff.rules"]
      : d.startsWith("forecast")
        ? t["replay.diff.forecast"]
        : t["replay.diff.orders"];
  return (
    <div className="mt-2 flex flex-wrap items-center gap-x-3 gap-y-1">
      <button
        type="button"
        disabled={busy}
        aria-busy={busy}
        title={t["replay.hint"]}
        onClick={() => {
          setBusy(true);
          void api.replay(day).then((r) => {
            setBusy(false);
            if (r.ok) {
              setVerdict(r.data);
              setProblem(null);
            } else setProblem(r.problem);
          });
        }}
        className="rounded-md border border-[var(--separator)] bg-[var(--surface)] px-2 py-0.5 text-body"
      >
        {t["replay.button"]}
      </button>
      <span role="status" className="text-body">
        {verdict ? (
          verdict.identical ? (
            <span className="font-semibold text-[var(--done)]">
              <Mark tone="done" />
              {t["replay.ok"](verdict.seq)}
            </span>
          ) : (
            <span className="font-semibold text-[var(--p1)]">
              <Mark tone="critical" />
              {t["replay.diff"]} {verdict.differences.map(why).join(", ")}
            </span>
          )
        ) : problem ? (
          <span className="text-[var(--p1)]">
            {t["book.failed"](problem.detail ?? problem.title)}
          </span>
        ) : null}
      </span>
      {verdict?.intraday.map((i) => (
        <span
          key={i.auction}
          title={i.problem ?? undefined}
          className={`text-body font-semibold ${i.identical ? "text-[var(--done)]" : "text-[var(--p1)]"}`}
        >
          <Mark tone={i.identical ? "done" : "critical"} />
          {i.identical
            ? t["replay.ida.ok"](auctionName(t, i.auction), i.seq)
            : t["replay.ida.diff"](auctionName(t, i.auction))}
        </span>
      ))}
      {verdict && (!verdict.controls_current_match || !verdict.routes_current_match) ? (
        <span className="flex flex-wrap items-baseline gap-2 text-body">
          {!verdict.controls_current_match ? (
            <span className="rounded-sm bg-[var(--p2-fill)] px-1.5 text-callout font-semibold">
              <Mark icon="renew" />
              {t["replay.controls.changed"]}
            </span>
          ) : null}
          {!verdict.routes_current_match ? (
            <span className="rounded-sm bg-[var(--p2-fill)] px-1.5 text-callout font-semibold">
              <Mark icon="renew" />
              {t["replay.route.changed"]}
            </span>
          ) : null}
          <span className="text-callout text-[var(--text-2)]">{t["replay.since.hint"]}</span>
        </span>
      ) : null}
    </div>
  );
}
