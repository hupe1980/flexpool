// The pre-trade checks as the server computed them: one list for the day-ahead, intraday and balancing releases.
import type { CheckView } from "../data/schema.ts";
import { amount, euros } from "../format/number.ts";
import type { Catalogue } from "../i18n/index.ts";
import { Mark } from "./Status.tsx";

export function checkText(t: Catalogue, c: CheckView, loc: string): string {
  switch (c.id) {
    case "order-size":
      return `${amount(c.value, loc, "MW")} · ${t["book.limit"](c.limit === null || c.limit === undefined ? t["book.limit.rated"] : amount(c.limit, loc, "MW"))}`;
    case "day-buy":
      return c.limit === null || c.limit === undefined
        ? `${euros(c.value, loc)} · ${t["book.limit.none"]}`
        : `${euros(c.value, loc)} · ${t["book.limit"](euros(c.limit, loc))}`;
    case "reserve-power":
    case "fcr-share":
      return `${amount(c.value, loc, "MW", 0)} · ${t["book.limit"](amount(c.limit ?? 0, loc, "MW", 0))}${c.detail ? ` · ${c.detail}` : ""}`;
    case "gate":
      return c.passed
        ? t["book.gate.left"](amount(Math.round(c.value / 60), loc, "min", 0))
        : t["book.gate.closed"];
    case "halt":
      return c.passed ? "" : t["book.halted.short"];
    case "members":
      return c.passed ? "" : `${amount(c.value, loc, "MW")}${c.detail ? ` · ${c.detail}` : ""}`;
    default:
      return `${amount(c.value, loc, "", 0)}${c.detail ? ` · ${c.detail}` : ""}`;
  }
}

export type Auction = "da" | "ida" | "balancing";

/** The label of a check; an intraday auction names the two that measure the position after it. */
export function checkLabel(t: Catalogue, id: string, auction: Auction): string {
  if (auction === "balancing" && id === "units") return t["bal.check.units"];
  if (auction === "ida" && id === "order-size") return t["ida.check.order-size"];
  if (auction === "ida" && id === "day-buy") return t["ida.check.day-buy"];
  return t[`book.check.${id}` as "book.check.gate"] ?? id;
}

export function CheckList({
  t,
  loc,
  checks,
  auction,
  heading,
}: {
  t: Catalogue;
  loc: string;
  checks: CheckView[];
  auction: Auction;
  heading: string;
}) {
  return (
    <div>
      <h3 className="m-0 mb-1 text-body font-semibold">{heading}</h3>
      <ul className="m-0 grid list-none gap-1 p-0 sm:grid-cols-2">
        {checks.map((c) => {
          const text = checkText(t, c, loc);
          return (
            <li key={c.id} className="flex items-baseline gap-2 text-body">
              <span className={c.passed ? "text-[var(--done)]" : "text-[var(--p1)]"}>
                <Mark tone={c.passed ? "done" : "critical"} />
              </span>
              <span>
                <span className="font-semibold">{checkLabel(t, c.id, auction)}</span>{" "}
                {/* A violation is said in words; a passed check in a long list stays quiet. */}
                <span className={c.passed ? "sr-only" : "font-semibold text-[var(--p1)]"}>
                  {c.passed ? t["book.passed"] : t["book.failed.check"]}
                </span>{" "}
                {text ? <span className="text-[var(--text-2)]">— {text}</span> : null}
              </span>
            </li>
          );
        })}
      </ul>
    </div>
  );
}
