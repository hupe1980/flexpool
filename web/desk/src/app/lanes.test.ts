import { describe, expect, it } from "vitest";
import { reservedPerUnit, reserveSummary, socSummary } from "./lanes.ts";

const q = (h: number, m = 0) =>
  `2025-10-02T${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}:00Z`;
const block = (from: number, to: number, fcr: number, pos: number, neg: number) => ({
  start: q(from),
  end: q(to),
  fcr_mw: fcr,
  afrr_pos_mw: pos,
  afrr_neg_mw: neg,
});

describe("reservedPerUnit (043 FR-001)", () => {
  it("gives each unit its block's MW, nothing outside a block", () => {
    const steps = [q(3, 45), q(4), q(7, 45), q(8)].map((start) => ({ start }));
    const h = reservedPerUnit(steps, [block(4, 8, 2, 10, 5)], 45);
    expect(h.up).toEqual([0, 12, 12, 0]);
    expect(h.down).toEqual([0, 7, 7, 0]);
  });
  it("clamps to the rated power", () => {
    const h = reservedPerUnit([{ start: q(4) }], [block(4, 8, 30, 30, 0)], 45);
    expect(h.up).toEqual([45]);
  });
});

describe("reserveSummary (043 FR-002)", () => {
  it("is null without reserve", () => {
    expect(reserveSummary([])).toBeNull();
    expect(reserveSummary([block(4, 8, 0, 0, 0)])).toBeNull();
  });
  it("lists each stretch, merging adjacent blocks of the same MW, never bridging a gap", () => {
    const s = reserveSummary([
      block(4, 8, 0, 10, 24),
      block(8, 12, 0, 10, 12),
      block(16, 20, 0, 10, 24),
    ]);
    expect(s?.up).toEqual([
      { mw: 10, from: q(4), to: q(12) },
      { mw: 10, from: q(16), to: q(20) },
    ]);
    expect(s?.down).toEqual([
      { mw: 24, from: q(4), to: q(8) },
      { mw: 12, from: q(8), to: q(12) },
      { mw: 24, from: q(16), to: q(20) },
    ]);
  });
});

describe("socSummary (043 FR-003)", () => {
  it("finds the first lowest and highest charge", () => {
    const s = socSummary([
      { start: q(0), soc_percent: 50 },
      { start: q(1), soc_percent: 10 },
      { start: q(2), soc_percent: 90 },
      { start: q(3), soc_percent: 10 },
    ]);
    expect(s).toEqual({ min: 10, minAt: q(1), max: 90, maxAt: q(2) });
  });
  it("is null for an empty day", () => expect(socSummary([])).toBeNull());
});
