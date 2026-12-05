// IDA1: the first intraday auction corrects the day-ahead position. The re-plan, its gain, the
// checks on the position after it and the release are the server's; the desk shows them and sends
// the trader's intent. A person releases (030-intraday-auction/SR-001).
import { useState } from "react";
import type { Problem } from "../data/api.ts";
import { api } from "../data/api.ts";
import type { IdaPoolView, IdaView } from "../data/schema.ts";
import { amount, euros } from "../format/number.ts";
import { berlinTime } from "../format/time.ts";
import type { Catalogue } from "../i18n/index.ts";
import { CheckList } from "./Checks.tsx";

const STATE_TONE = {
  waiting: "bg-[var(--fill)] text-[var(--text-2)]",
  open: "bg-[var(--info-fill)] text-[var(--text)]",
  closed: "bg-[var(--fill)] text-[var(--text-2)]",
  unavailable: "bg-[var(--fill)] text-[var(--text-2)]",
} as const;

/** The P10–P90 range of a pool's gain on a scale shared by every pool, the expected gain marked. */
function GainBar({ pool, lo, hi }: { pool: IdaPoolView; lo: number; hi: number }) {
  const span = hi - lo || 1;
  const at = (v: number) => `${((v - lo) / span) * 100}%`;
  return (
    <span aria-hidden className="relative inline-block h-2 w-24 rounded-full bg-[var(--fill)]">
      <span
        className="absolute inset-y-0 rounded-full bg-[var(--accent)] opacity-40"
        style={{ left: at(pool.gain.p10), right: `calc(100% - ${at(pool.gain.p90)})` }}
      />
      <span
        className="absolute -inset-y-0.5 w-0.5 rounded-full bg-[var(--accent)]"
        style={{ left: at(pool.gain.expected) }}
      />
    </span>
  );
}

export function Ida({
  t,
  loc,
  day,
  ida,
  onChanged,
}: {
  t: Catalogue;
  loc: string;
  day: string;
  ida: IdaView;
  onChanged: () => Promise<void> | void;
}) {
  const [problem, setProblem] = useState<Problem | null>(null);
  const [busy, setBusy] = useState(false);
  const gate = berlinTime(ida.gate, loc);
  const orders = ida.pools.reduce((n, p) => n + p.orders, 0);
  const lo = Math.min(0, ...ida.pools.map((p) => p.gain.p10));
  const hi = Math.max(0, ...ida.pools.map((p) => p.gain.p90));
  const r = ida.release;

  const release = async () => {
    if (busy) return;
    setBusy(true);
    const res = await api.releaseIda1(day);
    setBusy(false);
    setProblem(res.ok ? null : res.problem);
    await onChanged();
  };

  return (
    <section
      aria-labelledby="book-ida1"
      className="flex flex-col gap-3 rounded-xl border border-[var(--separator)] bg-[var(--surface)] p-4"
    >
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <h2 id="book-ida1" className="m-0 text-lg font-semibold">
          {t["ida.heading"]}
        </h2>
        <span className={`rounded-md px-2 py-0.5 text-sm font-medium ${STATE_TONE[ida.state]}`}>
          {t[`ida.state.${ida.state}`](gate)}
        </span>
      </div>
      {ida.state === "unavailable" ? (
        <p className="m-0 text-sm text-[var(--text-2)]">{ida.reason}</p>
      ) : ida.state === "waiting" ? (
        <p className="m-0 text-sm text-[var(--text-2)]">{t["ida.waiting.hint"]}</p>
      ) : (
        <>
          <p className="m-0 text-sm text-[var(--text-2)]">
            {t["ida.plan"](
              ida.issued_at ? berlinTime(ida.issued_at, loc) : "—",
              euros(ida.min_gain_eur, loc),
            )}
          </p>
          <div className="overflow-x-auto">
            <table className="w-full border-collapse text-sm whitespace-nowrap tabular-nums">
              <thead>
                <tr className="text-left text-[var(--text-2)]">
                  <th scope="col" className="py-1 pr-3 font-medium">
                    {t["book.col.pool"]}
                  </th>
                  <th scope="col" className="px-3 py-1 text-right font-medium">
                    {t["ida.col.orders"]}
                  </th>
                  <th scope="col" className="px-3 py-1 text-right font-medium">
                    {t["ida.col.gain"]}
                  </th>
                  <th scope="col" className="px-3 py-1 font-medium">
                    {t["ida.col.range"]}
                  </th>
                </tr>
              </thead>
              <tbody>
                {ida.pools.map((p) => (
                  <tr key={p.pool} className="border-t border-[var(--separator)]">
                    <th scope="row" className="py-1.5 pr-3 text-left font-medium">
                      {p.name}
                    </th>
                    <td className="px-3 py-1.5 text-right">
                      {p.kept ? t["ida.kept"] : `${p.orders} · ${amount(p.mwh, loc, "MWh")}`}
                    </td>
                    <td className="px-3 py-1.5 text-right font-medium">
                      {euros(p.gain.expected, loc)}
                    </td>
                    <td className="px-3 py-1.5">
                      <span className="flex items-center gap-2">
                        <GainBar pool={p} lo={lo} hi={hi} />
                        <span className="text-xs text-[var(--text-2)]">
                          {t["ida.range"](euros(p.gain.p10, loc), euros(p.gain.p90, loc))}
                        </span>
                      </span>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          {ida.pools.some((p) => p.kept) ? (
            <p className="m-0 text-xs text-[var(--text-2)]">
              {t["ida.kept.hint"](euros(ida.min_gain_eur, loc))}
            </p>
          ) : null}
          {ida.state === "open" && (!r || r.withdrawn_at) ? (
            <CheckList
              t={t}
              loc={loc}
              checks={ida.checks}
              auction="ida1"
              heading={t["ida.checks"]}
            />
          ) : null}
        </>
      )}
      {r ? (
        <div className="rounded-lg bg-[var(--fill)] p-3 text-sm">
          <p className="m-0 font-medium">
            {t["ida.released"](r.by, berlinTime(r.at, loc), r.orders, amount(r.mwh, loc, "MWh"))}
            {" · "}
            {t["book.released.buy"](euros(r.buy_eur, loc))}
          </p>
          <p className="m-0 mt-1 font-mono text-xs break-all text-[var(--text-2)]">
            {t["book.digest"]} {r.digest}
          </p>
          {r.withdrawn_at ? (
            <p className="m-0 mt-1 font-medium text-[var(--p1)]">
              {t["book.withdrawn"](r.withdrawn_by ?? "", berlinTime(r.withdrawn_at, loc))}
            </p>
          ) : null}
        </div>
      ) : null}
      {ida.state === "open" && (!r || r.withdrawn_at) ? (
        <div className="flex flex-wrap items-center gap-3">
          <button
            type="button"
            disabled={!ida.can_release || busy}
            aria-busy={busy}
            aria-describedby="ida-release-hint"
            onClick={() => void release()}
            className="rounded-lg bg-[var(--accent)] px-4 py-2 text-sm font-semibold text-[var(--text-on-accent)] disabled:opacity-40"
          >
            {t["ida.release"](orders)}
          </button>
          <span id="ida-release-hint" className="max-w-xl text-xs text-[var(--text-2)]">
            {t["ida.release.hint"](gate)}
          </span>
        </div>
      ) : null}
      {problem ? (
        <p role="alert" className="m-0 text-sm text-[var(--p1)]">
          {t["book.failed"](problem.detail ?? problem.title)}
        </p>
      ) : null}
    </section>
  );
}
