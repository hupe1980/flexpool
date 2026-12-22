// What came of the day's Fahrplan per Bilanzkreis, as mako reports the TSO's answers (050): only
// delivered, rejected with the TSO's reasons, or accepted, and every quarter confirmed other than
// nominated. The daemon decides every state; this view only shows it.
import { useCallback, useEffect } from "react";
import { api } from "../data/api.ts";
import { usePoll } from "../data/poll.ts";
import type { AcceptanceGroupView, AcceptanceState, AcceptanceView } from "../data/schema.ts";
import { amount } from "../format/number.ts";
import { berlinTime } from "../format/time.ts";
import type { Catalogue } from "../i18n/index.ts";
import { StatusChip, type Tone } from "./Status.tsx";

const TONE: Record<AcceptanceState, Tone> = {
  open: "neutral",
  delivered: "info",
  rejected: "critical",
  accepted: "done",
  "accepted-with-differences": "soon",
};

export function stateWord(t: Catalogue, g: Pick<AcceptanceGroupView, "state" | "final">): string {
  if (g.state === "accepted" && !g.final) return t["acceptance.state.accepted.interim"];
  return t[`acceptance.state.${g.state}`];
}

export function Acceptance({
  t,
  loc,
  day,
  clockNow,
}: {
  t: Catalogue;
  loc: string;
  day: string;
  clockNow: string | undefined;
}) {
  const fetchAcceptance = useCallback(() => api.acceptance(day), [day]);
  const acceptance = usePoll(fetchAcceptance, 10_000);
  const refresh = acceptance.refresh;
  useEffect(() => {
    if (clockNow !== undefined) void refresh();
  }, [clockNow, refresh]);
  const a = acceptance.data;
  return (
    <section aria-labelledby="book-acceptance" className="flex flex-col gap-2">
      <h2 id="book-acceptance" className="m-0 text-title2 font-semibold">
        {t["acceptance.title"]}
      </h2>
      {a ? (
        <AcceptanceBody t={t} loc={loc} a={a} />
      ) : acceptance.problem ? (
        <p role="alert" className="m-0 text-body text-[var(--critical)]">
          {t["acceptance.failed"](acceptance.problem.detail ?? acceptance.problem.title)}
        </p>
      ) : null}
    </section>
  );
}

export function AcceptanceBody({ t, loc, a }: { t: Catalogue; loc: string; a: AcceptanceView }) {
  if (a.groups.length === 0) {
    return <p className="m-0 text-body text-[var(--text-2)]">{t["acceptance.empty"]}</p>;
  }
  return (
    <>
      {a.handed_over ? null : (
        <p className="m-0 text-body text-[var(--text-2)]">{t["acceptance.not_handed_over"]}</p>
      )}
      <ul aria-live="polite" className="m-0 flex list-none flex-col gap-3 p-0">
        {a.groups.map((g) => (
          <li
            key={g.balance_group}
            className="rounded-xl border border-[var(--separator)] bg-[var(--surface)] p-3"
          >
            <Group t={t} loc={loc} g={g} />
          </li>
        ))}
      </ul>
    </>
  );
}

function Group({ t, loc, g }: { t: Catalogue; loc: string; g: AcceptanceGroupView }) {
  return (
    <div className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
        <span className="font-mono text-callout">{g.balance_group}</span>
        <span className="text-body text-[var(--text-2)]">{g.pools.join(", ")}</span>
        <StatusChip tone={TONE[g.state]}>{stateWord(t, g)}</StatusChip>
      </div>
      {g.submission && g.evidence ? (
        <p className="m-0 text-body text-[var(--text-2)]">
          {t["acceptance.submission"](g.submission.document_id, g.submission.version)}
          {" · "}
          {t[`acceptance.evidence.${g.evidence.kind}`]}{" "}
          <span className="font-mono text-callout">{g.evidence.document_id}</span>
          {g.at ? ` · ${berlinTime(g.at, loc)}` : null}
        </p>
      ) : null}
      {g.reasons.length > 0 ? (
        <ul className="m-0 flex flex-col gap-0.5 ps-5 text-body">
          {g.reasons.map((r) => (
            <li key={`${r.code}:${r.text}`}>
              <span className="font-semibold">{r.code}</span> {r.text}
            </li>
          ))}
        </ul>
      ) : null}
      {g.differences.length > 0 ? (
        <section
          aria-label={t["acceptance.differences"](g.differences.length)}
          className="overflow-x-auto"
          // biome-ignore lint/a11y/noNoninteractiveTabindex: a table that scrolls in its own box is reachable by keyboard
          tabIndex={0}
        >
          <table className="border-collapse text-body tabular-nums">
            <caption className="text-start text-body font-semibold">
              {t["acceptance.differences"](g.differences.length)}
            </caption>
            <thead>
              <tr className="text-[var(--text-2)]">
                <th className="pe-4 text-start font-semibold">{t["acceptance.col.quarter"]}</th>
                <th className="pe-4 text-start font-semibold">
                  {t["acceptance.col.counterparty"]}
                </th>
                <th className="pe-4 text-start font-semibold">{t["acceptance.col.direction"]}</th>
                <th className="pe-4 text-end font-semibold">{t["acceptance.col.nominated"]}</th>
                <th className="text-end font-semibold">{t["acceptance.col.confirmed"]}</th>
              </tr>
            </thead>
            <tbody>
              {g.differences.map((d) => (
                <tr key={`${d.counterparty}:${d.direction}:${d.start}`}>
                  <td className="pe-4">{berlinTime(d.start, loc)}</td>
                  <td className="pe-4 font-mono text-callout">{d.counterparty}</td>
                  <td className="pe-4">{t[`acceptance.direction.${d.direction}`]}</td>
                  <td className="pe-4 text-end">{amount(d.nominated_kw, loc, "kW", 0)}</td>
                  <td className="text-end">{amount(d.confirmed_kw, loc, "kW", 0)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </section>
      ) : null}
      {g.superseded.length > 0 ? (
        <details className="text-body text-[var(--text-2)]">
          <summary className="cursor-pointer">
            {t["acceptance.superseded"](g.superseded.length)}
          </summary>
          <ul className="m-0 mt-1 flex flex-col gap-0.5 ps-5">
            {g.superseded.map((s) => (
              <li key={`${s.revision}:${s.version}`}>
                {t["acceptance.superseded.item"](
                  s.version,
                  stateWord(t, { state: s.state, final: true }),
                )}{" "}
                <span className="font-mono text-callout">{s.revision.slice(7, 19)}</span>
              </li>
            ))}
          </ul>
        </details>
      ) : null}
    </div>
  );
}
