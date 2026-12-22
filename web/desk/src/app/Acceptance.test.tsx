// The TSO's answer per Bilanzkreis: word, icon and tint; reasons as text; every differing quarter
// (050-train-0-13/SR-008, SR-011).
import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import fixture from "../../fixtures/acceptance.json";
import type { AcceptanceView } from "../data/schema.ts";
import { de } from "../i18n/de.ts";
import { AcceptanceBody } from "./Acceptance.tsx";

const view = fixture as AcceptanceView;

describe("Acceptance", () => {
  it("names a confirmation with differences apart from a plain one and lists the quarter", () => {
    render(<AcceptanceBody t={de} loc="de-DE" a={view} />);
    expect(screen.getByText("Bestätigt")).toBeTruthy();
    expect(screen.getByText("Mit Abweichung bestätigt")).toBeTruthy();
    expect(screen.getByRole("table", { name: "1 Viertelstunde anders bestätigt" })).toBeTruthy();
    expect(screen.getByText("12.900 kW")).toBeTruthy();
    expect(screen.getByText("1 Antwort auf eine frühere Revision")).toBeTruthy();
  });

  it("shows a TSO reason with markup as text and says when nothing was handed over", () => {
    const g = view.groups[0];
    if (!g) throw new Error("the fixture has a group");
    const rejected: AcceptanceView = {
      ...view,
      handed_over: false,
      groups: [
        {
          ...g,
          state: "rejected",
          reasons: [{ code: "A02", text: "<img src=x onerror=alert(1)>" }],
          differences: [],
          superseded: [],
        },
      ],
    };
    const { container } = render(<AcceptanceBody t={de} loc="de-DE" a={rejected} />);
    expect(screen.getByText("Abgelehnt")).toBeTruthy();
    expect(screen.getByText("<img src=x onerror=alert(1)>")).toBeTruthy();
    expect(container.querySelector("img")).toBeNull();
    expect(screen.getByText(de["acceptance.not_handed_over"])).toBeTruthy();
  });

  it("says when no pool has a route", () => {
    render(<AcceptanceBody t={de} loc="de-DE" a={{ ...view, groups: [] }} />);
    expect(screen.getByText(de["acceptance.empty"])).toBeTruthy();
  });
});
