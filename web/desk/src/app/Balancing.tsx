// Regelleistung: FCR and aFRR capacity bids for the day, before the day-ahead. The reserve, its
// prices and the checks are the server's; the desk shows them and sends the trader's intent. A
// person releases (031-balancing-bids/SR-001).
import { type ReactNode, useEffect, useState } from "react";
import type { Problem } from "../data/api.ts";
import { api } from "../data/api.ts";
import type {
  BalancingPoolView,
  BalancingReplayView,
  BalancingView,
  BidView,
} from "../data/schema.ts";
import { amount, euros } from "../format/number.ts";
import { berlinTime } from "../format/time.ts";
import type { Catalogue } from "../i18n/index.ts";
import { CheckList } from "./Checks.tsx";
import { Mark } from "./Status.tsx";

const PRODUCTS = ["fcr", "afrr-pos", "afrr-neg"] as const;
const PRODUCT_NAME = { fcr: "FCR", "afrr-pos": "aFRR⁺", "afrr-neg": "aFRR⁻" } as const;
const FAMILY_NAME: Record<string, string> = { fcr: "FCR", afrr: "aFRR" };

const families = (f: string[]) => f.map((x) => FAMILY_NAME[x] ?? x).join(", ");

function Chip({ name, at, open, loc, t }: GateProps) {
  return (
    <span
      className={`rounded-md px-2 py-0.5 text-body font-semibold ${open ? "bg-[var(--info-fill)] text-[var(--text)]" : "bg-[var(--fill)] text-[var(--text-2)]"}`}
    >
      {open ? t["bal.gate.open"](name, berlinTime(at, loc)) : t["bal.gate.closed"](name)}
    </span>
  );
}
type GateProps = { name: string; at: string; open: boolean; loc: string; t: Catalogue };

/** One bid: MW and capacity price, then the chance before the results or the award after. */
function Cell({ bid, t, loc }: { bid: BidView | undefined; t: Catalogue; loc: string }) {
  if (!bid) return <td className="px-2 py-1.5 text-center text-[var(--text-2)]">–</td>;
  const price = Number(bid.price);
  const a = bid.award;
  return (
    <td
      className={`px-2 py-1.5 text-right align-top ${bid.withdrawn ? "text-[var(--text-2)] line-through" : a && !a.awarded ? "text-[var(--text-2)]" : ""}`}
    >
      <span className="block font-semibold">{amount(bid.mw, loc, "MW", 0)}</span>
      <span className="block">{amount(price, loc, "€/MW", 2)}</span>
      <span className="block text-callout text-[var(--text-2)]">
        {a ? (
          a.awarded ? (
            <span className="text-[var(--done)]">
              <Mark tone="done" />
              {t["bal.won"](euros(a.revenue_eur, loc))}
            </span>
          ) : (
            <span>
              <Mark tone="critical" />
              {t["bal.lost"](amount(a.clearing, loc, "€", 2))}
            </span>
          )
        ) : (
          t["bal.chance"](amount(bid.share * 100, loc, "%", 0))
        )}
      </span>
      {bid.energy_price ? (
        <span className="block text-callout text-[var(--text-2)]">
          {t["bal.energy"](amount(Number(bid.energy_price), loc, "€/MWh", 2))}
        </span>
      ) : null}
    </td>
  );
}

/** How much of the power allowed per direction a block's bids commit: up (FCR + aFRR⁺) and down
 * (FCR + aFRR⁻), each a thin bar; awarded or still open MW count, lost ones not. */
function Gauge({
  bids,
  limit,
  t,
  loc,
}: {
  bids: BidView[];
  limit: number;
  t: Catalogue;
  loc: string;
}) {
  const mw = (k: string) =>
    bids
      .filter((b) => b.product === k && !b.withdrawn && (b.award?.awarded ?? true))
      .reduce((n, b) => n + b.mw, 0);
  const up = mw("fcr") + mw("afrr-pos");
  const down = mw("fcr") + mw("afrr-neg");
  const bar = (v: number, arrow: string) => (
    <span className="flex items-center gap-1 text-caption leading-none">
      {arrow}
      <span className="block h-1 w-full overflow-hidden rounded-full bg-[var(--fill)]">
        <span
          className="block h-full rounded-full bg-[var(--accent)]"
          style={{ width: `${limit > 0 ? Math.min(100, (v / limit) * 100) : 0}%` }}
        />
      </span>
    </span>
  );
  return (
    <span
      className="mt-1 ml-auto flex w-20 flex-col gap-0.5"
      title={t["bal.gauge"](
        amount(up, loc, "MW", 0),
        amount(down, loc, "MW", 0),
        amount(limit, loc, "MW", 0),
      )}
    >
      <span className="sr-only">
        {t["bal.gauge"](
          amount(up, loc, "MW", 0),
          amount(down, loc, "MW", 0),
          amount(limit, loc, "MW", 0),
        )}
      </span>
      <span aria-hidden className="contents">
        {bar(up, "↑")}
        {bar(down, "↓")}
      </span>
    </span>
  );
}

function PoolGrid({ p, t, loc }: { p: BalancingPoolView; t: Catalogue; loc: string }) {
  return (
    // A table wider than the window scrolls in its own box, which the keyboard can reach too.
    // biome-ignore lint/a11y/noNoninteractiveTabindex: a scrolling region must take focus (WCAG 2.1.1)
    <section className="relative overflow-x-auto" aria-label={p.name} tabIndex={0}>
      <table className="w-full border-collapse text-body whitespace-nowrap tabular-nums">
        <caption className="pb-1 text-left text-body">
          <span className="font-semibold">{p.name}</span>{" "}
          <span className="text-[var(--text-2)]">
            {t["bal.group"](
              amount(p.group_mw, loc, "MW", 0),
              amount(p.direction_mw, loc, "MW", 0),
              p.direction_mw < p.group_mw,
            )}
          </span>
        </caption>
        <thead>
          <tr className="text-[var(--text-2)]">
            <th scope="col" className="py-1 pr-2 text-left font-semibold">
              <span className="sr-only">{t["bal.col.product"]}</span>
            </th>
            {p.blocks.map((b) => (
              <th
                key={b.start}
                scope="col"
                className="px-2 py-1 text-right align-bottom font-semibold"
              >
                {berlinTime(b.start, loc)}–{berlinTime(b.end, loc)}
                <Gauge bids={b.bids} limit={p.direction_mw} t={t} loc={loc} />
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {PRODUCTS.map((k) => (
            <tr key={k} className="border-t border-[var(--separator)]">
              <th scope="row" className="py-1.5 pr-2 text-left align-top font-semibold">
                {PRODUCT_NAME[k]}
              </th>
              {p.blocks.map((b) => (
                <Cell key={b.start} bid={b.bids.find((x) => x.product === k)} t={t} loc={loc} />
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </section>
  );
}

/** Nachrechnen: the bids recomputed from the journal record alone. */
function Replay({ t, day, digest }: { t: Catalogue; day: string; digest: string }) {
  const [verdict, setVerdict] = useState<BalancingReplayView | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [busy, setBusy] = useState(false);
  // biome-ignore lint/correctness/useExhaustiveDependencies: reset when the released digest changes
  useEffect(() => {
    setVerdict(null);
    setProblem(null);
  }, [digest]);
  return (
    <div className="mt-2 flex flex-wrap items-center gap-x-3 gap-y-1">
      <button
        type="button"
        disabled={busy}
        aria-busy={busy}
        title={t["replay.hint"]}
        onClick={() => {
          setBusy(true);
          void api.balancingReplay(day).then((r) => {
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
              {t["replay.diff"]} {verdict.difference ?? t["replay.diff.orders"]}
            </span>
          )
        ) : problem ? (
          <span className="text-[var(--p1)]">
            {t["book.failed"](problem.detail ?? problem.title)}
          </span>
        ) : null}
      </span>
    </div>
  );
}

export function Balancing({
  t,
  loc,
  day,
  model,
  risk,
  bal,
  onChanged,
}: {
  t: Catalogue;
  loc: string;
  day: string;
  model: string;
  risk: string;
  bal: BalancingView;
  onChanged: () => Promise<void> | void;
}) {
  const [problem, setProblem] = useState<Problem | null>(null);
  const [busy, setBusy] = useState(false);
  const r = bal.release;
  const active = r ? r.families.filter((f) => !r.withdrawn.some((w) => w.family === f)) : [];
  const open = [bal.fcr_open ? "fcr" : null, bal.afrr_open ? "afrr" : null].filter(
    (f): f is string => f !== null && bal.pools.some((p) => hasFamily(p, f)),
  );
  const canAct = bal.state === "open" && active.length === 0;

  const release = async () => {
    if (busy) return;
    setBusy(true);
    const res = await api.releaseBalancing(day, model, risk);
    setBusy(false);
    setProblem(res.ok ? null : res.problem);
    await onChanged();
  };

  return (
    <section
      aria-labelledby="book-balancing"
      className="flex flex-col gap-3 rounded-xl border border-[var(--separator)] bg-[var(--surface)] p-4"
    >
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <h2 id="book-balancing" className="m-0 text-title2 font-semibold">
          {t["bal.heading"]}
        </h2>
        <div className="flex flex-wrap gap-2">
          <Chip name="FCR" at={bal.fcr_gate} open={bal.fcr_open} loc={loc} t={t} />
          <Chip name="aFRR" at={bal.afrr_gate} open={bal.afrr_open} loc={loc} t={t} />
        </div>
      </div>
      {bal.state === "unavailable" ? (
        <p className="m-0 text-body text-[var(--text-2)]">{bal.reason}</p>
      ) : (
        <>
          <Fold folded={bal.state === "closed"} summary={t["bal.blocks"]}>
            <p className="m-0 text-body text-[var(--text-2)]">
              {t["bal.plan"](bal.issued_at ? berlinTime(bal.issued_at, loc) : "—")}
            </p>
            {bal.pools.map((p) => (
              <PoolGrid key={p.pool} p={p} t={t} loc={loc} />
            ))}
          </Fold>
          {bal.skipped.length > 0 ? (
            <ul className="m-0 list-none p-0 text-body text-[var(--text-2)]">
              {bal.skipped.map((s) => (
                <li key={s.pool}>
                  {t["bal.skipped"](
                    s.name,
                    t[`bal.skip.${s.reason}` as "bal.skip.n-minus-1"] ?? s.reason,
                  )}
                </li>
              ))}
            </ul>
          ) : null}
          <p className="m-0 text-body">
            <span className="font-semibold">{t["bal.expected"](euros(bal.expected_eur, loc))}</span>
            {bal.awarded_eur !== null && bal.awarded_eur !== undefined ? (
              <>
                {" · "}
                <span className="font-semibold text-[var(--done)]">
                  {t["bal.awarded"](euros(bal.awarded_eur, loc))}
                </span>
              </>
            ) : null}
          </p>
          {canAct ? (
            <CheckList
              t={t}
              loc={loc}
              checks={bal.checks}
              auction="balancing"
              heading={t["bal.checks"]}
            />
          ) : null}
        </>
      )}
      {r ? (
        <div className="rounded-lg bg-[var(--fill)] p-3 text-body">
          <p className="m-0 font-semibold">
            {t["bal.released"](r.by, berlinTime(r.at, loc), families(r.families))}
          </p>
          <p className="m-0 mt-1 font-mono text-callout break-all text-[var(--text-2)]">
            {t["book.digest"]} {r.digest}
          </p>
          <Replay t={t} day={day} digest={r.digest} />
          {r.withdrawn.map((w) => (
            <p key={w.family} className="m-0 mt-1 font-semibold text-[var(--p1)]">
              {t["bal.withdrawn"](families([w.family]), w.by, berlinTime(w.at, loc))}
            </p>
          ))}
        </div>
      ) : bal.state !== "unavailable" ? (
        <p className="m-0 text-body font-semibold">{t["bal.none"]}</p>
      ) : null}
      {canAct && bal.pools.length > 0 ? (
        <div className="flex flex-wrap items-center gap-3">
          <button
            type="button"
            disabled={!bal.can_release || busy || open.length === 0}
            aria-busy={busy}
            aria-describedby="bal-release-hint"
            onClick={() => void release()}
            className="rounded-lg bg-[var(--accent)] px-4 py-2 text-body font-semibold text-[var(--text-on-accent)] disabled:opacity-40"
          >
            {t["bal.release"](families(open))}
          </button>
          <span id="bal-release-hint" className="max-w-xl text-callout text-[var(--text-2)]">
            {t["bal.release.hint"]}
          </span>
        </div>
      ) : null}
      {problem ? (
        <p role="alert" className="m-0 text-body text-[var(--p1)]">
          {t["book.failed"](problem.detail ?? problem.title)}
        </p>
      ) : null}
    </section>
  );
}

/** While a gate is open the bids are the decision and stay in view; afterwards they fold away, so
 * the day-ahead below is what the eye meets. */
function Fold({
  folded,
  summary,
  children,
}: {
  folded: boolean;
  summary: string;
  children: ReactNode;
}) {
  if (!folded) return <>{children}</>;
  return (
    <details className="group">
      <summary className="cursor-pointer text-body font-semibold text-[var(--accent)]">
        {summary}
      </summary>
      <div className="mt-2 flex flex-col gap-3">{children}</div>
    </details>
  );
}

function hasFamily(p: BalancingPoolView, family: string): boolean {
  return p.blocks.some((b) =>
    b.bids.some((x) => (family === "fcr" ? x.product === "fcr" : x.product !== "fcr")),
  );
}
