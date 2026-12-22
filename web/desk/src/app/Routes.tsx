// Where each pool's Fahrplan goes: the ESS parties (the pool's Bilanzkreis sends, 049), the area, the
// TSO and who transmits it, as text.
import type { PositionView, RouteView } from "../data/schema.ts";
import type { Catalogue } from "../i18n/index.ts";
import { Mark } from "./Status.tsx";

function Route({ t, route }: { t: Catalogue; route: RouteView }) {
  return (
    <>
      {t["book.route.sell"]}{" "}
      <span className="font-mono text-callout text-[var(--text)]">
        {route.balance_group} → {route.counterparty}
      </span>
      {" · "}
      {t["book.route.area"]} <span className="font-mono text-callout">{route.control_area}</span>
      {" · "}
      {t["book.route.tso"]}{" "}
      <span className="font-mono text-callout">
        {route.tso} (AS4 {route.tso_mp_id})
      </span>
      {route.submitter ? (
        <>
          {" · "}
          {t["book.route.submitter"]}{" "}
          <span className="font-mono text-callout text-[var(--text)]">{route.submitter}</span>
        </>
      ) : null}
    </>
  );
}

/**
 * Where each pool's Fahrplan goes: the route frozen at release (014, 028). When the portfolio names
 * another route since, the pool is marked and the new route is shown as the one from the next
 * release: this day stays nominated as released. Text only.
 */
export function Routes({ t, positions }: { t: Catalogue; positions: PositionView[] }) {
  return (
    <section aria-labelledby="book-routes" className="mt-2 flex flex-col gap-1">
      <h3 id="book-routes" className="m-0 text-body font-semibold text-[var(--text-2)]">
        {t["book.routes"]}
      </h3>
      <dl className="m-0 grid grid-cols-[max-content_1fr] gap-x-4 gap-y-1 text-body">
        {positions.map((p) => (
          <div key={p.pool} className="contents">
            <dt className="font-semibold">{p.name}</dt>
            {p.route ? (
              <dd className="m-0 text-[var(--text-2)]">
                <Route t={t} route={p.route} />
                {p.next_route && (
                  <span className="mt-1 flex flex-wrap items-baseline gap-x-2">
                    <span className="rounded-sm bg-[var(--p2-fill)] px-1.5 text-callout font-semibold text-[var(--text)]">
                      <Mark icon="renew" />
                      {t["book.route.changed"]}
                    </span>
                    <span>
                      {t["book.route.next"]}: <Route t={t} route={p.next_route} />
                    </span>
                  </span>
                )}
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
