// Präqualifikation: the TSO's operating test as a rehearsal on the sandbox's simulated group (032).
// The programme, the response and the verdict are the server's; the desk asks for one, draws the
// double peak with its bands and offers the evidence. No device is reached (032-pq-evidence/SR-002), the evidence is
// per technical unit (032-pq-evidence/SR-004). Beside it, the KRITIS threshold the portfolio stands against.
import {
  type FormEvent,
  type PointerEvent,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import type { Problem } from "../data/api.ts";
import { api } from "../data/api.ts";
import { usePoll } from "../data/poll.ts";
import type { GroupView, KritisView, RehearsalSummary, RehearsalView } from "../data/schema.ts";
import { amount } from "../format/number.ts";
import { berlinDateTime, berlinLocal, berlinSeconds, berlinTime } from "../format/time.ts";
import { type Catalogue, type Lang, locale, useT } from "../i18n/index.ts";
import { ProblemView } from "./ProblemView.tsx";
import { envelope, failureText, type Phase, phases, SYMBOLS } from "./pqModel.ts";
import { Mark } from "./Status.tsx";

const PRODUCT = { fcr: "FCR", afrr: "aFRR" } as const;
type Product = keyof typeof PRODUCT;
const productName = (p: string) => PRODUCT[p as Product] ?? p;

const card =
  "flex flex-col gap-3 rounded-xl border border-[var(--separator)] bg-[var(--surface)] p-4";

export function Pq({ lang, clockNow }: { lang: Lang; clockNow: string | undefined }) {
  const t = useT();
  const loc = locale(lang);
  const groups = usePoll(api.pqGroups, 60_000);
  const list = usePoll(api.pqRehearsals, 10_000);
  const refreshList = list.refresh;
  useEffect(() => {
    if (clockNow !== undefined) void refreshList();
  }, [clockNow, refreshList]);
  const [seq, setSeq] = useState<number | undefined>(undefined);
  const [shown, setShown] = useState<RehearsalView | undefined>(undefined);
  const [problem, setProblem] = useState<Problem | undefined>(undefined);
  const result = useRef<HTMLDivElement>(null);

  const rehearsals = list.data?.rehearsals ?? [];
  const current = seq ?? rehearsals[0]?.seq;
  useEffect(() => {
    if (current === undefined || shown?.seq === current) return;
    let live = true;
    void api.pqRehearsal(current).then((r) => {
      if (!live) return;
      if (r.ok) setShown(r.data);
      else setProblem(r.problem);
    });
    return () => {
      live = false;
    };
  }, [current, shown?.seq]);

  const done = useCallback(
    async (r: RehearsalView) => {
      setShown(r);
      setSeq(r.seq);
      setProblem(undefined);
      await refreshList();
      result.current?.focus();
    },
    [refreshList],
  );

  return (
    <div className="mx-auto flex max-w-5xl flex-col gap-4 p-4 sm:p-6">
      <div>
        <h1 tabIndex={-1} className="m-0 text-large-title font-semibold">
          {t["pq.heading"]}
        </h1>
        <p className="m-0 mt-1 max-w-3xl text-body text-[var(--text-2)]">{t["pq.lede"]}</p>
      </div>
      {groups.problem && !groups.data ? <ProblemView problem={groups.problem} /> : null}
      {groups.data?.kritis ? <Kritis t={t} loc={loc} k={groups.data.kritis} /> : null}
      {groups.data && groups.data.groups.length > 0 ? (
        <Form t={t} loc={loc} groups={groups.data.groups} onDone={done} onProblem={setProblem} />
      ) : null}
      {problem ? (
        <p role="alert" className="m-0 text-body text-[var(--p1)]">
          {problem.detail ?? problem.title}
        </p>
      ) : null}
      <div ref={result} tabIndex={-1}>
        {shown ? <Result t={t} loc={loc} r={shown} /> : null}
      </div>
      <History
        t={t}
        loc={loc}
        rehearsals={rehearsals}
        current={current}
        onOpen={(s) => {
          setSeq(s);
          result.current?.focus();
        }}
      />
    </div>
  );
}

/** The portfolio against the KRITIS thresholds: one bar, two marks, one sentence. */
export function Kritis({ t, loc, k }: { t: Catalogue; loc: string; k: KritisView }) {
  const max = Math.max(k.capacity_mw, k.threshold_mw) * 1.12;
  const pct = (v: number) => `${Math.min(100, (v / max) * 100)}%`;
  const mw = (v: number) => amount(v, loc, "MW", 1);
  const sentence = k.in_scope
    ? k.capacity_mw >= k.threshold_mw
      ? t["pq.kritis.above"](mw(k.threshold_mw))
      : t["pq.kritis.above.fcr"](mw(k.threshold_fcr_mw))
    : k.in_scope_with_fcr
      ? t["pq.kritis.would"](mw(k.threshold_fcr_mw))
      : t["pq.kritis.below"];
  const tone = k.in_scope
    ? "border-[var(--p2)] bg-[var(--p2-fill)]"
    : "border-[var(--separator)] bg-[var(--surface)]";
  return (
    <section
      aria-labelledby="pq-kritis"
      className={`flex flex-col gap-2 rounded-xl border p-4 ${tone}`}
    >
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <h2 id="pq-kritis" className="m-0 text-title3 font-semibold">
          {t["pq.kritis.heading"]}
        </h2>
        <span className="text-body tabular-nums">{t["pq.kritis.capacity"](mw(k.capacity_mw))}</span>
      </div>
      <div aria-hidden className="relative mt-5 mb-1 h-2 rounded-full bg-[var(--fill)]">
        <span
          className="absolute inset-y-0 left-0 rounded-full bg-[var(--accent)]"
          style={{ width: pct(k.capacity_mw) }}
        />
        {[k.threshold_fcr_mw, k.threshold_mw].map((v, i) => (
          <span
            key={v}
            className="absolute -top-5 bottom-[-4px] border-l-2 border-[var(--text)]"
            style={{ left: pct(v) }}
          >
            <span className="absolute -top-0.5 left-1 text-callout whitespace-nowrap text-[var(--text-2)]">
              {i === 0 ? `FCR ${mw(v)}` : mw(v)}
            </span>
          </span>
        ))}
      </div>
      <p className="m-0 text-body font-semibold">{sentence}</p>
      {k.in_scope || k.in_scope_with_fcr ? (
        <p className="m-0 text-body text-[var(--text-2)]">{t["pq.kritis.duties"]}</p>
      ) : null}
      <p className="m-0 text-callout text-[var(--text-2)]">BSI-KritisV {k.clause}</p>
    </section>
  );
}

function Form({
  t,
  loc,
  groups,
  onDone,
  onProblem,
}: {
  t: Catalogue;
  loc: string;
  groups: GroupView[];
  onDone: (r: RehearsalView) => Promise<void>;
  onProblem: (p: Problem | undefined) => void;
}) {
  const [groupId, setGroupId] = useState(groups[0]?.id ?? "");
  const [product, setProduct] = useState<Product>("fcr");
  const [mw, setMw] = useState<string>("");
  const [start, setStart] = useState("");
  const [busy, setBusy] = useState(false);
  const group = groups.find((g) => g.id === groupId) ?? groups[0];
  const max = group ? (product === "fcr" ? group.fcr_max_mw : group.afrr_max_mw) : 0;
  const value = mw === "" ? max : Number(mw.replace(",", "."));

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!group || busy) return;
    setBusy(true);
    const at = start ? berlinLocal(start) : undefined;
    const r = await api.rehearse({ group: group.id, product, mw: value, start: at ?? null });
    setBusy(false);
    if (r.ok) await onDone(r.data);
    else onProblem(r.problem);
  };

  const field = "flex flex-col gap-1 text-body";
  const input =
    "rounded-md border border-[var(--separator)] bg-[var(--surface)] px-2 py-1 text-[var(--text)] tabular-nums";
  return (
    <form onSubmit={(e) => void submit(e)} aria-labelledby="pq-form" className={card}>
      <h2 id="pq-form" className="m-0 text-title3 font-semibold">
        {t["pq.form.heading"]}
      </h2>
      <div className="flex flex-wrap items-end gap-4">
        <label className={field}>
          <span className="font-semibold">{t["pq.form.group"]}</span>
          <select
            value={group?.id}
            onChange={(e) => {
              setGroupId(e.target.value);
              setMw("");
            }}
            className={input}
          >
            {groups.map((g) => (
              <option key={g.id} value={g.id}>
                {g.name}
              </option>
            ))}
          </select>
        </label>
        <fieldset className="m-0 flex flex-col gap-1 border-0 p-0 text-body">
          <legend className="mb-1 p-0 font-semibold">{t["pq.form.product"]}</legend>
          <div className="inline-flex rounded-md bg-[var(--fill)] p-0.5">
            {(Object.keys(PRODUCT) as Product[]).map((p) => (
              <label
                key={p}
                className={`cursor-pointer rounded px-3 py-0.5 has-[:focus-visible]:outline-2 ${product === p ? "bg-[var(--surface)] font-semibold shadow-sm" : "text-[var(--text-2)]"}`}
              >
                <input
                  type="radio"
                  name="pq-product"
                  value={p}
                  checked={product === p}
                  onChange={() => {
                    setProduct(p);
                    setMw("");
                  }}
                  className="sr-only"
                />
                {PRODUCT[p]}
              </label>
            ))}
          </div>
        </fieldset>
        <label className={field}>
          <span className="font-semibold">{t["pq.form.mw"]}</span>
          <span className="flex items-center gap-1">
            <input
              type="number"
              inputMode="decimal"
              min={0.001}
              max={group?.rated_mw}
              step={0.001}
              value={mw === "" ? String(max) : mw}
              onChange={(e) => setMw(e.target.value)}
              aria-describedby="pq-max"
              className={`${input} w-28 text-right`}
            />
            MW
          </span>
        </label>
        <label className={field}>
          <span className="font-semibold">{t["pq.form.start"]}</span>
          <input
            type="datetime-local"
            value={start}
            onChange={(e) => setStart(e.target.value)}
            aria-describedby="pq-start-hint"
            className={input}
          />
        </label>
        <button
          type="submit"
          disabled={busy || !group || !(value > 0)}
          aria-busy={busy}
          aria-describedby="pq-run-hint"
          className="rounded-lg bg-[var(--accent)] px-4 py-2 text-body font-semibold text-[var(--text-on-accent)] disabled:opacity-40"
        >
          {t["pq.form.run"]}
        </button>
      </div>
      <div className="flex flex-col gap-0.5 text-callout text-[var(--text-2)]">
        {group ? (
          <span>
            {group.name}:{" "}
            {t["pq.form.group.units"](
              amount(group.rated_mw, loc, "MW", 1),
              amount(group.energy_mwh, loc, "MWh", 1),
              group.units.length,
            )}
            {" · "}
            <span id="pq-max">{t["pq.form.max"](amount(max, loc, "MW", 0))}</span>
          </span>
        ) : null}
        <span id="pq-start-hint">{t["pq.form.start.hint"]}</span>
        <span id="pq-run-hint">{t["pq.form.hint"]}</span>
      </div>
    </form>
  );
}

export function Result({ t, loc, r }: { t: Catalogue; loc: string; r: RehearsalView }) {
  const mw = (v: number) => amount(v, loc, "MW", 3);
  const claimed = amount(r.mw, loc, "MW", 3);
  const name = productName(r.product);
  const ps = useMemo(() => phases(r), [r]);
  // The direction that fell short of the claim is marked; the other stays plain.
  const short = (v: number) => v < r.mw * 0.99;
  const tile = (label: string, v: number) => (
    <div
      className={`flex flex-col rounded-lg px-3 py-2 ${short(v) ? "bg-[var(--p1-fill)]" : "bg-[var(--fill)]"}`}
    >
      <span className="text-callout text-[var(--text-2)]">{label}</span>
      <span
        className={`text-title1 font-semibold tabular-nums ${short(v) ? "text-[var(--p1)]" : ""}`}
      >
        {mw(v)}
      </span>
      <span className="text-callout text-[var(--text-2)]">{t["pq.of"](claimed)}</span>
    </div>
  );
  return (
    <section aria-labelledby="pq-result" className={card}>
      <div
        className={`flex flex-col gap-1 rounded-lg p-3 ${r.passed ? "bg-[var(--done-fill)]" : "bg-[var(--p1-fill)]"}`}
      >
        <h2
          id="pq-result"
          className={`m-0 text-title2 font-semibold ${r.passed ? "text-[var(--done)]" : "text-[var(--p1)]"}`}
        >
          <Mark tone={r.passed ? "done" : "critical"} />
          {r.passed ? t["pq.passed"](name, claimed) : t["pq.failed"](name, claimed)}
        </h2>
        {r.failure ? <p className="m-0 text-body">{failureText(t, r.failure, loc)}</p> : null}
        <p className="m-0 text-callout text-[var(--text-2)]">
          #{r.seq} · {t["pq.by"](r.by, berlinDateTime(r.start, loc), r.group_name)}
        </p>
      </div>
      <div className="grid grid-cols-2 gap-2 sm:max-w-md">
        {tile(t["pq.pos"], r.pos_mw)}
        {tile(t["pq.neg"], r.neg_mw)}
      </div>
      <Chart t={t} loc={loc} r={r} ps={ps} />
      <PhaseTable t={t} loc={loc} r={r} ps={ps} />
      <Storage t={t} loc={loc} r={r} />
      <Evidence t={t} r={r} />
    </section>
  );
}

const W = 960;
const H = 280;
const M = { l: 56, r: 12, t: 12, b: 26 };

/** The double peak: setpoint (dashed) and actual reserve per second, each phase's allowed and
 * acceptable bands after its power change period. A phase can be zoomed to the second. */
function Chart({ t, loc, r, ps }: { t: Catalogue; loc: string; r: RehearsalView; ps: Phase[] }) {
  const [focus, setFocus] = useState<number | undefined>(undefined);
  const [hover, setHover] = useState<number | undefined>(undefined);
  const svg = useRef<SVGSVGElement>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new rehearsal shows all phases
  useEffect(() => setFocus(undefined), [r.seq]);
  const n = r.series.actual_mw.length;
  const fp = focus === undefined ? undefined : ps.find((p) => p.phase === focus);
  const from = fp?.from ?? 0;
  const to = fp?.to ?? n;
  const t0 = Date.parse(r.series.start);
  const iso = (s: number) => new Date(t0 + s * 1000).toISOString();

  const peak = Math.max(r.mw, ...r.series.actual_mw.map(Math.abs)) * 1.12 || 1;
  const x = (s: number) => M.l + ((s - from) / Math.max(1, to - from)) * (W - M.l - M.r);
  const y = (v: number) => M.t + ((peak - v) / (2 * peak)) * (H - M.t - M.b);
  const env = useMemo(
    () => envelope(r.series.actual_mw, from, to, fp ? to - from : 480),
    [r.series.actual_mw, from, to, fp],
  );
  const band = env.length > 0 && env.length < to - from;
  const area = band
    ? `M${env.map((e) => `${x(e.at)},${y(e.max)}`).join("L")}L${[...env]
        .reverse()
        .map((e) => `${x(e.at)},${y(e.min)}`)
        .join("L")}Z`
    : "";
  const line = `M${env.map((e) => `${x(e.at)},${y(e.mean)}`).join("L")}`;
  const setpoint = `M${ps
    .filter((p) => p.to > from && p.from < to)
    .map(
      (p) =>
        `${x(Math.max(p.from, from))},${y(p.setpoint)}L${x(Math.min(p.to, to))},${y(p.setpoint)}`,
    )
    .join("L")}`;

  const move = (e: PointerEvent<SVGSVGElement>) => {
    const box = svg.current?.getBoundingClientRect();
    if (!box) return;
    const sx = ((e.clientX - box.left) / box.width) * W;
    const s = Math.round(from + ((sx - M.l) / (W - M.l - M.r)) * (to - from));
    setHover(s >= from && s < to ? s : undefined);
  };
  const ticks = fp
    ? Array.from({ length: Math.floor((to - from) / 120) + 1 }, (_, i) => from + i * 120)
    : ps.map((p) => p.from);

  return (
    <figure className="m-0 flex flex-col gap-1">
      <div className="flex flex-wrap items-center justify-between gap-2 text-callout text-[var(--text-2)]">
        <span className="flex flex-wrap items-center gap-3">
          <span className="flex items-center gap-1">
            <span
              aria-hidden
              className="inline-block w-4 border-t-2 border-dashed border-[var(--text-2)]"
            />
            {t["pq.chart.setpoint"]}
          </span>
          <span className="flex items-center gap-1">
            <span aria-hidden className="inline-block w-4 border-t-2 border-[var(--chart-1)]" />
            {t["pq.chart.actual"]}
          </span>
          <span className="flex items-center gap-1">
            <span aria-hidden className="inline-block h-2.5 w-4 bg-[var(--done-fill)]" />
            {t["pq.chart.allowed"]}
          </span>
          <span className="flex items-center gap-1">
            <span aria-hidden className="inline-block h-2.5 w-4 bg-[var(--p2-fill)]" />
            {t["pq.chart.acceptable"]}
          </span>
        </span>
        <span aria-hidden className="tabular-nums">
          {hover !== undefined
            ? t["pq.chart.readout"](
                berlinSeconds(iso(hover), loc),
                amount(r.series.setpoint_mw[hover] ?? 0, loc, "MW", 3),
                amount(r.series.actual_mw[hover] ?? 0, loc, "MW", 3),
              )
            : t["pq.chart.hint"]}
        </span>
      </div>
      <nav
        aria-label={t["pq.chart.hint"]}
        className="flex gap-px text-callout"
        style={{ paddingLeft: `${(M.l / W) * 100}%`, paddingRight: `${(M.r / W) * 100}%` }}
      >
        {fp ? (
          <>
            <button
              type="button"
              onClick={() => setFocus(undefined)}
              className="rounded-md bg-[var(--fill)] px-2 py-0.5 font-semibold"
            >
              ← {t["pq.chart.all"]}
            </button>
            <span className="px-2 py-0.5 text-[var(--text-2)]">
              {t["pq.col.phase"]} {fp.phase} · {SYMBOLS[fp.phase - 1]} ·{" "}
              {t["pq.chart.pcp"](fp.pcp_s)}
            </span>
          </>
        ) : (
          ps.map((p) => (
            <button
              key={p.phase}
              type="button"
              aria-label={`${t["pq.chart.zoom"](p.phase)} — ${p.passed ? t["pq.ok"] : t["pq.notok"]}`}
              onClick={() => setFocus(p.phase)}
              className={`flex-1 rounded-sm py-0.5 font-semibold ${p.passed ? "bg-[var(--fill)] hover:bg-[var(--fill-strong)]" : "bg-[var(--p1-fill)] text-[var(--p1)]"}`}
            >
              {SYMBOLS[p.phase - 1]}
              {p.passed ? null : <Mark tone="critical" />}
            </button>
          ))
        )}
      </nav>
      <svg
        ref={svg}
        viewBox={`0 0 ${W} ${H}`}
        role="img"
        aria-label={t["pq.chart.label"](productName(r.product), amount(r.mw, loc, "MW", 3))}
        className="w-full select-none"
        onPointerMove={move}
        onPointerLeave={() => setHover(undefined)}
      >
        {ps
          .filter((p) => p.to > from && p.from < to)
          .map((p) => {
            const a = x(Math.max(from, p.from + p.pcp_s));
            const b = x(Math.min(to, p.to));
            return (
              <g key={p.phase}>
                {!p.passed ? (
                  <rect
                    x={x(Math.max(from, p.from))}
                    y={M.t}
                    width={x(Math.min(to, p.to)) - x(Math.max(from, p.from))}
                    height={H - M.t - M.b}
                    style={{ fill: "var(--p1-fill)" }}
                  />
                ) : null}
                <rect
                  x={a}
                  y={y(p.mean_mw + p.acceptable_mw)}
                  width={Math.max(0, b - a)}
                  height={y(p.mean_mw - p.acceptable_mw) - y(p.mean_mw + p.acceptable_mw)}
                  style={{ fill: "var(--p2-fill)" }}
                />
                <rect
                  x={a}
                  y={y(p.mean_mw + p.allowed_mw)}
                  width={Math.max(0, b - a)}
                  height={y(p.mean_mw - p.allowed_mw) - y(p.mean_mw + p.allowed_mw)}
                  style={{ fill: "var(--done-fill)" }}
                />
                {fp && p.pcp_s > 0 ? (
                  <line
                    x1={a}
                    x2={a}
                    y1={M.t}
                    y2={H - M.b}
                    strokeDasharray="2 3"
                    style={{ stroke: "var(--text-2)" }}
                  />
                ) : null}
              </g>
            );
          })}
        {[peak / 1.12, 0, -peak / 1.12].map((v) => (
          <g key={v}>
            <line
              x1={M.l}
              x2={W - M.r}
              y1={y(v)}
              y2={y(v)}
              style={{ stroke: "var(--separator)" }}
            />
            <text
              x={M.l - 6}
              y={y(v) + 4}
              textAnchor="end"
              className="text-caption tabular-nums"
              style={{ fill: "var(--text-2)" }}
            >
              {amount(v, loc, "MW", 0)}
            </text>
          </g>
        ))}
        {ticks.map((s) => (
          <text
            key={s}
            x={x(s)}
            y={H - 8}
            textAnchor="middle"
            className="text-caption tabular-nums"
            style={{ fill: "var(--text-2)" }}
          >
            {berlinTime(iso(s), loc)}
          </text>
        ))}
        <path
          d={setpoint}
          fill="none"
          strokeWidth={1.5}
          strokeDasharray="5 4"
          style={{ stroke: "var(--text-2)" }}
        />
        {band ? <path d={area} style={{ fill: "var(--chart-1)", opacity: 0.25 }} /> : null}
        <path
          d={line}
          fill="none"
          strokeWidth={1.5}
          strokeLinejoin="round"
          style={{ stroke: "var(--chart-1)" }}
        />
        {hover !== undefined ? (
          <line
            x1={x(hover)}
            x2={x(hover)}
            y1={M.t}
            y2={H - M.b}
            style={{ stroke: "var(--text)", opacity: 0.4 }}
          />
        ) : null}
      </svg>
    </figure>
  );
}

/** The nine phases in programme order; phase 5 closes the positive and opens the negative half. */
function PhaseTable({
  t,
  loc,
  r,
  ps,
}: {
  t: Catalogue;
  loc: string;
  r: RehearsalView;
  ps: Phase[];
}) {
  const afrr = r.product === "afrr";
  return (
    <div className="overflow-x-auto">
      <table className="w-full border-collapse text-body whitespace-nowrap tabular-nums">
        <caption className="pb-1 text-left text-body font-semibold">
          {t["pq.table.caption"]}
        </caption>
        <thead>
          <tr className="text-callout text-[var(--text-2)]">
            <th scope="col" className="py-1 pr-2 text-left font-semibold">
              {t["pq.col.phase"]}
            </th>
            <th scope="col" className="px-2 py-1 text-right font-semibold">
              {t["pq.col.mean"]}
            </th>
            <th scope="col" className="px-2 py-1 text-right font-semibold">
              {afrr ? t["pq.col.reaction"] : t["pq.col.pcp"]}
            </th>
            <th scope="col" className="px-2 py-1 text-right font-semibold">
              {t["pq.col.bands"]}
            </th>
            <th scope="col" className="py-1 pl-2 text-left font-semibold">
              {t["pq.col.result"]}
            </th>
          </tr>
        </thead>
        <tbody>
          {ps.map((p) => (
            <tr
              key={p.phase}
              className={`border-t border-[var(--separator)] ${p.passed ? "" : "bg-[var(--p1-fill)]"}`}
            >
              <th scope="row" className="py-1 pr-2 text-left font-semibold">
                {p.phase}{" "}
                <abbr
                  title={
                    p.kind === "activation" ? t["pq.kind.activation"] : t["pq.kind.reservation"]
                  }
                  className="text-[var(--text-2)] no-underline"
                >
                  {SYMBOLS[p.phase - 1]}
                </abbr>
              </th>
              <td className="px-2 py-1 text-right">{amount(p.mean_mw, loc, "MW", 3)}</td>
              <td className="px-2 py-1 text-right">
                {afrr && p.reaction_s !== null && p.reaction_s !== undefined
                  ? `${p.reaction_s} s`
                  : p.kind === "activation"
                    ? `${p.pcp_s} s`
                    : "–"}
              </td>
              <td className="px-2 py-1 text-right">
                {p.allowed} · {p.acceptable} ·{" "}
                <span className={p.outside > 0 ? "font-semibold text-[var(--p1)]" : ""}>
                  {p.outside}
                </span>
              </td>
              <td className="py-1 pl-2">
                {p.passed ? (
                  <span className="text-[var(--done)]">
                    <Mark tone="done" />
                    {t["pq.ok"]}
                  </span>
                ) : (
                  <span className="font-semibold text-[var(--p1)]">
                    <Mark tone="critical" />
                    {t["pq.notok"]}
                    {p.check ? ` · ${p.check}` : ""}
                  </span>
                )}
                {p.storage_limited ? (
                  <span className="ml-1 text-callout text-[var(--p2)]">
                    · {t["pq.storage.limited"]}
                  </span>
                ) : null}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function Storage({ t, loc, r }: { t: Catalogue; loc: string; r: RehearsalView }) {
  if (r.storage.length === 0) return null;
  return (
    <section aria-labelledby="pq-storage">
      <h3 id="pq-storage" className="m-0 mb-1 text-body font-semibold">
        {t["pq.storage.heading"]}
      </h3>
      <ul className="m-0 flex list-none flex-col gap-1 p-0 text-body">
        {r.storage.map((c) => (
          <li key={c.id} className="flex flex-wrap items-baseline gap-x-2">
            <span className={c.passed ? "text-[var(--done)]" : "font-semibold text-[var(--p1)]"}>
              <Mark tone={c.passed ? "done" : "critical"} />
              <span className="sr-only">{c.passed ? t["pq.ok"] : t["pq.notok"]}</span>
            </span>
            <span className="font-semibold">
              {t[`pq.storage.${c.id}` as "pq.storage.fcr-power"] ?? c.id}
            </span>
            <span className="text-[var(--text-2)] tabular-nums">
              {t["pq.storage.row"](
                amount(c.value, loc, c.unit, 1),
                amount(c.limit, loc, c.unit, 1),
              )}
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}

function Evidence({ t, r }: { t: Catalogue; r: RehearsalView }) {
  const link =
    "rounded-md border border-[var(--separator)] bg-[var(--surface)] px-3 py-1 text-body font-semibold";
  return (
    <section aria-labelledby="pq-evidence" className="flex flex-col gap-1.5">
      <h3 id="pq-evidence" className="m-0 text-body font-semibold">
        {t["pq.evidence.heading"]}
      </h3>
      <div className="flex flex-wrap gap-2">
        <a className={link} href={api.pqEvidenceUrl(r.seq)} download>
          ↓ {t["pq.evidence.csv"]}
        </a>
        <a className={link} href={api.pqReportUrl(r.seq)} download>
          ↓ {t["pq.evidence.report"]}
        </a>
      </div>
      <p className="m-0 font-mono text-callout break-all text-[var(--text-2)]">{r.digest}</p>
      <p className="m-0 max-w-3xl text-callout text-[var(--text-2)]">{t["pq.evidence.hint"]}</p>
    </section>
  );
}

function History({
  t,
  loc,
  rehearsals,
  current,
  onOpen,
}: {
  t: Catalogue;
  loc: string;
  rehearsals: RehearsalSummary[];
  current: number | undefined;
  onOpen: (seq: number) => void;
}) {
  return (
    <section aria-labelledby="pq-history" className={card}>
      <h2 id="pq-history" className="m-0 text-title3 font-semibold">
        {t["pq.history.heading"]}
      </h2>
      {rehearsals.length === 0 ? (
        <p className="m-0 text-body text-[var(--text-2)]">{t["pq.history.empty"]}</p>
      ) : (
        <ul className="m-0 flex list-none flex-col p-0 text-body">
          {rehearsals.map((h) => (
            <li key={h.seq} className="border-t border-[var(--separator)] first:border-t-0">
              <button
                type="button"
                aria-current={h.seq === current ? "true" : undefined}
                title={t["pq.history.open"](h.seq)}
                onClick={() => onOpen(h.seq)}
                className={`grid w-full grid-cols-[3rem_1fr_auto] items-baseline gap-x-3 rounded-md px-2 py-1.5 text-left tabular-nums hover:bg-[var(--fill)] ${h.seq === current ? "bg-[var(--fill)]" : ""}`}
              >
                <span className="text-[var(--text-2)]">#{h.seq}</span>
                <span>
                  <span className="font-semibold">
                    {productName(h.product)} {amount(h.mw, loc, "MW", 3)}
                  </span>{" "}
                  <span className="text-[var(--text-2)]">
                    {h.group_name} · {h.by} · {berlinDateTime(h.start, loc)}
                  </span>
                </span>
                <span
                  className={h.passed ? "text-[var(--done)]" : "font-semibold text-[var(--p1)]"}
                >
                  <Mark tone={h.passed ? "done" : "critical"} />
                  {h.passed ? t["pq.ok"] : (h.check ?? t["pq.notok"])}
                </span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
