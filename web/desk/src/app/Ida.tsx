// The intraday auctions: each corrects the position the auctions before it left. The re-plan, its
// gain, the checks on the position after it and the release are the server's; the desk shows them
// and sends the trader's intent. A person releases (030-intraday-auction/SR-001).
import { useCallback, useState } from "react";
import type { Problem } from "../data/api.ts";
import { api } from "../data/api.ts";
import { usePoll } from "../data/poll.ts";
import type { AuctionBacktestView, IdaPoolView, IdaView } from "../data/schema.ts";
import { amount, euros } from "../format/number.ts";
import { berlinTime } from "../format/time.ts";
import type { Catalogue } from "../i18n/index.ts";
import { CheckList } from "./Checks.tsx";

/** `da`, `ida1`, … as the trader reads it. */
export function auctionName(t: Catalogue, auction: string): string {
  return t[`book.auction.${auction}` as "book.auction.da"] ?? auction;
}

/** Where an auction stands for the trader: its release says more than its gate. */
export function stateOf(ida: IdaView): IdaView["state"] | "released" | "withdrawn" {
  if (ida.state === "cancelled") return ida.state;
  if (ida.release) return ida.release.withdrawn_at ? "withdrawn" : "released";
  return ida.state;
}

/** The auction to look at: the open one, else the next. None once the day's auctions are over. */
export function current(auctions: IdaView[]): IdaView | undefined {
  return auctions.find((a) => a.state === "open") ?? auctions.find((a) => a.state === "waiting");
}

/** The auction whose results `ida` is decided on: the latest before it that took place. */
export function reference(auctions: IdaView[], ida: IdaView): string {
  const took = (a: IdaView) => a.state !== "cancelled" && a.state !== "unavailable";
  return auctions.slice(0, auctions.indexOf(ida)).findLast(took)?.auction ?? "da";
}

const TONE = {
  waiting: "text-[var(--text-2)]",
  open: "font-semibold text-[var(--accent)]",
  closed: "text-[var(--text-2)]",
  cancelled: "text-[var(--text-2)]",
  unavailable: "text-[var(--text-2)]",
  released: "font-semibold text-[var(--done)]",
  withdrawn: "font-semibold text-[var(--p1)]",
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

/** The auction's record over the last days on paper: what its re-plans promised and what they earned. */
function Track({ t, loc, record }: { t: Catalogue; loc: string; record: AuctionBacktestView }) {
  return (
    <p className="m-0 flex flex-wrap gap-x-2 text-body text-[var(--text-2)] tabular-nums">
      <span className="text-[var(--text)]">
        {t["ida.record"](record.held, euros(record.earned, loc), euros(record.expected, loc))}
      </span>
      <span>{t["ida.record.days"](record.won, record.lost, record.held - record.traded)}</span>
    </p>
  );
}

export function Ida({
  t,
  loc,
  day,
  model,
  risk,
  auctions,
  onChanged,
}: {
  t: Catalogue;
  loc: string;
  day: string;
  model: string;
  risk: string;
  auctions: IdaView[];
  onChanged: () => Promise<void> | void;
}) {
  // What the trader opened; `null` closed it, `undefined` leaves the choice to the day.
  const [choice, setChoice] = useState<string | null | undefined>(undefined);
  const fetchRecord = useCallback(() => api.intradayBacktest(day, model, risk), [day, model, risk]);
  const track = usePoll(fetchRecord, 60_000);
  const ida = choice === undefined ? current(auctions) : auctions.find((a) => a.auction === choice);
  const record = track.data?.auctions.find((a) => a.auction === ida?.auction);
  return (
    <section
      aria-labelledby="book-ida"
      className="flex flex-col gap-3 rounded-xl border border-[var(--separator)] bg-[var(--surface)] p-4"
    >
      <h2 id="book-ida" className="m-0 text-title2 font-semibold">
        {t["ida.heading"]}
      </h2>
      <fieldset className="m-0 grid grid-cols-1 gap-2 border-0 p-0 sm:auto-cols-fr sm:grid-flow-col">
        <legend className="sr-only">{t["ida.auctions"]}</legend>
        {auctions.map((a) => (
          <button
            key={a.auction}
            type="button"
            aria-expanded={a === ida}
            onClick={() => setChoice(a === ida ? null : a.auction)}
            className="flex flex-wrap items-baseline justify-between gap-x-2 rounded-lg border border-[var(--separator)] px-3 py-2 text-left text-body aria-expanded:border-[var(--accent)] aria-expanded:bg-[var(--fill)]"
          >
            <span className="font-semibold">
              {auctionName(t, a.auction)}{" "}
              <span className="font-normal text-[var(--text-2)]">{berlinTime(a.gate, loc)}</span>
            </span>
            <span className={TONE[stateOf(a)]}>{t[`ida.state.${stateOf(a)}`]}</span>
          </button>
        ))}
      </fieldset>
      {ida ? (
        <Auction
          key={ida.auction}
          t={t}
          loc={loc}
          day={day}
          ida={ida}
          before={auctionName(t, reference(auctions, ida))}
          onChanged={onChanged}
        />
      ) : null}
      {ida && track.data ? (
        record && record.held > 0 ? (
          <Track t={t} loc={loc} record={record} />
        ) : (
          <p className="m-0 text-body text-[var(--text-2)]">{t["ida.record.none"]}</p>
        )
      ) : null}
    </section>
  );
}

/** One auction: the re-plan per pool, the checks, the release. `before` names the results it is
 *  decided on. */
function Auction({
  t,
  loc,
  day,
  ida,
  before,
  onChanged,
}: {
  t: Catalogue;
  loc: string;
  day: string;
  ida: IdaView;
  before: string;
  onChanged: () => Promise<void> | void;
}) {
  const [problem, setProblem] = useState<Problem | null>(null);
  const [busy, setBusy] = useState(false);
  const gate = berlinTime(ida.gate, loc);
  const from = berlinTime(ida.from, loc);
  const name = auctionName(t, ida.auction);
  const orders = ida.pools.reduce((n, p) => n + p.orders, 0);
  const lo = Math.min(0, ...ida.pools.map((p) => p.gain.p10));
  const hi = Math.max(0, ...ida.pools.map((p) => p.gain.p90));
  const r = ida.release;

  const release = async () => {
    if (busy) return;
    setBusy(true);
    const res = await api.releaseIda(day, ida.auction);
    setBusy(false);
    setProblem(res.ok ? null : res.problem);
    await onChanged();
  };

  return (
    <>
      {ida.state === "unavailable" ? (
        <p className="m-0 text-body text-[var(--text-2)]">{ida.reason}</p>
      ) : ida.state === "waiting" ? (
        <p className="m-0 text-body text-[var(--text-2)]">
          {t["ida.gate.waiting"](gate)}. {t["ida.waiting"](name, before)}
          {from === "00:00" ? null : ` ${t["ida.from"](from)}`}
        </p>
      ) : ida.state === "cancelled" ? (
        <p className="m-0 text-body text-[var(--text-2)]">{t["ida.cancelled"](name)}</p>
      ) : (
        <>
          <p className="m-0 text-body text-[var(--text-2)]">
            <span className="font-semibold text-[var(--text)]">
              {t[ida.state === "open" ? "ida.gate.open" : "ida.gate.closed"](gate)}.
            </span>{" "}
            {t["ida.plan"](
              ida.issued_at ? berlinTime(ida.issued_at, loc) : "—",
              before,
              euros(ida.min_gain_eur, loc),
            )}
            {from === "00:00" ? null : ` ${t["ida.from"](from)}`}
          </p>
          <div className="overflow-x-auto">
            <table className="w-full border-collapse text-body whitespace-nowrap tabular-nums">
              <thead>
                <tr className="text-left text-[var(--text-2)]">
                  <th scope="col" className="py-1 pr-3 font-semibold">
                    {t["book.col.pool"]}
                  </th>
                  <th scope="col" className="px-3 py-1 text-right font-semibold">
                    {t["ida.col.orders"]}
                  </th>
                  <th scope="col" className="px-3 py-1 text-right font-semibold">
                    {t["ida.col.gain"]}
                  </th>
                  <th scope="col" className="px-3 py-1 font-semibold">
                    {t["ida.col.range"]}
                  </th>
                </tr>
              </thead>
              <tbody>
                {ida.pools.map((p) => (
                  <tr key={p.pool} className="border-t border-[var(--separator)]">
                    <th scope="row" className="py-1.5 pr-3 text-left font-semibold">
                      {p.name}
                    </th>
                    <td className="px-3 py-1.5 text-right">
                      {p.kept ? t["ida.kept"] : `${p.orders} · ${amount(p.mwh, loc, "MWh")}`}
                    </td>
                    <td className="px-3 py-1.5 text-right font-semibold">
                      {euros(p.gain.expected, loc)}
                    </td>
                    <td className="px-3 py-1.5">
                      <span className="flex items-center gap-2">
                        <GainBar pool={p} lo={lo} hi={hi} />
                        <span className="text-callout text-[var(--text-2)]">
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
            <p className="m-0 text-callout text-[var(--text-2)]">
              {t["ida.kept.hint"](euros(ida.min_gain_eur, loc))}
            </p>
          ) : null}
          {ida.state === "open" && (!r || r.withdrawn_at) ? (
            <CheckList
              t={t}
              loc={loc}
              checks={ida.checks}
              auction="ida"
              heading={t["ida.checks"](name)}
            />
          ) : null}
        </>
      )}
      {r ? (
        <div className="rounded-lg bg-[var(--fill)] p-3 text-body">
          <p className="m-0 font-semibold">
            {t["ida.released"](
              name,
              r.by,
              berlinTime(r.at, loc),
              r.orders,
              amount(r.mwh, loc, "MWh"),
            )}
            {" · "}
            {t["book.released.buy"](euros(r.buy_eur, loc))}
          </p>
          <p className="m-0 mt-1 font-mono text-callout break-all text-[var(--text-2)]">
            {t["book.digest"]} {r.digest}
          </p>
          {r.withdrawn_at ? (
            <p className="m-0 mt-1 font-semibold text-[var(--p1)]">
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
            className="rounded-lg bg-[var(--accent)] px-4 py-2 text-body font-semibold text-[var(--text-on-accent)] disabled:opacity-40"
          >
            {t["ida.release"](orders, name)}
          </button>
          <span id="ida-release-hint" className="max-w-xl text-callout text-[var(--text-2)]">
            {t["ida.release.hint"](gate)}
          </span>
        </div>
      ) : null}
      {problem ? (
        <p role="alert" className="m-0 text-body text-[var(--p1)]">
          {t["book.failed"](problem.detail ?? problem.title)}
        </p>
      ) : null}
    </>
  );
}
