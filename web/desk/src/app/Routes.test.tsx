// Where each pool's Fahrplan goes, rendered as text (fahrplan/SR-004).
import { render, screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { PositionView, RouteView } from "../data/schema.ts";
import { de } from "../i18n/de.ts";
import { Routes } from "./Routes.tsx";

const position = (name: string, route: RouteView | null): PositionView => ({
  pool: "p",
  name,
  bought_mwh: 0,
  sold_mwh: 0,
  pnl: 0,
  filled: 0,
  orders: 0,
  auctions: [],
  route,
});

const nord: RouteView = {
  sender: "11XFLEXPOOLNORDQ",
  balance_group: "11XFLEXPOOLNORDQ",
  counterparty: "11XFLEXPOOL-TRDF",
  control_area: "10YDE-EON------1",
  tso: "10XDE-EON-NETZ-C",
  tso_mp_id: "9900000000011",
};

describe("Routes", () => {
  it("shows markup in a pool name as text and names a pool without a route", () => {
    const { container } = render(
      <Routes
        t={de}
        positions={[
          position("<img src=x onerror=alert(1)>", {
            sender: "11XFLEXPOOLNORDQ",
            balance_group: "11XFLEXPOOLNORDQ",
            counterparty: "11XFLEXPOOL-TRDF",
            control_area: "10YDE-EON------1",
            tso: "10XDE-EON-NETZ-C",
            tso_mp_id: "9900000000011",
          }),
          position("Pool Süd", null),
        ]}
      />,
    );
    expect(screen.getByText("<img src=x onerror=alert(1)>")).toBeTruthy();
    expect(container.querySelector("img")).toBeNull();
    expect(screen.getByText("11XFLEXPOOLNORDQ → 11XFLEXPOOL-TRDF")).toBeTruthy();
    expect(screen.getByText(de["book.route.none"])).toBeTruthy();
  });

  it("names the service provider that transmits, from the next release when it changed (049)", () => {
    const { container } = render(
      <Routes
        t={de}
        positions={[
          { ...position("Pool Nord", nord), next_route: { ...nord, submitter: "9900000000029" } },
        ]}
      />,
    );
    const view = within(container);
    expect(view.getAllByText(de["book.route.submitter"], { exact: false })).toHaveLength(1);
    expect(view.getByText("9900000000029")).toBeTruthy();
    expect(view.getByText(de["book.route.changed"])).toBeTruthy();
    expect(view.queryByText("Absender", { exact: false })).toBeNull();
  });

  it("marks a route changed since the release and shows the one from the next release (028)", () => {
    const { container } = render(
      <Routes
        t={de}
        positions={[
          {
            ...position("Pool Nord", nord),
            next_route: { ...nord, counterparty: "11XFLEXPOOLSUEDG" },
          },
          position("Pool Süd", nord),
        ]}
      />,
    );
    const view = within(container);
    expect(view.getAllByText(de["book.route.changed"])).toHaveLength(1);
    expect(view.getAllByText("11XFLEXPOOLNORDQ → 11XFLEXPOOL-TRDF")).toHaveLength(2);
    expect(view.getByText("11XFLEXPOOLNORDQ → 11XFLEXPOOLSUEDG")).toBeTruthy();
  });
});
