// Outgoing deliveries, one line each: where it stands, what it was, to whom, how often tried, and
// why it failed. Shared by Integrationen (alarm pages) and Flexibilität (what the market sent).
// The daemon decides what may be resent; the desk only offers the button and shows the answer.
import { useState } from "react";
import type { Problem, Result } from "../data/api.ts";
import type { Delivery } from "../data/schema.ts";
import { berlinDateTime } from "../format/time.ts";
import type { Catalogue } from "../i18n/index.ts";

type Props = {
  t: Catalogue;
  loc: string;
  deliveries: Delivery[];
  /** What the line names: the alarm, or the kind of market event. */
  label: (d: Delivery) => string;
  canResend: (d: Delivery) => boolean;
  resend: (id: number) => Promise<Result<Delivery>>;
  onResent: () => void;
};

export function statusWord(t: Catalogue, status: string): string {
  const v = (t as unknown as Record<string, unknown>)[`delivery.${status}`];
  return typeof v === "string" ? v : status;
}

/** Whom the receiver takes events for (028): a grid operator's market, erasure or paging. */
export function audience(t: Catalogue, d: Delivery): string | null {
  if (d.audience === "market" && d.operator) return t["delivery.for.market"](d.operator);
  if (d.audience === "erasure") return t["delivery.for.erasure"];
  if (d.audience === "alarms") return t["delivery.for.alarms"];
  return null;
}

const TONE: Record<string, string> = {
  failed: "text-[var(--p1)]",
  dropped: "text-[var(--p1)]",
  delivered: "text-[var(--done)]",
};

export function DeliveryList({ t, loc, deliveries, label, canResend, resend, onResent }: Props) {
  const [problem, setProblem] = useState<{
    id: number;
    problem: Problem;
  } | null>(null);
  const [busy, setBusy] = useState<number | null>(null);
  const again = async (id: number) => {
    setBusy(id);
    const r = await resend(id);
    setBusy(null);
    if (r.ok) {
      setProblem(null);
      onResent();
    } else setProblem({ id, problem: r.problem });
  };
  return (
    <ul className="m-0 flex list-none flex-col gap-1 p-0 text-sm">
      {deliveries.map((x) => (
        <li key={x.id} className="flex flex-col gap-0.5">
          <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
            <span className={`font-medium ${TONE[x.status] ?? ""}`}>{statusWord(t, x.status)}</span>
            <span>{label(x)}</span>
            {audience(t, x) ? (
              <span className="text-[var(--text-2)]">→ {audience(t, x)}</span>
            ) : null}
            <span className="font-mono text-xs text-[var(--text-2)]">{x.url}</span>
            {x.attempts > 0 ? (
              <span className="text-[var(--text-2)]">{t["int.out.attempts"](x.attempts)}</span>
            ) : null}
            <span className="text-[var(--text-2)]">
              {berlinDateTime(new Date(x.created_at * 1000).toISOString(), loc)}
            </span>
            {x.status === "pending" && x.next_at ? (
              <span className="text-[var(--text-2)]">
                {t["int.out.next"](berlinDateTime(new Date(x.next_at * 1000).toISOString(), loc))}
              </span>
            ) : null}
            {canResend(x) ? (
              <button
                type="button"
                disabled={busy === x.id}
                onClick={() => void again(x.id)}
                className="text-[var(--accent)] disabled:opacity-50"
              >
                {t["int.out.resend"]}
              </button>
            ) : null}
          </div>
          {x.last_error && x.status !== "delivered" ? (
            <span className="text-[var(--text-2)]">{x.last_error}</span>
          ) : null}
          {problem?.id === x.id ? (
            <span role="alert" className="text-[var(--p1)]">
              {problem.problem.detail ?? problem.problem.title}
            </span>
          ) : null}
        </li>
      ))}
    </ul>
  );
}
