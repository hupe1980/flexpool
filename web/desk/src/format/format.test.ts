import { describe, expect, it } from "vitest";
import { quality } from "../data/poll.ts";
import { price } from "./number.ts";
import { axisLabel, berlinHourSplits, berlinTime, duration } from "./time.ts";

describe("time", () => {
  it("shows Berlin wall-clock time across DST", () => {
    expect(berlinTime("2025-10-01T10:00:00Z", "de-DE")).toBe("12:00");
    expect(berlinTime("2026-01-14T11:00:00Z", "de-DE")).toBe("12:00");
  });
  it("labels the 92 and 100 quarters of switch days without gap or overlap (US2/AC4)", () => {
    const labels = (startIso: string, n: number) =>
      Array.from({ length: n }, (_, i) =>
        axisLabel(new Date(startIso).getTime() / 1000 + i * 900, "de-DE"),
      );
    const spring = labels("2026-03-28T23:00:00Z", 92);
    expect(spring[8]).toBe("02:00".replace("02", "03")); // 02:00 does not exist: 01:45 → 03:00
    expect(new Set(spring).size).toBe(92);
    const autumn = labels("2026-10-24T22:00:00Z", 100);
    expect(autumn.filter((l) => l === "02:00")).toHaveLength(2); // the repeated hour is shown twice
  });
  it("formats durations", () => {
    expect(duration(117 * 60_000)).toBe("1 h 57 min");
    expect(duration(30_000)).toBe("< 1 min");
  });
});

describe("axis splits", () => {
  it("are whole Berlin hours every 3 h, also across DST", () => {
    const day = (iso: string) => new Date(iso).getTime() / 1000;
    const labels = (a: string, b: string) =>
      berlinHourSplits(day(a), day(b)).map((s) => axisLabel(s, "de-DE"));
    expect(labels("2025-10-01T22:00:00Z", "2025-10-02T22:00:00Z")).toEqual([
      "00:00",
      "03:00",
      "06:00",
      "09:00",
      "12:00",
      "15:00",
      "18:00",
      "21:00",
      "00:00",
    ]);
    expect(labels("2026-03-28T23:00:00Z", "2026-03-29T22:00:00Z")).toEqual([
      "00:00",
      "03:00",
      "06:00",
      "09:00",
      "12:00",
      "15:00",
      "18:00",
      "21:00",
      "00:00",
    ]);
  });
});

describe("price", () => {
  it("formats the exact decimal without recomputing it", () => {
    expect(price("84.72", "de-DE")).toBe("84,72 €/MWh");
    expect(price("-3.5", "en-GB")).toBe("−3.50 €/MWh");
    expect(price("1234.5", "de-DE")).toBe("1.234,50 €/MWh");
  });
});

describe("quality", () => {
  it("is live when fresh, stale when old or failing, bad when never loaded", () => {
    expect(quality({ failures: 0 }, 0)).toBe("bad");
    expect(quality({ data: 1, fetchedAt: 0, failures: 0 }, 1000)).toBe("live");
    expect(quality({ data: 1, fetchedAt: 0, failures: 0 }, 15_000)).toBe("stale");
    expect(quality({ data: 1, fetchedAt: 0, failures: 1 }, 1000)).toBe("stale");
  });
});
