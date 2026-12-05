// Quantities arrive as exact decimal strings; they are formatted, never recomputed into decisions.

function group(int: string, loc: string): string {
  // Digits grouped by hand: no float, so no lost digits on large values.
  const sep = loc.startsWith("de") ? "." : ",";
  return int.replace(/\B(?=(\d{3})+(?!\d))/g, sep);
}

/** `84,72 €/MWh` (de) or `84.72 €/MWh` (en), keeping the given decimals (at least two). */
export function price(decimal: string, loc: string, unit = "€/MWh"): string {
  const negative = decimal.startsWith("-");
  const [int = "0", frac = ""] = decimal.replace("-", "").split(".");
  const sep = loc.startsWith("de") ? "," : ".";
  return `${negative ? "−" : ""}${group(int, loc)}${sep}${frac.padEnd(2, "0")} ${unit}`;
}

/** A kW (or kWh) decimal string shown in MW (MWh) with one decimal — display only. */
export function mega(decimal: string, loc: string, unit: "MW" | "MWh"): string {
  const value = Number(decimal) / 1000;
  return `${new Intl.NumberFormat(loc, { minimumFractionDigits: 1, maximumFractionDigits: 1 }).format(value)} ${unit}`;
}

/** A kW decimal string shown in kW, trimmed — display only. */
export function kilo(decimal: string, loc: string, unit: "kW" | "kWh"): string {
  return `${new Intl.NumberFormat(loc, { maximumFractionDigits: 3 }).format(Number(decimal))} ${unit}`;
}

/** A share `0.5` as `50 %`. */
export function percent(decimal: string, loc: string, digits = 2): string {
  return new Intl.NumberFormat(loc, { style: "percent", maximumFractionDigits: digits }).format(
    Number(decimal),
  );
}

/** A measured power in kW (a number from telemetry): kW below 1 MW, MW above — display only. */
export function power(kw: number, loc: string): string {
  const abs = Math.abs(kw);
  if (abs >= 1000)
    return `${new Intl.NumberFormat(loc, { minimumFractionDigits: 1, maximumFractionDigits: 1 }).format(abs / 1000)} MW`;
  return `${new Intl.NumberFormat(loc, { maximumFractionDigits: 1 }).format(abs)} kW`;
}

/** A state of charge `87.3` as `87 %`. */
export function soc(percent: number, loc: string): string {
  return new Intl.NumberFormat(loc, { style: "percent", maximumFractionDigits: 0 }).format(
    percent / 100,
  );
}

/** A planner amount in euros, whole: `10.531 €` — display only (paper figures, never settled). */
export function euros(value: number, loc: string): string {
  return new Intl.NumberFormat(loc, {
    style: "currency",
    currency: "EUR",
    maximumFractionDigits: 0,
  }).format(Math.round(value) === 0 ? 0 : value);
}

/** A difference in euros, whole and signed: `+120 €`, `−340 €`, `0 €` — display only. */
export function signedEuros(value: number, loc: string): string {
  return new Intl.NumberFormat(loc, {
    style: "currency",
    currency: "EUR",
    maximumFractionDigits: 0,
    signDisplay: "exceptZero",
  }).format(Math.round(value) === 0 ? 0 : value);
}

/** A planner number with up to `digits` decimals and a unit — display only. */
export function amount(value: number, loc: string, unit: string, digits = 1): string {
  // `signDisplay: "negative"` prints a value that rounds to zero as 0, never -0.
  const f = new Intl.NumberFormat(loc, { maximumFractionDigits: digits, signDisplay: "negative" });
  return `${f.format(value)} ${unit}`;
}
