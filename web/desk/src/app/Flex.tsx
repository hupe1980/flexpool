// Flexibilität: the local flexibility market, aggregator side. One card per grid operator request,
// read as a conversation — request, draft, sent, order, settlement. Every number is the daemon's;
// the desk shows it and sends the operator's decision, never one of its own.
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { Problem } from "../data/api.ts";
import { api } from "../data/api.ts";
import { usePoll } from "../data/poll.ts";
import type {
  Delivery,
  ErasureView,
  FlexOfferView,
  FlexOrderView,
  FlexRequestView,
  FlexSettlementView,
  Verdict,
} from "../data/schema.ts";
import type { IconName } from "../design/Icon.tsx";
import { amount, euros } from "../format/number.ts";
import { berlinDateTime, berlinTime, ispStart } from "../format/time.ts";
import type { Catalogue } from "../i18n/index.ts";
import { type Lang, locale, useT } from "../i18n/index.ts";
import { DeliveryList } from "./Deliveries.tsx";
import { ProblemView } from "./ProblemView.tsx";
import { Mark } from "./Status.tsx";

type Props = { lang: Lang; clockNow: string | undefined };

/** The parts of the `flex-*@1` documents the view reads. */
type Band = {
  start: number;
  duration: number;
  disposition: string;
  min_power: number;
  max_power: number;
};
type Span = { start: number; duration: number; power: number };
type RequestDoc = { isps: Band[] };
type OfferDoc = {
  market: { recipient: string };
  options: {
    option_reference: string;
    isps: Span[];
    price: { value: string };
  }[];
};

const SHARES = 64;

/** Per ISP: the requested band (W) and the offered deviation (W), over the requested ISPs. */
function perIsp(req: RequestDoc, offer: OfferDoc | undefined) {
  const offered = new Map<number, number>();
  for (const s of offer?.options[0]?.isps ?? [])
    for (let n = s.start; n < s.start + s.duration; n++) offered.set(n, s.power);
  const rows: { isp: number; min: number; max: number; offered: number }[] = [];
  for (const b of req.isps.filter((b) => b.disposition === "requested"))
    for (let n = b.start; n < b.start + b.duration; n++)
      rows.push({
        isp: n,
        min: b.min_power,
        max: b.max_power,
        offered: offered.get(n) ?? 0,
      });
  return rows;
}

function mw(watts: number, loc: string): string {
  return amount(watts / 1_000_000, loc, "MW", 2);
}

export function Flex({ lang, clockNow }: Props) {
  const t = useT();
  const loc = locale(lang);
  const fetchAll = useCallback(async () => {
    const [requests, offers, orders, settlements, erasures, deliveries] = await Promise.all([
      api.flexRequests(),
      api.flexOffers(),
      api.flexOrders(),
      api.flexSettlements(),
      api.erasures(),
      api.flexDeliveries(),
    ]);
    if (!requests.ok) return requests;
    return {
      ok: true as const,
      data: {
        requests: requests.data,
        offers: offers.ok ? offers.data : [],
        orders: orders.ok ? orders.data : [],
        settlements: settlements.ok ? settlements.data : [],
        erasures: erasures.ok ? erasures.data : [],
        deliveries: deliveries.ok ? deliveries.data : [],
      },
    };
  }, []);
  const market = usePoll(fetchAll, 5_000, true);
  const refresh = market.refresh;
  useEffect(() => {
    if (clockNow !== undefined) void refresh();
  }, [clockNow, refresh]);
  const [sending, setSending] = useState<{
    req: FlexRequestView;
    offer: FlexOfferView;
  } | null>(null);

  const m = market.data;
  const requests = useMemo(
    () =>
      [...(m?.requests ?? [])].sort(
        (a, b) =>
          Number(a.status === "superseded") - Number(b.status === "superseded") ||
          b.received_at.localeCompare(a.received_at),
      ),
    [m?.requests],
  );
  const pending = (m?.erasures ?? []).filter((e) => e.status === "action-required");
  const failed = (m?.deliveries ?? []).filter((d) => d.status === "failed").length;

  return (
    <div className="mx-auto flex max-w-5xl flex-col gap-4 p-4 sm:p-6">
      <div>
        <div className="flex flex-wrap items-baseline gap-x-3">
          <h1 tabIndex={-1} className="m-0 text-large-title font-semibold">
            {t["flex.heading"]}
          </h1>
          {failed > 0 ? (
            <a href="#flex-out-h" className="text-body font-semibold text-[var(--p1)]">
              {t["flex.out.failed"](failed)}
            </a>
          ) : null}
        </div>
        <p className="m-0 mt-1 text-body text-[var(--text-2)]">{t["flex.lede"]}</p>
      </div>
      {market.problem && !m ? <ProblemView problem={market.problem} /> : null}
      {pending.length > 0 ? <Erasures t={t} pending={pending} /> : null}
      {m && requests.length === 0 ? <Empty t={t} /> : null}
      {requests.map((r) => (
        <RequestCard
          key={r.message_id}
          t={t}
          loc={loc}
          req={r}
          offer={m?.offers.find((o) => o.message_id === r.offer)}
          orders={m?.orders ?? []}
          settlements={m?.settlements ?? []}
          onSend={(offer) => setSending({ req: r, offer })}
        />
      ))}
      {m && m.deliveries.length > 0 ? (
        <Outbox t={t} loc={loc} deliveries={m.deliveries} onResent={() => void refresh()} />
      ) : null}
      {sending ? (
        <SendDialog
          t={t}
          loc={loc}
          req={sending.req}
          offer={sending.offer}
          onClose={() => setSending(null)}
          onSent={() => {
            setSending(null);
            void refresh();
          }}
        />
      ) : null}
    </div>
  );
}

function Empty({ t }: { t: Catalogue }) {
  return (
    <section className="flex flex-col gap-2 rounded-xl border border-dashed border-[var(--separator)] p-5">
      <h2 className="m-0 text-title2 font-semibold">{t["flex.empty.title"]}</h2>
      <p className="m-0 text-body text-[var(--text-2)]">{t["flex.empty.dso"]}</p>
      <p className="m-0 text-body text-[var(--text-2)]">{t["flex.empty.sandbox"]}</p>
      <pre className="m-0 overflow-x-auto rounded-md bg-[var(--fill)] p-3 text-callout">
        {`[dso]\ncongestion_point = "ea1.2026-11.netz-nord.example:cp-hh-nord"\nrequest_at       = "2025-10-01T16:00:00+02:00"\nisps             = [69, 76]\nmin_kw           = -600\nmax_kw           = -200`}
      </pre>
    </section>
  );
}

function Erasures({ t, pending }: { t: Catalogue; pending: ErasureView[] }) {
  return (
    <section
      aria-labelledby="erasures"
      className="flex flex-col gap-2 rounded-xl border border-[var(--p2)] bg-[var(--p2-fill)] p-4"
    >
      <h2 id="erasures" className="m-0 text-title3 font-semibold">
        {t["flex.erasure.title"](pending.length)}
      </h2>
      <p className="m-0 text-body">{t["flex.erasure.hint"]}</p>
      <ul className="m-0 flex flex-col gap-1 pl-5 text-body">
        {pending.flatMap((e) =>
          e.actions.map((a) => (
            <li key={`${e.erasure}-${a.asset}`}>
              {t["flex.erasure.remove"](a.asset)}{" "}
              <span className="text-[var(--text-2)]">
                · {e.source}
                {e.confirmation?.expected_by
                  ? ` · ${t["flex.erasure.due"](e.confirmation.expected_by)}`
                  : ""}
              </span>
            </li>
          )),
        )}
      </ul>
    </section>
  );
}

type Step = { label: string; state: "done" | "now" | "todo" | "bad" | "warn" };

function Steps({ steps }: { steps: Step[] }) {
  const mark: Record<Step["state"], IconName | null> = {
    done: "check",
    now: "chevron",
    todo: null,
    bad: "close",
    warn: "warn",
  };
  const tone = {
    done: "text-[var(--done)]",
    now: "text-[var(--accent)] font-semibold",
    todo: "text-[var(--text-2)]",
    bad: "text-[var(--p1)] font-semibold",
    warn: "text-[var(--p2)] font-semibold",
  } as const;
  return (
    <ol className="m-0 flex list-none flex-wrap items-center gap-x-1 gap-y-1 p-0 text-body">
      {steps.map((s, i) => {
        const icon = mark[s.state];
        return (
          <li key={s.label} className={`flex items-center gap-1 ${tone[s.state]}`}>
            {i > 0 ? (
              <span aria-hidden className="px-1 text-[var(--text-2)]">
                →
              </span>
            ) : null}
            {icon ? <Mark icon={icon} /> : null}
            {s.label}
          </li>
        );
      })}
    </ol>
  );
}

function RequestCard({
  t,
  loc,
  req,
  offer,
  orders,
  settlements,
  onSend,
}: {
  t: Catalogue;
  loc: string;
  req: FlexRequestView;
  offer: FlexOfferView | undefined;
  orders: FlexOrderView[];
  settlements: FlexSettlementView[];
  onSend: (offer: FlexOfferView) => void;
}) {
  const doc = req.document as unknown as RequestDoc;
  const odoc = offer?.document as unknown as OfferDoc | undefined;
  const order = offer ? orders.find((o) => o.flex_offer === offer.message_id) : undefined;
  const settlement = order
    ? settlements.find((s) => s.client_reference === order.client_reference)
    : undefined;
  const rows = perIsp(doc, odoc);
  const first = rows[0]?.isp ?? 1;
  const last = rows.at(-1)?.isp ?? first;
  const window = `${berlinTime(ispStart(req.date, first), loc)}–${berlinTime(ispStart(req.date, last + 1), loc)}`;
  const verdict = settlement?.verdict;
  const disputedIsp = verdict?.verdict === "disputed" ? (verdict.isp ?? undefined) : undefined;
  const status =
    offer?.status === "sent"
      ? t["flex.status.answered"]
      : {
          open: t["flex.status.open"],
          expired: t["flex.status.expired"],
          superseded: t["flex.status.superseded"],
        }[req.status];
  const draftOpen = offer?.status === "draft" && req.status === "open";

  const steps: Step[] = [
    { label: t["flex.step.request"], state: "done" },
    {
      label: t["flex.step.offer"],
      state: offer
        ? offer.status === "withdrawn"
          ? "warn"
          : "done"
        : req.no_offer
          ? "bad"
          : "todo",
    },
    {
      label: t["flex.step.sent"],
      state: offer?.status === "sent" ? "done" : draftOpen ? "now" : "todo",
    },
    { label: t["flex.step.order"], state: order ? "done" : "todo" },
    {
      label: t["flex.step.settlement"],
      state: !verdict
        ? "todo"
        : verdict.verdict === "agreed"
          ? "done"
          : verdict.verdict === "disputed"
            ? "bad"
            : "warn",
    },
  ];

  return (
    <section
      aria-labelledby={`req-${req.message_id}`}
      className={`flex flex-col gap-3 rounded-xl border border-[var(--separator)] bg-[var(--surface)] p-4 ${req.status === "superseded" ? "opacity-60" : ""}`}
    >
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <h2 id={`req-${req.message_id}`} className="m-0 text-title2 font-semibold">
          {t["flex.request.title"](req.date, window)}
        </h2>
        <span className="rounded-md bg-[var(--fill)] px-2 py-0.5 text-callout">{status}</span>
      </div>
      <p className="m-0 flex flex-wrap gap-x-3 text-body text-[var(--text-2)]">
        <span>{t["flex.request.from"](req.sender)}</span>
        <span className="font-mono text-callout">{req.congestion_point}</span>
        <span>{t["flex.request.revision"](req.revision)}</span>
        <span>{t["flex.request.expires"](berlinDateTime(req.expiration, loc))}</span>
      </p>
      <Steps steps={steps} />

      {!offer && req.no_offer ? (
        <p className="m-0 rounded-md bg-[var(--fill)] p-3 text-body">
          {t["flex.nooffer"](req.no_offer)}
        </p>
      ) : null}

      {offer && odoc ? (
        <div className="flex flex-col gap-3">
          <dl className="m-0 grid grid-cols-2 gap-3 sm:grid-cols-4">
            <Figure
              label={t["flex.offer.power"]}
              value={mw(Math.abs(odoc.options[0]?.isps[0]?.power ?? 0), loc)}
              note={
                (odoc.options[0]?.isps[0]?.power ?? 0) < 0
                  ? t["flex.direction.down"]
                  : t["flex.direction.up"]
              }
            />
            <Figure label={t["flex.offer.window"]} value={window} />
            <Figure
              label={t["flex.offer.price"]}
              value={euros(Number(odoc.options[0]?.price.value ?? 0), loc)}
            />
            <Figure
              label={t["flex.offer.share"]}
              value={`${Math.round((offer.share / SHARES) * 100)} %`}
              note={offer.share < SHARES ? t["flex.offer.share.why"] : t["flex.offer.share.all"]}
            />
          </dl>
          <BandChart t={t} loc={loc} date={req.date} rows={rows} disputed={disputedIsp} />
          <p className="m-0 text-body text-[var(--text-2)]">
            {t["flex.offer.split"](offer.split.length)}
          </p>
          {offer.status === "sent" ? (
            <p className="m-0 text-body">
              {t["flex.offer.sent"](
                offer.sent_by ?? "",
                offer.sent_at ? berlinDateTime(offer.sent_at, loc) : "",
              )}
              {offer.prognosis ? (
                <span className="text-[var(--text-2)]">
                  {" "}
                  {t["flex.offer.prognosis"](offer.prognosis.revision)}
                </span>
              ) : null}
            </p>
          ) : offer.status === "withdrawn" ? (
            <p className="m-0 text-body text-[var(--text-2)]">{t["flex.offer.withdrawn"]}</p>
          ) : draftOpen && !offer.market_configured ? (
            <p role="note" className="m-0 rounded-lg bg-[var(--p2-fill)] px-3 py-2 text-body">
              {t["flex.send.nomarket"](offer.recipient)}
            </p>
          ) : draftOpen ? (
            <div>
              <button
                type="button"
                onClick={() => onSend(offer)}
                className="rounded-lg bg-[var(--accent)] px-3 py-1.5 text-body font-semibold text-[var(--text-on-accent)]"
              >
                {t["flex.send"]}
              </button>
            </div>
          ) : (
            <p className="m-0 text-body text-[var(--text-2)]">{t["flex.offer.unsendable"]}</p>
          )}
        </div>
      ) : null}

      {order ? (
        <p className="m-0 text-body">
          {t["flex.order"](
            order.client_reference,
            order.activation_factor,
            berlinDateTime(order.received_at, loc),
          )}
        </p>
      ) : null}
      {verdict ? <VerdictView t={t} loc={loc} date={req.date} verdict={verdict} /> : null}
    </section>
  );
}

function Figure({ label, value, note }: { label: string; value: string; note?: string }) {
  return (
    <div className="flex flex-col">
      <dt className="text-callout text-[var(--text-2)]">{label}</dt>
      <dd className="m-0 text-title1 font-semibold tabular-nums">{value}</dd>
      {note ? <dd className="m-0 text-callout text-[var(--text-2)]">{note}</dd> : null}
    </div>
  );
}

function VerdictView({
  t,
  loc,
  date,
  verdict,
}: {
  t: Catalogue;
  loc: string;
  date: string;
  verdict: Verdict;
}) {
  if (verdict.verdict === "agreed")
    return (
      <p className="m-0 rounded-md bg-[var(--done-fill)] p-3 text-body text-[var(--done)]">
        <Mark tone="done" />
        <strong>{t["flex.verdict.agreed"]}</strong>{" "}
        <span className="font-mono text-callout">{verdict.digest.slice(0, 19)}…</span>
      </p>
    );
  if (verdict.verdict === "disputed")
    return (
      <div
        role="alert"
        className="m-0 rounded-md bg-[var(--p1-fill)] p-3 text-body text-[var(--p1)]"
      >
        <Mark tone="critical" />
        <strong>
          {verdict.isp
            ? t["flex.verdict.disputed.at"](
                verdict.isp,
                berlinTime(ispStart(date, verdict.isp), loc),
                verdict.field,
              )
            : t["flex.verdict.disputed"](verdict.field)}
        </strong>
        <p className="m-0 mt-1 text-[var(--text)]">{verdict.detail}</p>
      </div>
    );
  return (
    <p className="m-0 rounded-md bg-[var(--p2-fill)] p-3 text-body">
      <strong className="text-[var(--p2)]">{t["flex.verdict.held"]}</strong> {verdict.reason}
    </p>
  );
}

/** The requested band (shaded) and the offered deviation (line) per ISP, in MW. */
function BandChart({
  t,
  loc,
  date,
  rows,
  disputed,
}: {
  t: Catalogue;
  loc: string;
  date: string;
  rows: { isp: number; min: number; max: number; offered: number }[];
  disputed: number | undefined;
}) {
  if (rows.length === 0) return null;
  const W = 640;
  const H = 140;
  const pad = { l: 52, r: 8, t: 8, b: 22 };
  const values = rows.flatMap((r) => [r.min, r.max, r.offered, 0]);
  const lo = Math.min(...values);
  const hi = Math.max(...values);
  const span = hi - lo || 1;
  const x = (i: number) => pad.l + (i * (W - pad.l - pad.r)) / rows.length;
  const y = (w: number) => pad.t + ((hi - w) * (H - pad.t - pad.b)) / span;
  const step = (W - pad.l - pad.r) / rows.length;
  const every = Math.max(1, Math.ceil(rows.length / 8));
  return (
    <figure className="m-0">
      <svg
        viewBox={`0 0 ${W} ${H}`}
        className="h-auto w-full"
        role="img"
        aria-label={t["flex.chart.label"](mw(rows[0]?.offered ?? 0, loc))}
      >
        <line x1={pad.l} x2={W - pad.r} y1={y(0)} y2={y(0)} stroke="var(--separator)" />
        {[hi, lo].map((v) => (
          <text
            key={v}
            x={pad.l - 6}
            y={y(v) + 4}
            textAnchor="end"
            className="text-caption"
            fill="var(--text-2)"
          >
            {(v / 1_000_000).toLocaleString(loc, { maximumFractionDigits: 2 })}
          </text>
        ))}
        {rows.map((r, i) => (
          <g key={r.isp}>
            <rect
              x={x(i) + 1}
              width={step - 2}
              y={y(r.max)}
              height={Math.max(1, y(r.min) - y(r.max))}
              fill={r.isp === disputed ? "var(--p1-fill)" : "var(--fill-strong)"}
              stroke={r.isp === disputed ? "var(--p1)" : "none"}
            />
            {i % every === 0 ? (
              <text
                x={x(i) + step / 2}
                y={H - 6}
                textAnchor="middle"
                className="text-caption"
                fill="var(--text-2)"
              >
                {berlinTime(ispStart(date, r.isp), loc)}
              </text>
            ) : null}
          </g>
        ))}
        <polyline
          fill="none"
          stroke="var(--accent)"
          strokeWidth="2.5"
          points={rows
            .flatMap((r, i) => [`${x(i)},${y(r.offered)}`, `${x(i + 1)},${y(r.offered)}`])
            .join(" ")}
        />
      </svg>
      <figcaption className="flex flex-wrap gap-x-4 text-callout text-[var(--text-2)]">
        <span>
          <span
            aria-hidden
            className="mr-1 inline-block h-2.5 w-3 bg-[var(--fill-strong)] align-middle"
          />
          {t["flex.chart.band"]}
        </span>
        <span>
          <span
            aria-hidden
            className="mr-1 inline-block h-0.5 w-3 bg-[var(--accent)] align-middle"
          />
          {t["flex.chart.offer"]}
        </span>
      </figcaption>
      <details className="mt-1 text-body">
        <summary className="cursor-pointer text-[var(--accent)]">{t["flex.chart.table"]}</summary>
        <table className="mt-2 w-full text-left text-body tabular-nums">
          <thead>
            <tr className="text-[var(--text-2)]">
              <th className="font-normal">{t["flex.col.isp"]}</th>
              <th className="font-normal">{t["flex.col.band"]}</th>
              <th className="font-normal">{t["flex.col.offer"]}</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((r) => (
              <tr key={r.isp} className={r.isp === disputed ? "text-[var(--p1)]" : ""}>
                <td>
                  {r.isp} · {berlinTime(ispStart(date, r.isp), loc)}
                </td>
                <td>
                  {mw(r.min, loc)} … {mw(r.max, loc)}
                </td>
                <td>{mw(r.offered, loc)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </details>
    </figure>
  );
}

function SendDialog({
  t,
  loc,
  req,
  offer,
  onClose,
  onSent,
}: {
  t: Catalogue;
  loc: string;
  req: FlexRequestView;
  offer: FlexOfferView;
  onClose: () => void;
  onSent: () => void;
}) {
  const ref = useRef<HTMLDialogElement>(null);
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
  const doc = offer.document as unknown as OfferDoc;
  const option = doc.options[0];
  const spans = option?.isps ?? [];
  return (
    <dialog
      ref={ref}
      onClose={onClose}
      aria-labelledby="send-title"
      className="m-auto w-[min(32rem,calc(100vw-2rem))] rounded-xl border border-[var(--separator)] bg-[var(--surface-raised)] p-5 text-[var(--text)] shadow-[var(--shadow-popover)] backdrop:bg-[var(--scrim)]"
    >
      <h2 id="send-title" className="m-0 mb-1 text-title3 font-semibold">
        {t["flex.send.title"]}
      </h2>
      <p className="m-0 mb-3 text-body text-[var(--text-2)]">
        {t["flex.send.commit"](doc.market.recipient)}
      </p>
      <ul className="m-0 mb-3 flex flex-col gap-1 pl-5 text-body">
        {spans.map((s) => (
          <li key={s.start}>
            {t["flex.send.span"](
              mw(s.power, loc),
              berlinTime(ispStart(req.date, s.start), loc),
              berlinTime(ispStart(req.date, s.start + s.duration), loc),
              req.date,
            )}
          </li>
        ))}
        <li>{t["flex.send.price"](euros(Number(option?.price.value ?? 0), loc))}</li>
      </ul>
      {problem ? (
        <p role="alert" className="m-0 mb-3 text-body text-[var(--p1)]">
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
          type="button"
          disabled={busy}
          aria-busy={busy}
          onClick={() => {
            if (busy) return;
            setBusy(true);
            void api.sendOffer(offer.message_id).then((r) => {
              setBusy(false);
              if (r.ok) onSent();
              else setProblem(r.problem);
            });
          }}
          className="rounded-lg bg-[var(--accent)] px-3 py-1 text-body font-semibold text-[var(--text-on-accent)] disabled:opacity-60"
        >
          {t["flex.send.confirm"]}
        </button>
      </div>
    </dialog>
  );
}

/** What the market sent and where each delivery stands; recorded in the journal, so a restart
 * neither loses nor repeats it. A failed one can be sent again, with the same id and bytes. */
function Outbox({
  t,
  loc,
  deliveries,
  onResent,
}: {
  t: Catalogue;
  loc: string;
  deliveries: Delivery[];
  onResent: () => void;
}) {
  const kind = (d: Delivery) => {
    const v = (t as unknown as Record<string, unknown>)[
      `flex.out.type.${d.event_type.split(".").at(-2)}`
    ];
    return typeof v === "string" ? v : d.event_type;
  };
  return (
    <section aria-labelledby="flex-out-h" className="flex flex-col gap-2">
      <h2 id="flex-out-h" className="m-0 text-title2 font-semibold">
        {t["flex.out"]}
      </h2>
      <p className="m-0 max-w-3xl text-body text-[var(--text-2)]">{t["flex.out.lede"]}</p>
      <DeliveryList
        t={t}
        loc={loc}
        deliveries={deliveries}
        label={(d) => `${kind(d)} · ${d.alarm || d.event_id}`}
        canResend={(d) => d.status === "failed"}
        resend={api.flexResend}
        onResent={onResent}
      />
    </section>
  );
}
