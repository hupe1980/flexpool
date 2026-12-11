// The intraday card shows the server's re-plan per auction: gain per pool, a kept pool, the checks
// on the position after it, the record on paper, and a release only while the gate is open
// (030-intraday-auction/SR-001, 045-intraday-auctions/SR-004, 045-intraday-auctions/SR-007).
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import book from "../../fixtures/book.json";
import backtest from "../../fixtures/intraday-backtest.json";
import { api } from "../data/api.ts";
import type { IdaView } from "../data/schema.ts";
import { en } from "../i18n/en.ts";
import { checkLabel } from "./Checks.tsx";
import { current, Ida, reference, stateOf } from "./Ida.tsx";

const [first, second, third] = book.intraday as [IdaView, IdaView, IdaView];
const orders = first.pools.reduce((n, p) => n + p.orders, 0);
const card = (...auctions: IdaView[]) =>
  render(
    <Ida
      t={en}
      loc="en-GB"
      day="2025-10-02"
      model="ensemble"
      risk="balanced"
      auctions={auctions}
      onChanged={() => {}}
    />,
  );
const release = {
  at: "2025-10-01T11:00:00Z",
  by: "alice",
  digest: "53f8",
  orders: 49,
  mwh: 269.1,
  buy_eur: 13614.02,
};

describe("Ida", () => {
  beforeEach(() => {
    vi.spyOn(api, "intradayBacktest").mockResolvedValue({ ok: true, data: backtest });
  });
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("opens on the auction with an open gate and offers its re-plan", () => {
    card(first, second, third);
    expect(screen.getByRole("button", { name: /^IDA1/, expanded: true })).toBeTruthy();
    expect(screen.getByText(en["ida.checks"]("IDA1"))).toBeTruthy();
    expect(screen.getByText(en["ida.check.order-size"])).toBeTruthy();
    const button = screen.getByRole("button", { name: en["ida.release"](orders, "IDA1") });
    expect((button as HTMLButtonElement).disabled).toBe(false);
    expect(screen.getAllByRole("row")).toHaveLength(3);
  });

  it("releases the auction it shows", () => {
    const send = vi
      .spyOn(api, "releaseIda")
      .mockResolvedValue({ ok: false, problem: { status: 409, title: "closed", code: "x" } });
    card({ ...first, state: "closed" }, { ...first, auction: "ida2" }, third);
    fireEvent.click(screen.getByRole("button", { name: en["ida.release"](orders, "IDA2") }));
    expect(send).toHaveBeenCalledWith("2025-10-02", "ida2");
  });

  it("shows what a later auction waits for, and from when it delivers", () => {
    card(first, second, third);
    fireEvent.click(screen.getByRole("button", { name: /^IDA3/ }));
    expect(screen.getByText(/Once the IDA2 results are out/)).toBeTruthy();
    expect(screen.getByText(/Trades deliveries from 12:00/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Release/ })).toBeNull();
  });

  it("shows what the auction earned on paper next to what it promised", async () => {
    card(first, second, third);
    expect(await screen.findByText(/Last 14 days on paper: .*20,766.* earned/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /^IDA2/ }));
    expect(screen.getByText(/9,056.* earned, .*23,417.* expected/)).toBeTruthy();
  });

  it("says when there is no record to show", async () => {
    vi.spyOn(api, "intradayBacktest").mockResolvedValue({
      ok: true,
      data: { ...backtest, days: [], auctions: [] },
    });
    card(first, second, third);
    expect(await screen.findByText(en["ida.record.none"])).toBeTruthy();
  });

  it("says a pool below the threshold keeps its position", () => {
    const [pool, ...rest] = first.pools;
    if (!pool) throw new Error("fixture has pools");
    card({ ...first, pools: [{ ...pool, kept: true, orders: 0, mwh: 0 }, ...rest] });
    expect(screen.getByText(en["ida.kept"])).toBeTruthy();
  });

  it("offers no release after the gate and shows a withdrawn release", () => {
    card({
      ...first,
      state: "closed",
      can_release: false,
      release: { ...release, withdrawn_at: "2025-10-01T11:30:00Z", withdrawn_by: "bob" },
    });
    fireEvent.click(screen.getByRole("button", { name: /^IDA1/ }));
    expect(screen.queryByRole("button", { name: /Release/ })).toBeNull();
    expect(screen.queryByText(en["ida.checks"]("IDA1"))).toBeNull();
    expect(screen.getByText(/Withdrawn by bob/)).toBeTruthy();
  });

  it("folds to its steps once the auctions are over, and opens one on demand", () => {
    const closed = { ...first, state: "closed", can_release: false } as IdaView;
    card(closed);
    expect(screen.queryByRole("table")).toBeNull();
    const step = screen.getByRole("button", { name: /^IDA1/, expanded: false });
    fireEvent.click(step);
    expect(screen.getByRole("table")).toBeTruthy();
    fireEvent.click(step);
    expect(screen.queryByRole("table")).toBeNull();
  });

  it("says a cancelled auction trades nothing", () => {
    card({ ...first, state: "cancelled", pools: [], checks: [], can_release: false });
    fireEvent.click(screen.getByRole("button", { name: /^IDA1/ }));
    expect(screen.getByText(en["ida.cancelled"]("IDA1"))).toBeTruthy();
    expect(screen.queryByRole("table")).toBeNull();
  });

  it("picks the auction to look at and names where each stands", () => {
    const closed = { ...first, state: "closed" } as IdaView;
    expect(current([closed, second, third])).toBe(second);
    expect(current([closed])).toBeUndefined();
    expect(current([])).toBeUndefined();
    expect(stateOf({ ...closed, release })).toBe("released");
    expect(stateOf({ ...closed, release: { ...release, withdrawn_at: release.at } })).toBe(
      "withdrawn",
    );
    expect(stateOf({ ...closed, state: "cancelled", release })).toBe("cancelled");
  });

  it("names the latest auction that took place as the one it is decided on", () => {
    const gone = { ...first, state: "cancelled" } as IdaView;
    expect(reference([first, second, third], third)).toBe("ida2");
    expect(reference([gone, second, third], second)).toBe("da");
    expect(reference([first, { ...second, state: "unavailable" }, third], third)).toBe("ida1");
  });

  it("names the checks that measure the position after the auction", () => {
    expect(checkLabel(en, "day-buy", "ida")).toBe(en["ida.check.day-buy"]);
    expect(checkLabel(en, "day-buy", "da")).toBe(en["book.check.day-buy"]);
    expect(checkLabel(en, "gate", "ida")).toBe(en["book.check.gate"]);
  });
});
