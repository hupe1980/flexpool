// Anlagen: pools at a glance, filters, search and a paged list; an asset's placement, identifiers
// and slices. Every selection is in the URL; the list never loads all assets at once.
import { useCallback, useEffect, useRef, useState } from "react";
import { api, type Problem } from "../data/api.ts";
import { type Live, quality, useNow, usePoll } from "../data/poll.ts";
import type { AssetDetailView, AssetRow, PortfolioView } from "../data/schema.ts";
import { kilo, mega, percent, power, soc } from "../format/number.ts";
import { berlinDateTime } from "../format/time.ts";
import { type Catalogue, type Lang, locale, useT } from "../i18n/index.ts";
import type { ScreenState } from "../state/url.ts";
import { ProblemView } from "./ProblemView.tsx";
import { ageSecs, powerWord, QualityChip } from "./parts.tsx";
import { Sparkline } from "./Sparkline.tsx";

type Props = {
  lang: Lang;
  screen: ScreenState;
  setScreen: (patch: Partial<ScreenState>, replace?: boolean) => void;
  portfolio: Live<PortfolioView>;
  searchFocus: number;
};

const KINDS = ["battery", "pv", "wind", "load", "chp", "ev-charger", "heat-pump"] as const;
const QUALITIES = ["good", "stale", "invalid", "offline"] as const;
const PAGE = 100;

function kindLabel(t: Catalogue, kind: string): string {
  const v = (t as unknown as Record<string, unknown>)[`kind.${kind}`];
  return typeof v === "string" ? v : kind;
}

type ListState = {
  items: AssetRow[];
  next: string | null | undefined;
  problem?: Problem;
  loading: boolean;
};

export function Anlagen({ lang, screen, setScreen, portfolio, searchFocus }: Props) {
  const t = useT();
  const loc = locale(lang);
  const search = useRef<HTMLInputElement>(null);
  const [text, setText] = useState(screen.q ?? "");
  const [list, setList] = useState<ListState>({ items: [], next: undefined, loading: true });
  const [detail, setDetail] = useState<{ data?: AssetDetailView; problem?: Problem }>({});
  const seq = useRef(0);

  useEffect(() => {
    if (searchFocus > 0) search.current?.focus();
  }, [searchFocus]);

  // Typing updates the URL (without history entries) after a short pause.
  useEffect(() => {
    if (text === (screen.q ?? "")) return;
    const id = window.setTimeout(
      () => setScreen({ q: text || undefined, asset: undefined }, true),
      200,
    );
    return () => window.clearTimeout(id);
  }, [text, screen.q, setScreen]);

  const filters = { pool: screen.pool, kind: screen.kind, quality: screen.quality, q: screen.q };
  const filterKey = JSON.stringify(filters);
  useEffect(() => {
    const id = ++seq.current;
    setList((l) => ({ ...l, loading: true }));
    const f = JSON.parse(filterKey) as typeof filters;
    void api.assets({ ...f, limit: PAGE }).then((r) => {
      if (id !== seq.current) return; // a newer filter won
      setList(
        r.ok
          ? { items: r.data.items, next: r.data.next, loading: false }
          : { items: [], next: null, problem: r.problem, loading: false },
      );
    });
  }, [filterKey]);

  // Quality changes while the list is open: refresh what is loaded every 15 s (review M4).
  const loaded = useRef(PAGE);
  loaded.current = Math.min(500, Math.max(PAGE, list.items.length));
  useEffect(() => {
    const timer = window.setInterval(() => {
      const id = seq.current;
      const f = JSON.parse(filterKey) as typeof filters;
      void api.assets({ ...f, limit: loaded.current }).then((r) => {
        if (id !== seq.current || !r.ok) return;
        setList((l) => ({ ...l, items: r.data.items, next: r.data.next }));
      });
    }, 15_000);
    return () => window.clearInterval(timer);
  }, [filterKey]);

  const more = async () => {
    if (!list.next) return;
    const id = seq.current;
    setList((l) => ({ ...l, loading: true }));
    const r = await api.assets({ ...filters, after: list.next, limit: PAGE });
    if (id !== seq.current) return;
    setList((l) =>
      r.ok
        ? { items: [...l.items, ...r.data.items], next: r.data.next, loading: false }
        : { ...l, loading: false, problem: r.problem },
    );
  };

  useEffect(() => {
    if (!screen.asset) {
      setDetail({});
      return;
    }
    let live = true;
    void api.asset(screen.asset).then((r) => {
      if (live) setDetail(r.ok ? { data: r.data } : { problem: r.problem });
    });
    return () => {
      live = false;
    };
  }, [screen.asset]);

  const p = portfolio.data;
  if (portfolio.problem?.code === "not-found" && !p) {
    return (
      <div className="mx-auto max-w-3xl p-6">
        <h1 className="m-0 mb-4 text-2xl font-semibold tracking-tight">{t["anlagen.heading"]}</h1>
        <section className="flex flex-col gap-3 rounded-xl border border-[var(--separator)] bg-[var(--surface)] p-6">
          <h2 className="m-0 text-lg font-semibold">{t["anlagen.none.title"]}</h2>
          <p className="m-0 text-[var(--text-2)]">{t["anlagen.none.text"]}</p>
          <a
            className="text-[var(--accent)]"
            href="https://hupe1980.github.io/flexpool/portfolio/"
            rel="noreferrer"
          >
            {t["anlagen.none.docs"]}
          </a>
        </section>
      </div>
    );
  }

  const control =
    "rounded-md border border-[var(--separator)] bg-[var(--surface)] px-2 py-1 text-[var(--text)]";
  const poolButton = (id: string | undefined, label: string, line: string) => (
    <li key={id ?? "all"}>
      <button
        type="button"
        aria-pressed={screen.pool === id}
        onClick={() => setScreen({ pool: id, asset: undefined })}
        className={`flex w-full flex-col items-start rounded-lg px-3 py-2 text-left ${screen.pool === id ? "bg-[var(--fill-strong)]" : "hover:bg-[var(--fill)]"}`}
      >
        <span className="font-medium">{label}</span>
        <span className="text-xs text-[var(--text-2)]">{line}</span>
      </button>
    </li>
  );

  return (
    <div className="mx-auto flex max-w-[96rem] flex-col gap-4 p-4 sm:p-6">
      <h1 className="m-0 text-2xl font-semibold tracking-tight">{t["anlagen.heading"]}</h1>
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-[14rem_1fr]">
        <nav aria-label={t["anlagen.pools"]}>
          <ul className="m-0 flex list-none flex-col gap-1 p-0">
            {p
              ? [
                  poolButton(
                    undefined,
                    t["anlagen.all"],
                    `${t["anlagen.pool.line"](p.assets)} · ${mega(p.rated_kw, loc, "MW")}`,
                  ),
                  ...p.pools.map((pool) =>
                    poolButton(
                      pool.id,
                      pool.name || pool.id,
                      `${t["anlagen.pool.line"](pool.assets)} · ${mega(pool.rated_kw, loc, "MW")} · ${mega(pool.energy_kwh, loc, "MWh")}`,
                    ),
                  ),
                ]
              : null}
          </ul>
        </nav>

        <div className="flex min-w-0 flex-col gap-3">
          <div className="flex flex-wrap items-end gap-3">
            <label className="flex w-full flex-col gap-1 text-sm sm:w-auto">
              <span className="text-[var(--text-2)]">{t["anlagen.search"]}</span>
              <input
                ref={search}
                type="search"
                value={text}
                maxLength={64}
                placeholder={t["anlagen.search.hint"]}
                onChange={(e) => setText(e.target.value)}
                className={`${control} w-full sm:w-72`}
              />
            </label>
            <label className="flex flex-col gap-1 text-sm">
              <span className="text-[var(--text-2)]">{t["anlagen.kind"]}</span>
              <select
                value={screen.kind ?? ""}
                onChange={(e) => setScreen({ kind: e.target.value || undefined, asset: undefined })}
                className={control}
              >
                <option value="">{t["anlagen.kind.all"]}</option>
                {KINDS.map((k) => (
                  <option key={k} value={k}>
                    {kindLabel(t, k)}
                  </option>
                ))}
              </select>
            </label>
            <label className="flex flex-col gap-1 text-sm">
              <span className="text-[var(--text-2)]">{t["anlagen.quality"]}</span>
              <select
                value={screen.quality ?? ""}
                onChange={(e) =>
                  setScreen({ quality: e.target.value || undefined, asset: undefined })
                }
                className={control}
              >
                <option value="">{t["anlagen.quality.all"]}</option>
                {QUALITIES.map((q) => (
                  <option key={q} value={q}>
                    {t[`quality.${q}`]}
                  </option>
                ))}
              </select>
            </label>
            <span className="pb-1 text-sm text-[var(--text-2)]" aria-live="polite">
              {list.loading ? t.loading : t["anlagen.count"](list.items.length, Boolean(list.next))}
            </span>
          </div>

          <div className="grid grid-cols-1 gap-4 xl:grid-cols-[minmax(0,1fr)_20rem]">
            <section className="min-w-0 overflow-x-auto rounded-xl border border-[var(--separator)] bg-[var(--surface)]">
              {list.problem ? (
                <div className="p-4">
                  <ProblemView problem={list.problem} />
                </div>
              ) : !list.loading && list.items.length === 0 ? (
                <p className="m-0 p-6 text-[var(--text-2)]">{t["anlagen.empty"]}</p>
              ) : (
                <table className="w-full border-collapse text-sm whitespace-nowrap tabular-nums">
                  <thead>
                    <tr className="text-left text-[var(--text-2)]">
                      {(
                        [
                          "anlagen.col.id",
                          "anlagen.col.kind",
                          "anlagen.col.power",
                          "anlagen.col.energy",
                          "anlagen.col.pool",
                          "anlagen.col.quality",
                          "anlagen.col.malo",
                        ] as const
                      ).map((k) => (
                        <th
                          key={k}
                          scope="col"
                          className={`px-3 py-2 font-medium ${k === "anlagen.col.malo" ? "hidden 2xl:table-cell" : ""}`}
                        >
                          {t[k]}
                        </th>
                      ))}
                    </tr>
                  </thead>
                  <tbody>
                    {list.items.map((a) => (
                      <tr
                        key={a.id}
                        className={`border-t border-[var(--separator)] ${screen.asset === a.id ? "bg-[var(--fill-strong)]" : ""}`}
                      >
                        <td className="px-3 py-1.5">
                          <button
                            type="button"
                            aria-current={screen.asset === a.id ? "true" : undefined}
                            onClick={() => setScreen({ asset: a.id })}
                            className="font-medium text-[var(--accent)]"
                          >
                            {a.id}
                          </button>
                        </td>
                        <td className="px-3 py-1.5">{kindLabel(t, a.kind)}</td>
                        <td className="px-3 py-1.5">{kilo(a.rated_kw, loc, "kW")}</td>
                        <td className="px-3 py-1.5">
                          {a.energy_kwh ? kilo(a.energy_kwh, loc, "kWh") : t.none}
                        </td>
                        <td className="px-3 py-1.5">{a.pool}</td>
                        <td className="px-3 py-1.5">
                          {a.quality ? <QualityChip t={t} quality={a.quality} /> : t.none}
                        </td>
                        <td className="hidden px-3 py-1.5 font-mono text-xs 2xl:table-cell">
                          {a.malo ?? t.none}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
              {list.next ? (
                <div className="border-t border-[var(--separator)] p-3 text-center">
                  <button
                    type="button"
                    onClick={() => void more()}
                    className="text-sm text-[var(--accent)]"
                  >
                    {t["anlagen.more"]}
                  </button>
                </div>
              ) : null}
            </section>

            <aside
              aria-label={t["anlagen.detail.path"]}
              className={`${detail.data || detail.problem ? "order-first xl:order-none" : "hidden xl:block"} self-start rounded-xl border border-[var(--separator)] bg-[var(--surface)] p-4 text-sm xl:sticky xl:top-16`}
            >
              {detail.data ? (
                <Detail
                  t={t}
                  loc={loc}
                  d={detail.data}
                  onClose={() => setScreen({ asset: undefined })}
                />
              ) : detail.problem ? (
                <ProblemView problem={detail.problem} />
              ) : (
                <p className="m-0 text-[var(--text-2)]">{t["anlagen.detail.none"]}</p>
              )}
            </aside>
          </div>
        </div>
      </div>
    </div>
  );
}

function Detail({
  t,
  loc,
  d,
  onClose,
}: {
  t: Catalogue;
  loc: string;
  d: AssetDetailView;
  onClose: () => void;
}) {
  const a = d.asset;
  const row = (label: string, value: string | null | undefined, mono = false) => (
    <div className="contents">
      <dt className="text-[var(--text-2)]">{label}</dt>
      <dd className={`m-0 ${mono ? "font-mono text-xs" : ""}`}>{value || t.none}</dd>
    </div>
  );
  return (
    <div className="flex flex-col gap-4">
      <div className="flex items-start justify-between gap-2">
        <div>
          <h2 className="m-0 text-base font-semibold">{a.id}</h2>
          <p className="m-0 text-[var(--text-2)]">
            {kindLabel(t, a.kind)} · {kilo(a.rated_kw, loc, "kW")}
            {a.energy_kwh ? ` · ${kilo(a.energy_kwh, loc, "kWh")}` : ""}
          </p>
        </div>
        <button type="button" onClick={onClose} className="text-[var(--accent)]">
          {t["anlagen.detail.close"]}
        </button>
      </div>
      <LiveBlock key={a.id} t={t} loc={loc} id={a.id} battery={a.kind === "battery"} />
      <section>
        <h3 className="m-0 mb-1 text-xs font-semibold tracking-wide text-[var(--text-2)] uppercase">
          {t["anlagen.detail.path"]}
        </h3>
        <ol
          className="m-0 flex list-none flex-wrap gap-1 p-0"
          aria-label={t["anlagen.detail.path"]}
        >
          {[
            d.pool.name || d.pool.id,
            d.reserve_group ? d.reserve_group.name || d.reserve_group.id : undefined,
            d.technical_unit.name || d.technical_unit.id,
          ]
            .filter((x): x is string => Boolean(x))
            .map((x, i) => (
              <li key={x} className="flex gap-1">
                {i > 0 ? <span aria-hidden>›</span> : null}
                {x}
              </li>
            ))}
        </ol>
      </section>
      <dl className="m-0 grid grid-cols-[auto_1fr] gap-x-4 gap-y-1">
        {row(t["anlagen.detail.owner"], d.owner.name || d.owner.id)}
        {row(t["anlagen.detail.rg"], d.reserve_group?.id)}
        {row(t["anlagen.detail.tu"], d.technical_unit.id)}
      </dl>
      <section>
        <h3 className="m-0 mb-1 text-xs font-semibold tracking-wide text-[var(--text-2)] uppercase">
          {t["anlagen.detail.ids"]}
        </h3>
        <dl className="m-0 grid grid-cols-[auto_1fr] gap-x-4 gap-y-1">
          {row("MaLo", a.malo, true)}
          {row("SR-ID", a.sr_id, true)}
          {row("TR-ID", a.tr_id ?? d.technical_unit_tr_id, true)}
        </dl>
      </section>
      <section>
        <h3 className="m-0 mb-1 text-xs font-semibold tracking-wide text-[var(--text-2)] uppercase">
          {t["anlagen.detail.slices"]}
        </h3>
        <ul className="m-0 flex list-none flex-col gap-1 p-0">
          {d.slices.map((s) => (
            <li key={s.id}>
              <span className="font-medium">{s.owner.name || s.owner.id}</span>{" "}
              <span className="text-[var(--text-2)]">
                {s.implicit
                  ? t["anlagen.detail.implicit"]
                  : t["anlagen.detail.share"](
                      percent(s.power_share, loc),
                      percent(s.energy_share, loc),
                    )}
              </span>
            </li>
          ))}
        </ul>
      </section>
    </div>
  );
}

/** What the asset does now, and its day so far; refreshed every 5 s. */
function LiveBlock({
  t,
  loc,
  id,
  battery,
}: {
  t: Catalogue;
  loc: string;
  id: string;
  battery: boolean;
}) {
  const fetch = useCallback(() => api.assetTelemetry(id), [id]);
  const live = usePoll(fetch, 5000);
  const now = useNow();
  const d = live.data;
  // If our own polling fails, what we show is old however fresh it was when fetched (review H3).
  const lagging = d !== undefined && quality(live, now) !== "live";
  const since =
    live.fetchedAt === undefined ? 0 : Math.max(0, Math.round((now - live.fetchedAt) / 1000));
  const heading = (
    <h3 className="m-0 mb-1 text-xs font-semibold tracking-wide text-[var(--text-2)] uppercase">
      {t["live.heading"]}
    </h3>
  );
  if (!d) {
    return (
      <section aria-label={t["live.heading"]}>
        {heading}
        {live.problem ? <ProblemView problem={live.problem} /> : t.loading}
      </section>
    );
  }
  const p = d.latest.power;
  const s = d.latest.soc;
  return (
    <section aria-label={t["live.heading"]} className="flex flex-col gap-2">
      {heading}
      {d.quality === "offline" ? (
        <p className="m-0 flex items-center gap-2 text-[var(--text-2)]">
          <QualityChip t={t} quality="offline" />
          {d.offline_since
            ? t["live.offline"](berlinDateTime(d.offline_since, loc))
            : t["live.nodata"]}
        </p>
      ) : p ? (
        <div
          className={`flex flex-wrap items-baseline gap-x-4 gap-y-1 ${p.quality === "stale" || lagging ? "stale" : ""}`}
        >
          <span
            className={`text-2xl font-semibold tabular-nums ${p.quality === "invalid" ? "line-through" : ""}`}
          >
            {power(p.value, loc)}
          </span>
          <span className="text-[var(--text-2)]">{powerWord(t, p.value)}</span>
          {battery && s ? (
            <span className="tabular-nums">
              <span className="text-[var(--text-2)]">{t["live.soc"]}</span>{" "}
              <span className={s.quality === "invalid" ? "line-through" : ""}>
                {soc(s.value, loc)}
              </span>
            </span>
          ) : null}
          <span className="flex items-center gap-2 text-xs text-[var(--text-2)]">
            <QualityChip t={t} quality={lagging ? "stale" : p.quality} />
            <time dateTime={p.at}>{ageSecs(t, p.age_secs + since)}</time>
          </span>
        </div>
      ) : (
        <p className="m-0 text-[var(--text-2)]">{t["live.nodata"]}</p>
      )}
      <div>
        <div className="mb-1 text-xs text-[var(--text-2)]">{t["live.day"]}</div>
        <Sparkline
          quarters={d.quarters}
          dayStart={d.day_start}
          dayEnd={d.day_end}
          day={d.day}
          now={d.at}
          loc={loc}
        />
      </div>
    </section>
  );
}
