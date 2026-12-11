// The IDA1 card shows the server's re-plan: gain per pool, a kept pool, the checks on the position
// after it, and a release only while the gate is open (030-intraday-auction/SR-001).
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import book from "../../fixtures/book.json";
import type { IdaView } from "../data/schema.ts";
import { en } from "../i18n/en.ts";
import { checkLabel } from "./Checks.tsx";
import { Ida } from "./Ida.tsx";

const open = book.ida1 as IdaView;
const orders = open.pools.reduce((n, p) => n + p.orders, 0);
const card = (ida: IdaView) =>
  render(<Ida t={en} loc="en-GB" day="2025-10-02" ida={ida} onChanged={() => {}} />);

describe("Ida", () => {
  afterEach(cleanup);

  it("offers the re-plan with its gain and checks while the gate is open", () => {
    card(open);
    expect(screen.getByRole("heading", { name: en["ida.heading"] })).toBeTruthy();
    expect(screen.getByText(en["ida.checks"])).toBeTruthy();
    expect(screen.getByText(en["ida.check.order-size"])).toBeTruthy();
    const button = screen.getByRole("button", { name: en["ida.release"](orders) });
    expect((button as HTMLButtonElement).disabled).toBe(false);
    expect(screen.getAllByRole("row")).toHaveLength(3);
  });

  it("says a pool below the threshold keeps its position", () => {
    const [first, ...rest] = open.pools;
    if (!first) throw new Error("fixture has pools");
    card({ ...open, pools: [{ ...first, kept: true, orders: 0, mwh: 0 }, ...rest] });
    expect(screen.getByText(en["ida.kept"])).toBeTruthy();
  });

  it("offers no release after the gate and shows a withdrawn release", () => {
    card({
      ...open,
      state: "closed",
      can_release: false,
      release: {
        at: "2025-10-01T11:00:00Z",
        by: "alice",
        digest: "53f8",
        orders: 49,
        mwh: 269.1,
        buy_eur: 13614.02,
        withdrawn_at: "2025-10-01T11:30:00Z",
        withdrawn_by: "bob",
      },
    });
    expect(screen.queryByRole("button")).toBeNull();
    expect(screen.queryByText(en["ida.checks"])).toBeNull();
    expect(screen.getByText(/Withdrawn by bob/)).toBeTruthy();
  });

  it("names the checks that measure the position after IDA1", () => {
    expect(checkLabel(en, "day-buy", "ida1")).toBe(en["ida.check.day-buy"]);
    expect(checkLabel(en, "day-buy", "da")).toBe(en["book.check.day-buy"]);
    expect(checkLabel(en, "gate", "ida1")).toBe(en["book.check.gate"]);
  });
});
