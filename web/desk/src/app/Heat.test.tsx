// The heat card shows the server's plan of the heat site: the cost with the tank and without it,
// what the tank saves, why the unit runs when it does, and nothing at all without a site (047).
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import fixture from "../../fixtures/heat.json";
import { api } from "../data/api.ts";
import type { HeatPlanView } from "../data/schema.ts";
import { en } from "../i18n/en.ts";
import { configured, Heat, hours, prices } from "./Heat.tsx";

vi.mock("uplot", () => {
  class Plot {
    height = 0;
    setSize() {}
    destroy() {}
    static paths = {};
  }
  return { default: Plot };
});

const heat = fixture as HeatPlanView;
const card = () =>
  render(<Heat t={en} loc="en-GB" day="2025-10-02" model="ensemble" clockNow={undefined} />);

describe("Heat", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("shows both costs, what the tank saves and that demand is met", async () => {
    vi.spyOn(api, "heat").mockResolvedValue({ ok: true, data: heat });
    card();
    await screen.findByRole("heading", { name: /Heat · Nahwärme Nord/ });
    expect(screen.getByText(en["heat.with"])).toBeTruthy();
    expect(screen.getByText(en["heat.without"])).toBeTruthy();
    expect(screen.getByText(en["heat.saves"])).toBeTruthy();
    expect(screen.getByText(/of the cost without it/)).toBeTruthy();
    expect(screen.getByText(/The CHP runs when power is dear/)).toBeTruthy();
    expect(screen.getByText(/Demand met in every interval/)).toBeTruthy();
    expect(screen.getByText(/Priced on the mean of forecast ensemble/)).toBeTruthy();
    expect(screen.getAllByRole("img")).toHaveLength(3);
    // One row per hour, and the header.
    expect(screen.getAllByRole("row")).toHaveLength(25);
  });

  it("says when the tank's standing loss costs more than it earns", async () => {
    vi.spyOn(api, "heat").mockResolvedValue({
      ok: true,
      data: { ...heat, saving_eur: -0.94, saving_share: -0.002 },
    });
    card();
    await screen.findByText(en["heat.costs"]);
    expect(screen.getByText(en["heat.loss"])).toBeTruthy();
  });

  it("stays away without a heat site, and names a refused day", async () => {
    const none = {
      status: 404,
      title: "Not found",
      code: "not-found",
      detail: "no heat site is configured: set heat.site (see /heat/ in the docs)",
    };
    vi.spyOn(api, "heat").mockResolvedValue({ ok: false, problem: none });
    const { container } = card();
    await vi.waitFor(() => expect(api.heat).toHaveBeenCalled());
    expect(container.textContent).toBe("");
    cleanup();
    const short = {
      status: 409,
      title: "Conflict",
      code: "conflict",
      detail: "the site cannot meet its heat demand: interval 41 needs 0.800 MW more",
    };
    vi.spyOn(api, "heat").mockResolvedValue({ ok: false, problem: short });
    card();
    await screen.findByText(/interval 41/);
  });

  it("explains from the plan's own numbers", () => {
    expect(configured(undefined)).toBe(true);
    expect(
      configured({
        status: 404,
        title: "",
        code: "not-found",
        detail: "no heat demand for 2025-10-02",
      }),
    ).toBe(true);
    const { run, day } = prices(heat);
    expect(run).toBeGreaterThan(day);
    const rows = hours(heat);
    expect(rows).toHaveLength(24);
    expect(rows.at(-1)?.tank).toBe(heat.intervals.at(-1)?.tank_mwh);
  });

  it("finds the price a heat pump ran at, though it draws power", () => {
    // A heat pump's electric power comes negative: it runs in the cheap intervals.
    const pump = {
      ...heat,
      intervals: heat.intervals.map((i) => ({ ...i, electric_mw: -i.electric_mw })),
    };
    const { run } = prices(pump);
    expect(run).toBe(prices(heat).run);
  });
});
