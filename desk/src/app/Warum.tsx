// Warum? — why one order is there, in one paragraph from the server's facts (011). The words are a
// template over numbers; no model writes them (constitution IX).
import { useEffect, useRef, useState } from "react";
import type { Problem } from "../data/api.ts";
import { api } from "../data/api.ts";
import type { WhyView } from "../data/schema.ts";
import { amount, percent, price } from "../format/number.ts";
import { berlinTime } from "../format/time.ts";
import type { Catalogue } from "../i18n/index.ts";
import { ProblemView } from "./ProblemView.tsx";

type Props = {
  t: Catalogue;
  loc: string;
  day: string;
  model: string;
  risk: string;
  pool: string;
  poolName: string;
  start: string;
  onClose: () => void;
};

/** The paragraph: what the order is, why, where its limit comes from, what binds. */
function story(t: Catalogue, loc: string, w: WhyView): string[] {
  const eur = (v: number) => price(v.toFixed(2), loc);
  const whole = (v: number) => amount(v, loc, "€/MWh", 0);
  const exp = whole(w.expected_price);
  const lo = whole(w.quantiles[0] ?? w.expected_price);
  const hi = whole(w.quantiles[4] ?? w.expected_price);
  const wv = whole(w.water_value);
  const out: string[] = [];
  if (w.order?.side === "sell") {
    const loss = percent(String(1 - w.eta_discharge), loc, 0);
    out.push(
      t["why.sell"](
        amount(Number(w.order.mw), loc, "MW"),
        eur(Number(w.order.limit)),
        exp,
        lo,
        hi,
        wv,
        loss,
      ),
    );
    out.push(t["why.limit.sell"](eur(Number(w.order.limit))));
  } else if (w.order?.side === "buy") {
    const loss = percent(String(1 - w.eta_charge), loc, 0);
    out.push(
      t["why.buy"](
        amount(Number(w.order.mw), loc, "MW"),
        eur(Number(w.order.limit)),
        exp,
        lo,
        hi,
        wv,
        loss,
      ),
    );
    out.push(t["why.limit.buy"](eur(Number(w.order.limit))));
  } else {
    out.push(t["why.idle"](exp, lo, hi, wv));
  }
  out.push(
    t["why.soc"](
      percent(String(w.soc_before_pct / 100), loc, 0),
      percent(String(w.soc_after_pct / 100), loc, 0),
    ),
  );
  for (const b of w.binding) out.push(t[`why.binding.${b}` as "why.binding.power"]);
  return out;
}

export function WhyDialog({ t, loc, day, model, risk, pool, poolName, start, onClose }: Props) {
  const ref = useRef<HTMLDialogElement>(null);
  const [why, setWhy] = useState<WhyView | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);
  useEffect(() => {
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    ref.current?.showModal();
    return () => {
      if (opener?.isConnected) opener.focus();
    };
  }, []);
  useEffect(() => {
    void api.why(day, model, risk, pool, start).then((r) => {
      if (r.ok) setWhy(r.data);
      else setProblem(r.problem);
    });
  }, [day, model, risk, pool, start]);
  const eur = (v: number) => price(v.toFixed(2), loc, "");
  return (
    <dialog
      ref={ref}
      onClose={onClose}
      aria-labelledby="why-title"
      className="m-auto w-[min(40rem,calc(100vw-2rem))] rounded-xl border border-[var(--separator)] bg-[var(--surface-raised)] p-5 text-[var(--text)] shadow-[var(--shadow-popover)] backdrop:bg-black/30"
    >
      <h2 id="why-title" className="m-0 mb-3 text-base font-semibold">
        {t["why.title"](poolName, berlinTime(start, loc))}
      </h2>
      {why ? (
        <div className="flex flex-col gap-3 text-sm">
          <p className="m-0 text-[15px] leading-relaxed">{story(t, loc, why).join(" ")}</p>
          <div>
            <h3 className="m-0 mb-1 text-xs font-semibold tracking-wide text-[var(--text-2)] uppercase">
              {t["why.facts"]}
            </h3>
            <dl className="m-0 grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 tabular-nums">
              <dt className="text-[var(--text-2)]">{t["why.fact.quantiles"]}</dt>
              <dd className="m-0">{why.quantiles.map((q) => eur(q)).join(" · ")} €/MWh</dd>
              <dt className="text-[var(--text-2)]">{t["why.fact.range"]}</dt>
              <dd className="m-0">
                {eur(why.low)} – {eur(why.high)} €/MWh
              </dd>
              <dt className="text-[var(--text-2)]">{t["why.fact.water"]}</dt>
              <dd className="m-0">{eur(why.water_value)} €/MWh</dd>
              <dt className="text-[var(--text-2)]">{t["why.fact.eff"]}</dt>
              <dd className="m-0">
                {percent(String(why.eta_charge), loc, 1)} ·{" "}
                {percent(String(why.eta_discharge), loc, 1)}
              </dd>
              <dt className="text-[var(--text-2)]">{t["why.fact.plan"]}</dt>
              <dd className="m-0">
                {why.model} · {t[`plan.risk.${why.risk}` as "plan.risk.balanced"] ?? why.risk} ·{" "}
                {berlinTime(why.issued_at, loc)}
              </dd>
            </dl>
          </div>
          <div>
            <h3 className="m-0 mb-1 text-xs font-semibold tracking-wide text-[var(--text-2)] uppercase">
              {t["why.rules"]}
            </h3>
            <ul className="m-0 flex list-none flex-col gap-1 p-0">
              {why.rules.map((r) => (
                <li key={r.id}>
                  <code className="text-xs">{r.id}</code> — {r.clause} ·{" "}
                  <a
                    href={r.url}
                    target="_blank"
                    rel="noreferrer noopener"
                    className="text-[var(--accent)] underline"
                  >
                    {r.source}
                  </a>
                </li>
              ))}
            </ul>
          </div>
        </div>
      ) : problem ? (
        <ProblemView problem={problem} />
      ) : (
        <p className="m-0 text-sm text-[var(--text-2)]">{t.loading}</p>
      )}
      <div className="mt-4 flex justify-end">
        <button
          type="button"
          onClick={() => ref.current?.close()}
          className="rounded-lg bg-[var(--fill-strong)] px-3 py-1 text-sm"
        >
          {t["why.close"]}
        </button>
      </div>
    </dialog>
  );
}
