// The forecast board: how far each model's error is from the reference's, with the interval the
// scored days leave open, and one sentence on which models those days cannot tell apart. A single
// best model is named only when the confidence set holds one (044-real-price-forecasts/SR-005).
import type { BoardRowView, BoardView, RatioView } from "../data/schema.ts";
import { percent } from "../format/number.ts";
import type { Catalogue } from "../i18n/index.ts";

/** Which models the days cannot tell from the best one, in words. */
export function verdict(t: Catalogue, loc: string, b: BoardView): string {
  const best = b.rows.filter((r) => r.best).map((r) => r.model);
  const [first, second] = best;
  if (first === undefined) return t["fc.verdict.none"];
  if (second === undefined) return t["fc.verdict.one"](first, b.days.length);
  return t["fc.verdict.tied"](new Intl.ListFormat(loc).format(best), b.days.length);
}

type Scale = { lo: number; hi: number };

/** One scale for every row, around the reference at 1. */
function scaleOf(rows: BoardRowView[]): Scale {
  const ratios = rows.flatMap((r) => (r.rel_mae ? [r.rel_mae] : []));
  return {
    lo: Math.min(0.9, ...ratios.map((r) => r.low ?? r.value)),
    hi: Math.max(1.1, ...ratios.map((r) => r.high ?? r.value)),
  };
}

const W = 132;
const H = 20;
const PAD = 6;

/** A dot for the ratio, a line for its 95 % interval, a rule at the reference. The numbers stand
 * beside it, so the drawing itself is hidden from screen readers. */
function Whisker({ r, best, scale }: { r: RatioView; best: boolean; scale: Scale }) {
  const x = (v: number) => PAD + ((v - scale.lo) / (scale.hi - scale.lo)) * (W - 2 * PAD);
  const ink = best ? "var(--accent)" : "var(--text-2)";
  return (
    <svg aria-hidden width={W} height={H} viewBox={`0 0 ${W} ${H}`} className="block">
      <line x1={x(1)} x2={x(1)} y1={0} y2={H} stroke="var(--text-2)" strokeDasharray="2 2" />
      {r.low != null && r.high != null ? (
        <line
          x1={x(r.low)}
          x2={x(r.high)}
          y1={H / 2}
          y2={H / 2}
          stroke={ink}
          strokeWidth={2}
          strokeLinecap="round"
        />
      ) : null}
      <circle
        cx={x(r.value)}
        cy={H / 2}
        r={4}
        fill={best ? ink : "var(--surface)"}
        stroke={ink}
        strokeWidth={2}
      />
    </svg>
  );
}

type Props = {
  t: Catalogue;
  loc: string;
  b: BoardView;
  selected: string;
  onSelect: (m: string) => void;
};

export function ForecastBoard({ t, loc, b, selected, onSelect }: Props) {
  const fixed = (digits: number) => {
    const f = new Intl.NumberFormat(loc, {
      minimumFractionDigits: digits,
      maximumFractionDigits: digits,
    });
    return (v: number | null | undefined) => (v == null ? t.none : f.format(v));
  };
  const [two, one] = [fixed(2), fixed(1)];
  const pct = (v: number | null | undefined) => (v == null ? t.none : percent(String(v), loc, 0));
  const p = (v: number | null | undefined) =>
    v == null ? t.none : v < 0.001 ? `< ${fixed(3)(0.001)}` : fixed(3)(v);
  // Ratings are read as whole points, without grouping: 1157, not 1,157.
  const elo = new Intl.NumberFormat(loc, { useGrouping: false, maximumFractionDigits: 0 });
  const scale = scaleOf(b.rows);
  const cols = [
    ["fc.col.relmae", "fc.help.relmae"],
    ["fc.col.p", "fc.help.p"],
    ["fc.col.relwis", "fc.help.relwis"],
    ["fc.col.c80", "fc.help.c80"],
    ["fc.col.calibration", "fc.help.calibration"],
    ["fc.col.mae", "fc.help.mae"],
    ["fc.col.bias", "fc.help.bias"],
    ["fc.col.elo", "fc.help.elo"],
  ] as const;
  const cell = "px-2 py-1.5 text-right last:pr-3";
  return (
    <section aria-labelledby="board-h" className="flex flex-col gap-2">
      <h2 id="board-h" className="m-0 text-title3 font-semibold">
        {t["fc.board"](b.days.length)}
      </h2>
      <p className="m-0 max-w-3xl">{verdict(t, loc, b)}</p>
      <div className="overflow-x-auto rounded-xl border border-[var(--separator)] bg-[var(--surface)]">
        <table className="w-full border-collapse text-body whitespace-nowrap tabular-nums">
          <thead>
            <tr className="text-left text-[var(--text-2)]">
              <th scope="col" className="px-3 py-2 font-semibold">
                {t["fc.col.model"]}
              </th>
              {cols.map(([k, help], i) => (
                <th
                  key={k}
                  scope="col"
                  title={t[help]}
                  colSpan={i === 0 ? 2 : 1}
                  className={`px-2 py-2 font-semibold last:pr-3 ${i === 0 ? "" : "text-right"}`}
                >
                  {t[k]}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {b.rows.map((r) => {
              const s = r.scores;
              const reference = r.model === b.reference;
              // Too few days to resample leave the interval open: the ratio stands alone.
              const bounded = r.rel_mae?.low != null && r.rel_mae.high != null;
              const interval =
                r.rel_mae && bounded
                  ? t["fc.interval"](two(r.rel_mae.low), two(r.rel_mae.high))
                  : "";
              return (
                <tr
                  key={r.model}
                  className={`border-t border-[var(--separator)] ${r.model === selected ? "bg-[var(--fill)]" : ""}`}
                >
                  <th scope="row" className="px-3 py-1.5 text-left font-semibold">
                    <button
                      type="button"
                      aria-pressed={r.model === selected}
                      onClick={() => onSelect(r.model)}
                      className="text-[var(--accent)]"
                    >
                      {r.model}
                    </button>
                    {[
                      r.best ? t["fc.best"] : "",
                      reference ? t["fc.reference"] : "",
                      r.builtin ? "" : t["fc.external"],
                      r.days < b.days.length ? t["fc.days"](r.days, b.days.length) : "",
                    ]
                      .filter(Boolean)
                      .map((tag) => (
                        <span key={tag} className="ml-2 text-callout text-[var(--text-2)]">
                          {tag}
                        </span>
                      ))}
                  </th>
                  <td className="py-1.5 pl-2" title={interval}>
                    {r.rel_mae && !reference ? (
                      <Whisker r={r.rel_mae} best={r.best} scale={scale} />
                    ) : null}
                  </td>
                  <td className="px-2 py-1.5">
                    <span className="font-semibold">{two(r.rel_mae?.value)}</span>
                    {r.rel_mae && bounded && !reference ? (
                      <span className="ml-1 text-callout text-[var(--text-2)]">
                        {two(r.rel_mae.low)}–{two(r.rel_mae.high)}
                      </span>
                    ) : null}
                  </td>
                  <td className={cell}>{p(r.p_value)}</td>
                  <td className={cell}>{two(r.rel_wis?.value)}</td>
                  <td className={cell}>{pct(s?.coverage80)}</td>
                  <td className={cell}>{pct(r.calibration)}</td>
                  <td className={cell}>{one(s?.mae)}</td>
                  <td className={cell}>
                    {s
                      ? `${s.bias > 0 ? "+" : s.bias < 0 ? "−" : ""}${one(Math.abs(s.bias))}`
                      : t.none}
                  </td>
                  <td className={cell}>
                    {r.elo ? (
                      <span title={t["fc.interval"](elo.format(r.elo.low), elo.format(r.elo.high))}>
                        {elo.format(r.elo.rating)}
                        {r.elo.provisional ? (
                          <span className="ml-1 text-callout text-[var(--p2)]">
                            {t["fc.provisional"]}
                          </span>
                        ) : null}
                      </span>
                    ) : (
                      t.none
                    )}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
      <p className="m-0 max-w-3xl text-callout text-[var(--text-2)]">
        {t["fc.board.hint"](b.cutoff_minutes, b.reference)}
      </p>
    </section>
  );
}
