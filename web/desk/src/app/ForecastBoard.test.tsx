// The board names a best model only when the days can tell (044-real-price-forecasts/SR-005).
import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import fixture from "../../fixtures/board.json";
import type { BoardView } from "../data/schema.ts";
import { de } from "../i18n/de.ts";
import { en } from "../i18n/en.ts";
import { ForecastBoard, verdict } from "./ForecastBoard.tsx";

const board = fixture as BoardView;
const best = (...models: string[]): BoardView => ({
  ...board,
  rows: board.rows.map((r) => ({ ...r, best: models.includes(r.model) })),
});

describe("ForecastBoard", () => {
  afterEach(cleanup);

  it("names every model the days cannot tell apart, and no single best one", () => {
    const tied = best("climatology", "ridge", "ensemble");
    expect(verdict(en, "en-GB", tied)).toBe(
      "These 14 days cannot tell climatology, ridge and ensemble apart: none of them is the best yet.",
    );
    expect(verdict(de, "de-DE", tied)).toBe(
      "Diese 14 Tage können climatology, ridge und ensemble nicht unterscheiden: Noch ist keines davon das beste.",
    );
  });

  it("names one model only when it stands alone, and none without enough days", () => {
    expect(verdict(en, "en-GB", best("ridge"))).toBe(
      "ridge is the most accurate model on these 14 days.",
    );
    expect(verdict(en, "en-GB", best())).toBe(en["fc.verdict.none"]);
  });

  it("marks the set in words, gives each interval in numbers and selects a model", () => {
    const onSelect = vi.fn();
    const b = best("climatology", "ridge");
    render(<ForecastBoard t={en} loc="en-GB" b={b} selected="blend" onSelect={onSelect} />);
    expect(screen.getAllByText(en["fc.best"])).toHaveLength(2);
    const ridge = screen.getByRole("button", { name: "ridge" });
    const row = ridge.closest("tr") as HTMLElement;
    const r = b.rows.find((x) => x.model === "ridge")?.rel_mae;
    expect(within(row).getByText(`${r?.low?.toFixed(2)}–${r?.high?.toFixed(2)}`)).toBeTruthy();
    ridge.click();
    expect(onSelect).toHaveBeenCalledWith("ridge");
    // The reference is compared with nothing: no interval, no p-value.
    const ref = screen.getByRole("button", { name: b.reference }).closest("tr") as HTMLElement;
    expect(within(ref).queryByText(/–/)).toBeNull();
  });

  it("shows a model without a scored day as such", () => {
    const [first, ...rest] = board.rows;
    if (!first) throw new Error("fixture has rows");
    const empty = {
      ...first,
      model: "late",
      best: false,
      days: 0,
      rel_mae: null,
      rel_wis: null,
      scores: null,
      elo: null,
      p_value: null,
      mcs: null,
      calibration: null,
      daily: [],
    };
    render(
      <ForecastBoard
        t={en}
        loc="en-GB"
        b={{ ...board, rows: [...rest, empty] }}
        selected="late"
        onSelect={() => {}}
      />,
    );
    const row = screen.getByRole("button", { name: "late" }).closest("tr") as HTMLElement;
    expect(within(row).getAllByText(en.none).length).toBeGreaterThan(5);
    expect(within(row).getByText("0 of 14 days")).toBeTruthy();
  });
});
