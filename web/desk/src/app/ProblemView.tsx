// A problem document rendered as text — title (translated by code), detail and its documentation
// page (desk-shell/SR-001: no HTML).
import type { Problem } from "../data/api.ts";
import { type Catalogue, useT } from "../i18n/index.ts";

/** The translated title of a problem code, falling back to the daemon's own title. */
export function problemTitle(t: Catalogue, p: Problem): string {
  const known = (t as unknown as Record<string, unknown>)[`problem.${p.code}`];
  return typeof known === "string" ? known : p.title;
}

export function ProblemView({ problem }: { problem: Problem }) {
  const t = useT();
  return (
    <div role="status" className="flex flex-col gap-1">
      <p className="m-0 font-semibold">{problemTitle(t, problem)}</p>
      {problem.detail ? <p className="m-0 text-[var(--text-2)]">{problem.detail}</p> : null}
      <p className="m-0 flex gap-3 text-callout text-[var(--text-2)]">
        {problem.type ? (
          <a href={problem.type} className="text-[var(--accent)]" rel="noreferrer">
            {t["problem.docs"]}
          </a>
        ) : null}
        {problem.request_id ? <span>{t["problem.request"](problem.request_id)}</span> : null}
      </p>
    </div>
  );
}
