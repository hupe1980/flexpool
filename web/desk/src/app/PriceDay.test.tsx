// The Overview's day-ahead tile: the price now, the day's low and high with their Berlin times, and
// no "now" once the clock has left the day.
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { LangContext } from "../i18n/index.ts";
import { PriceDay } from "./PriceDay.tsx";

const prices = [
  { start: "2025-10-01T22:00:00Z", price: "80.10" },
  { start: "2025-10-01T22:15:00Z", price: "-5.25" },
  { start: "2025-10-01T22:30:00Z", price: "141.00" },
  { start: "2025-10-01T22:45:00Z", price: "90.00" },
];
const at = (iso: string) => Date.parse(iso);
const day = (now: string) =>
  render(
    <LangContext.Provider value="en">
      <PriceDay prices={prices} mtuMinutes={15} now={at(now)} loc="en-GB" />
    </LangContext.Provider>,
  );

describe("PriceDay", () => {
  afterEach(cleanup);

  it("names the price now, the low and the high with their times", () => {
    day("2025-10-01T22:40:00Z");
    expect(screen.getByText("141.00 €/MWh", { selector: "span" })).toBeTruthy();
    const range = screen.getByRole("img");
    expect(range.getAttribute("aria-label")).toBe(
      "Low −5.25 €/MWh at 00:15 · high 141.00 €/MWh at 00:30",
    );
  });

  it("says nothing about now outside the day", () => {
    day("2025-10-02T12:00:00Z");
    expect(screen.queryByText(/^Now/)).toBeNull();
    expect(screen.getByText(/Low −5.25 €\/MWh at 00:15/)).toBeTruthy();
  });
});
