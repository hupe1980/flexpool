// The balancing card shows the server's capacity bids per pool and 4-hour block, why a pool offers
// nothing, the checks, and a release only while a gate is open (031-balancing-bids/SR-001).
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import book from "../../fixtures/book.json";
import type { BalancingView } from "../data/schema.ts";
import { en } from "../i18n/en.ts";
import { Balancing } from "./Balancing.tsx";
import { checkLabel, checkText } from "./Checks.tsx";

const released = book.balancing as BalancingView;
const card = (bal: BalancingView) =>
  render(
    <Balancing
      t={en}
      loc="en-GB"
      day="2025-10-02"
      model="blend"
      risk="balanced"
      bal={bal}
      onChanged={() => {}}
    />,
  );
// Before the gates and the results: nothing released, no awards.
const open: BalancingView = {
  ...released,
  state: "open",
  fcr_open: true,
  afrr_open: true,
  can_release: true,
  checks: [
    { id: "reserve-power", passed: true, value: 25, limit: 25, detail: "N-1" },
    { id: "fcr-share", passed: true, value: 17, limit: 36, detail: "80 %" },
    { id: "gate", passed: true, value: 3600, limit: 0, detail: "2025-10-01T07:00:00Z" },
  ],
  awarded_eur: null,
  release: null,
  pools: released.pools.map((p) => ({
    ...p,
    awarded_eur: null,
    blocks: p.blocks.map((b) => ({ ...b, bids: b.bids.map((x) => ({ ...x, award: null })) })),
  })),
};

describe("Balancing", () => {
  afterEach(cleanup);

  it("offers the bids per product and block with their checks while a gate is open", () => {
    card(open);
    expect(screen.getByRole("heading", { name: en["bal.heading"] })).toBeTruthy();
    expect(screen.getByText(en["bal.checks"])).toBeTruthy();
    expect(screen.getByText(en["book.check.reserve-power"])).toBeTruthy();
    // Header plus FCR, aFRR⁺, aFRR⁻.
    expect(screen.getAllByRole("row")).toHaveLength(4);
    expect(screen.getByRole("rowheader", { name: "aFRR⁻" })).toBeTruthy();
    const button = screen.getByRole("button", { name: en["bal.release"]("FCR, aFRR") });
    expect((button as HTMLButtonElement).disabled).toBe(false);
    expect(
      screen.getByText(/Pool Süd: no balancing reserve — without the reserve group/),
    ).toBeTruthy();
  });

  it("after the results shows the awards and offers no release", () => {
    card(released);
    expect(screen.queryByRole("button", { name: /Release bids/ })).toBeNull();
    expect(screen.queryByText(en["bal.checks"])).toBeNull();
    expect(screen.getAllByText(/^awarded, /).length).toBeGreaterThan(0);
    expect(screen.getAllByText(/^cleared at /).length).toBeGreaterThan(0);
    expect(screen.getByText(/^Released by local@127\.0\.0\.1 at .*: FCR, aFRR$/)).toBeTruthy();
  });

  it("shows a withdrawn family", () => {
    const r = released.release;
    if (!r) throw new Error("fixture has a release");
    card({
      ...released,
      release: { ...r, withdrawn: [{ family: "afrr", at: "2025-10-01T06:30:00Z", by: "bob" }] },
    });
    expect(screen.getByText(/aFRR withdrawn by bob's halt/)).toBeTruthy();
  });

  it("words the reserve checks in MW against their limit", () => {
    expect(checkLabel(en, "units", "balancing")).toBe(en["bal.check.units"]);
    expect(checkLabel(en, "units", "da")).toBe(en["book.check.units"]);
    expect(
      checkText(
        en,
        { id: "reserve-power", passed: true, value: 25, limit: 25, detail: "N-1" },
        "en-GB",
      ),
    ).toBe("25 MW · limit 25 MW · N-1");
  });
});
