// Warum? — why one order is there, in one paragraph from the server's facts. The words are a
// template over numbers; no model writes them.
import { useEffect, useRef, useState } from "react";
import type { Problem } from "../data/api.ts";
import { api } from "../data/api.ts";
import type { WhatIfView, WhyView } from "../data/schema.ts";
import { amount, euros, percent, price, signedEuros } from "../format/number.ts";
import { berlinTime } from "../format/time.ts";
import type { Catalogue } from "../i18n/index.ts";
import { DeltaStrip } from "./DeltaStrip.tsx";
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
  /** The what-if asked, from the URL (036). */
  whatIf: string | undefined;
  onWhatIf: (change: string | undefined) => void;
  onClose: () => void;
};

/** The paragraph: what the order is, why, where its limit comes from, what binds. */
function story(t: Catalogue, loc: string, w: WhyView): string[] {
  const eur = (v: number) => price(v.toFixed(2), loc);
  const whole = (v: number) => amount(v, loc, "€/MWh", 0);
  const exp = whole(w.expected_price);
  const lo = whole(w.quantiles[0] ?? w.expected_price);
  const hi = whole(w.quantiles[8] ?? w.expected_price);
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

/** A net position (sell positive) as a side and an amount. */
function side(mw: number): "sell" | "buy" | "idle" {
  return Math.abs(mw) < 0.005 ? "idle" : mw > 0 ? "sell" : "buy";
}

/** A net position in words: `sell 4 MW`. */
function position(t: Catalogue, loc: string, mw: number): string {
  const s = side(mw);
  const v = amount(Math.abs(mw), loc, "MW", 2);
  return s === "idle" ? t["whatif.idle"] : s === "sell" ? t["whatif.sell"](v) : t["whatif.buy"](v);
}

/** What the variant does instead of the plan, without repeating the verb. */
function move(t: Catalogue, loc: string, variant: number, plan: number): string {
  const v = amount(Math.abs(variant), loc, "MW", 2);
  const p = amount(Math.abs(plan), loc, "MW", 2);
  const [sv, sp] = [side(variant), side(plan)];
  if (sv === sp && sv === "sell") return t["whatif.sell.instead"](v, p);
  if (sv === sp && sv === "buy") return t["whatif.buy.instead"](v, p);
  const not =
    sp === "idle"
      ? t["whatif.not.idle"]
      : sp === "sell"
        ? t["whatif.not.sell"](p)
        : t["whatif.not.buy"](p);
  return t["whatif.instead"](position(t, loc, variant), not);
}

/** The contrastive sentence (EXPERIENCE §6): the asked unit, then the day in euros. */
export function verdict(t: Catalogue, loc: string, w: WhatIfView): string {
  const label = t[`whatif.change.${w.change}` as "whatif.change.no-reserve"] ?? w.change;
  const eur = signedEuros(w.variant.expected - w.plan.expected, loc);
  const at = berlinTime(w.at.start, loc);
  const differs = w.units.some((u) => Math.abs(u.variant_mw - u.plan_mw) > 0.005);
  if (!differs) return t["whatif.nothing"](label);
  if (Math.abs(w.at.variant_mw - w.at.plan_mw) > 0.005)
    return t["whatif.changed"](label, at, move(t, loc, w.at.variant_mw, w.at.plan_mw), eur);
  return t["whatif.same"](label, at, position(t, loc, w.at.plan_mw), eur);
}

type WhatIfProps = Omit<Props, "poolName" | "onClose"> & { offered: string[] };

/** *Was wäre wenn …* (036): buttons from the drivers, the answer as a sentence, two figures and
 * a delta strip. The server computes; the desk only shows. */
function WhatIf({ t, loc, day, model, risk, pool, start, whatIf, onWhatIf, offered }: WhatIfProps) {
  const [answer, setAnswer] = useState<WhatIfView | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);
  useEffect(() => {
    setAnswer(null);
    setProblem(null);
    if (!whatIf) return;
    let live = true;
    void api.whatIf(day, model, risk, pool, start, whatIf).then((r) => {
      if (!live) return;
      if (r.ok) setAnswer(r.data);
      else setProblem(r.problem);
    });
    return () => {
      live = false;
    };
  }, [day, model, risk, pool, start, whatIf]);
  if (offered.length === 0) return null;
  const delta = (a: number, b: number) => `${signedEuros(b - a, loc)}`;
  return (
    <section aria-labelledby="whatif-title" className="flex flex-col gap-2">
      <h3
        id="whatif-title"
        className="m-0 text-xs font-semibold tracking-wide text-[var(--text-2)] uppercase"
      >
        {t["whatif.title"]}
      </h3>
      <div className="flex flex-wrap gap-2">
        {offered.map((c) => (
          <button
            key={c}
            type="button"
            aria-pressed={whatIf === c}
            onClick={() => onWhatIf(whatIf === c ? undefined : c)}
            className="rounded-full border border-[var(--separator)] px-3 py-0.5 text-sm aria-pressed:border-[var(--accent)] aria-pressed:bg-[var(--fill-strong)]"
          >
            {t[`whatif.change.${c}` as "whatif.change.no-reserve"] ?? c}
          </button>
        ))}
      </div>
      <p className="m-0 text-xs text-[var(--text-2)]">{t["whatif.hint"]}</p>
      <div role="status" aria-live="polite" className="flex flex-col gap-2">
        {!whatIf ? null : answer ? (
          <>
            <p className="m-0 text-[15px] leading-relaxed">{verdict(t, loc, answer)}</p>
            <dl className="m-0 grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 tabular-nums">
              <dt className="text-[var(--text-2)]">{t["whatif.expected"]}</dt>
              <dd className="m-0">
                {euros(answer.plan.expected, loc)} → {euros(answer.variant.expected, loc)} (
                {delta(answer.plan.expected, answer.variant.expected)})
              </dd>
              <dt className="text-[var(--text-2)]">{t["whatif.cvar"]}</dt>
              <dd className="m-0">
                {euros(answer.plan.cvar10, loc)} → {euros(answer.variant.cvar10, loc)} (
                {delta(answer.plan.cvar10, answer.variant.cvar10)})
              </dd>
            </dl>
            <DeltaStrip t={t} loc={loc} units={answer.units} at={answer.at.start} />
          </>
        ) : problem ? (
          <ProblemView problem={problem} />
        ) : (
          <p className="m-0 text-sm text-[var(--text-2)]">{t["whatif.calculating"]}</p>
        )}
      </div>
    </section>
  );
}

export function WhyDialog({
  t,
  loc,
  day,
  model,
  risk,
  pool,
  poolName,
  start,
  whatIf,
  onWhatIf,
  onClose,
}: Props) {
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
          <WhatIf
            t={t}
            loc={loc}
            day={day}
            model={model}
            risk={risk}
            pool={pool}
            start={start}
            whatIf={whatIf}
            onWhatIf={onWhatIf}
            offered={why.what_ifs}
          />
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
