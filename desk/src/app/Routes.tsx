// Where each pool's Fahrplan goes: the ESS parties, the area and the TSO, as text.
import type { PositionView } from "../data/schema.ts";
import type { Catalogue } from "../i18n/index.ts";

/** Where each pool's Fahrplan goes: the ESS parties, the area and the TSO (014). Text only. */
export function Routes({ t, positions }: { t: Catalogue; positions: PositionView[] }) {
  return (
    <section aria-labelledby="book-routes" className="mt-2 flex flex-col gap-1">
      <h3 id="book-routes" className="m-0 text-sm font-semibold text-[var(--text-2)]">
        {t["book.routes"]}
      </h3>
      <dl className="m-0 grid grid-cols-[max-content_1fr] gap-x-4 gap-y-1 text-sm">
        {positions.map((p) => (
          <div key={p.pool} className="contents">
            <dt className="font-medium">{p.name}</dt>
            {p.route ? (
              <dd className="m-0 text-[var(--text-2)]">
                {t["book.route.sell"]}{" "}
                <span className="font-mono text-xs text-[var(--text)]">
                  {p.route.balance_group} → {p.route.counterparty}
                </span>
                {" · "}
                {t["book.route.area"]}{" "}
                <span className="font-mono text-xs">{p.route.control_area}</span>
                {" · "}
                {t["book.route.tso"]}{" "}
                <span className="font-mono text-xs">
                  {p.route.tso} (AS4 {p.route.tso_mp_id})
                </span>
              </dd>
            ) : (
              <dd className="m-0 text-[var(--p2)]">{t["book.route.none"]}</dd>
            )}
          </div>
        ))}
      </dl>
    </section>
  );
}
