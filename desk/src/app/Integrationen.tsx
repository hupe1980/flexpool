// Integrationen: every connection to devices — is it the asset or the link? State with its "since",
// the age of the last value, counters and the last messages in plain language. Calm when all is
// connected; a connection that is down leads the list.
import { api } from "../data/api.ts";
import type { Live } from "../data/poll.ts";
import type { ConnectionsView, ConnectionView, DeliveriesView } from "../data/schema.ts";
import { berlinDateTime } from "../format/time.ts";
import { type Catalogue, type Lang, locale, useT } from "../i18n/index.ts";
import { ProblemView } from "./ProblemView.tsx";
import { ageSecs } from "./parts.tsx";

type Props = {
  lang: Lang;
  connections: Live<ConnectionsView>;
  deliveries: Live<DeliveriesView>;
  onResent: () => void;
};

const ORDER: Record<string, number> = { down: 0, connecting: 1, connected: 2 };

export function Integrationen({ lang, connections, deliveries, onResent }: Props) {
  const t = useT();
  const loc = locale(lang);
  const d = connections.data;
  const list = [...(d?.connections ?? [])].sort(
    (a, b) => (ORDER[a.state] ?? 3) - (ORDER[b.state] ?? 3) || a.id.localeCompare(b.id),
  );
  const sandbox = list.some((c) => c.protocol === "simulator");
  return (
    <div className="mx-auto flex max-w-5xl flex-col gap-4 p-4 sm:p-6">
      <h1 className="m-0 text-2xl font-semibold tracking-tight">{t["int.heading"]}</h1>
      {connections.problem && !d ? <ProblemView problem={connections.problem} /> : null}
      {d && list.length === 0 ? <Hint t={t} text={t["int.none"]} /> : null}
      {sandbox ? <Hint t={t} text={t["int.sandbox"]} /> : null}
      <ul className="m-0 flex list-none flex-col gap-3 p-0">
        {list.map((c) => (
          <li key={c.id}>
            <Connection t={t} loc={loc} c={c} />
          </li>
        ))}
      </ul>
      <Outgoing t={t} loc={loc} d={deliveries.data} onResent={onResent} />
    </div>
  );
}

/** Pages leaving for webhooks: each delivery with its status, and "send again". */
function Outgoing({
  t,
  loc,
  d,
  onResent,
}: {
  t: Catalogue;
  loc: string;
  d: DeliveriesView | undefined;
  onResent: () => void;
}) {
  if (!d) return null;
  const word = (s: string) => {
    const v = (t as unknown as Record<string, unknown>)[`delivery.${s}`];
    return typeof v === "string" ? v : s;
  };
  return (
    <section aria-labelledby="out-h" className="flex flex-col gap-2">
      <h2 id="out-h" className="m-0 text-lg font-semibold">
        {t["int.out"]}
      </h2>
      {d.webhooks.length === 0 ? (
        <p className="m-0 max-w-3xl text-[var(--text-2)]">{t["int.out.none"]}</p>
      ) : (
        <ul className="m-0 flex list-none flex-col gap-1 p-0 font-mono text-xs">
          {d.webhooks.map((w) => (
            <li key={w}>{w}</li>
          ))}
        </ul>
      )}
      {d.sandbox ? (
        <p className="m-0 text-sm text-[var(--text-2)]">{t["int.out.sandbox"]}</p>
      ) : null}
      {d.webhooks.length > 0 && d.deliveries.length === 0 ? (
        <p className="m-0 text-sm text-[var(--text-2)]">{t["int.out.empty"]}</p>
      ) : null}
      <ul className="m-0 flex list-none flex-col gap-1 p-0 text-sm">
        {d.deliveries.map((x) => (
          <li key={x.id} className="flex flex-wrap items-center gap-x-3 gap-y-1">
            <span
              className={`font-medium ${x.status === "failed" || x.status === "dropped" ? "text-[var(--p1)]" : x.status === "delivered" ? "text-[var(--done)]" : ""}`}
            >
              {word(x.status)}
            </span>
            <span className="font-mono text-xs">{x.alarm}</span>
            <span className="text-[var(--text-2)]">{x.event_type.split(".").pop()}</span>
            <span className="text-[var(--text-2)]">{t["int.out.attempts"](x.attempts)}</span>
            <span className="text-[var(--text-2)]">
              {berlinDateTime(new Date(x.created_at * 1000).toISOString(), loc)}
            </span>
            {x.last_error ? <span className="text-[var(--text-2)]">{x.last_error}</span> : null}
            {x.status === "failed" || x.status === "delivered" || x.status === "dropped" ? (
              <button
                type="button"
                onClick={() => void api.resend(x.id).then(onResent)}
                className="text-[var(--accent)]"
              >
                {t["int.out.resend"]}
              </button>
            ) : null}
          </li>
        ))}
      </ul>
    </section>
  );
}

function Hint({ t, text }: { t: Catalogue; text: string }) {
  return (
    <p className="m-0 max-w-3xl text-[var(--text-2)]">
      {text}{" "}
      <a
        className="text-[var(--accent)] underline underline-offset-2"
        href="https://hupe1980.github.io/flexpool/telemetry/"
        rel="noreferrer"
      >
        {t["int.docs"]}
      </a>
    </p>
  );
}

function Connection({ t, loc, c }: { t: Catalogue; loc: string; c: ConnectionView }) {
  const protocol = (t as unknown as Record<string, unknown>)[`int.protocol.${c.protocol}`];
  const state = (t as unknown as Record<string, unknown>)[`int.state.${c.state}`];
  const look =
    c.state === "connected"
      ? ["●", "text-[var(--done)]"]
      : c.state === "down"
        ? ["⚠", "text-[var(--p1)]"]
        : ["◌", "text-[var(--text-2)]"];
  return (
    <section
      aria-label={c.id}
      className={`flex flex-col gap-3 rounded-xl border bg-[var(--surface)] p-4 ${c.state === "down" ? "border-[var(--p1)]" : "border-[var(--separator)]"}`}
    >
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <div>
          <h2 className="m-0 text-base font-semibold">{c.id}</h2>
          <p className="m-0 text-sm text-[var(--text-2)]">
            {typeof protocol === "string" ? protocol : c.protocol} ·{" "}
            <span className="font-mono text-xs">{c.address}</span>
          </p>
        </div>
        <p className={`m-0 flex items-center gap-1.5 text-sm font-medium ${look[1]}`}>
          <span aria-hidden>{look[0]}</span>
          {typeof state === "string" ? state : c.state}
          <span className="font-normal text-[var(--text-2)]">
            {t["int.since"](berlinDateTime(c.since, loc))}
          </span>
        </p>
      </div>
      <p className="m-0 flex flex-wrap gap-x-4 gap-y-1 text-sm text-[var(--text-2)]">
        <span>
          {c.last_message_age_secs != null
            ? t["int.last"](ageSecs(t, c.last_message_age_secs))
            : t["int.last.none"]}
        </span>
        {c.protocol !== "simulator" ? (
          <>
            <span>{t["int.assets"](c.assets.length)}</span>
            <span>{t["int.values"](c.values)}</span>
            {c.undeclared > 0 ? <span>{t["int.undeclared"](c.undeclared)}</span> : null}
            <span>{t["int.attempts"](c.attempts)}</span>
          </>
        ) : null}
      </p>
      <details open={c.state === "down" || c.protocol === "simulator"}>
        <summary className="cursor-pointer text-sm">{t["int.errors"]}</summary>
        {c.errors.length === 0 ? (
          <p className="m-0 mt-2 text-sm text-[var(--text-2)]">{t["int.errors.none"]}</p>
        ) : (
          <ol className="m-0 mt-2 flex list-none flex-col gap-1 p-0 text-sm">
            {c.errors.map((e) => (
              <li key={e.seq} className="flex flex-wrap gap-x-3">
                <time dateTime={e.at} className="text-[var(--text-2)] tabular-nums">
                  {berlinDateTime(e.at, loc)}
                </time>
                <span>{e.message}</span>
              </li>
            ))}
          </ol>
        )}
      </details>
    </section>
  );
}
