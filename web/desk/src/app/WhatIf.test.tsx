// Was wäre wenn … (036): the sentence names the asked unit and the day's euros; the strip shows
// the change per unit and says the largest in words. Numbers come from the server; the desk only
// words them.
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { WhatIfView } from "../data/schema.ts";
import { de } from "../i18n/de.ts";
import { en } from "../i18n/en.ts";
import { DeltaStrip } from "./DeltaStrip.tsx";
import { verdict } from "./Warum.tsx";

afterEach(cleanup);

const at = "2025-10-02T16:15:00Z";
const units = Array.from({ length: 96 }, (_, i) => ({
  start: new Date(Date.parse("2025-10-01T22:00:00Z") + i * 900_000).toISOString(),
  plan_mw: 0,
  variant_mw: 0,
}));
const answer = (asked: [number, number], plan = 1000, variant = 1120): WhatIfView => ({
  day: "2025-10-02",
  pool: "nord",
  name: "Pool Nord",
  change: "risk:neutral",
  risk: "balanced",
  at: { start: at, plan_mw: asked[0], variant_mw: asked[1] },
  plan: { expected: plan, cvar10: 400 },
  variant: { expected: variant, cvar10: 60 },
  units: units.map((u) =>
    Date.parse(u.start) === Date.parse(at) ? { ...u, plan_mw: asked[0], variant_mw: asked[1] } : u,
  ),
});

describe("the sentence", () => {
  it("contrasts the asked unit and gives the day in euros", () => {
    expect(verdict(en, "en-GB", answer([4, 6]))).toBe(
      "With risk neutral, at 18:15 the pool would sell 6 MW instead of 4 MW; expected revenue +€120.",
    );
    expect(verdict(de, "de-DE", answer([4, -2])).replace(/\u00a0/g, " ")).toBe(
      "Mit Risiko neutral würde der Pool um 18:15 2 MW kaufen statt 4 MW zu verkaufen; erwarteter Erlös +120 €.",
    );
  });

  it("starts to trade where the plan stays idle", () => {
    expect(verdict(en, "en-GB", answer([0, -3]))).toContain(
      "would buy 3 MW instead of staying idle",
    );
    expect(verdict(de, "de-DE", answer([5, 3])).replace(/\u00a0/g, " ")).toContain(
      "würde der Pool um 18:15 3 MW statt 5 MW verkaufen",
    );
  });

  it("says when the asked unit stays and when nothing changes", () => {
    const same = answer([4, 4]);
    same.units[0] = { ...(same.units[0] as (typeof same.units)[number]), variant_mw: 1 };
    expect(verdict(en, "en-GB", same)).toContain("would still sell 4 MW; over the day");
    expect(verdict(de, "de-DE", answer([0, 0], 1000, 1000))).toBe(
      "Risiko neutral ändert nichts an diesem Plan.",
    );
  });
});

describe("the strip", () => {
  it("outlines the asked unit and words the largest change", () => {
    const { container } = render(
      <DeltaStrip t={en} loc="en-GB" units={answer([4, 6]).units} at={at} />,
    );
    expect(container.querySelectorAll("rect:not([data-asked])")).toHaveLength(1);
    expect(container.querySelector("rect[data-asked]")).toBeTruthy();
    expect(screen.getByRole("img").getAttribute("aria-label")).toBe(
      "Change per unit over the day: 1 units differ; the largest, 2 MW, at 18:15.",
    );
  });

  it("says when no unit differs", () => {
    render(<DeltaStrip t={de} loc="de-DE" units={units} at={at} />);
    expect(screen.getByRole("img").getAttribute("aria-label")).toBe("Keine Einheit ist anders.");
  });
});
