// The PQ view draws the server's verdict: nine phases from two directions, the first failure in
// words, the evidence per rehearsal, and the portfolio against the KRITIS thresholds (032).
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import groups from "../../fixtures/pq-groups.json";
import recorded from "../../fixtures/pq-rehearsal.json";
import type { GroupsView, KritisView, RehearsalView } from "../data/schema.ts";
import { berlinLocal } from "../format/time.ts";
import { en } from "../i18n/en.ts";
import { Kritis, Result } from "./Pq.tsx";
import { envelope, failureText, phases } from "./pqModel.ts";

const r = recorded as RehearsalView;
const kritis = (groups as GroupsView).kritis as KritisView;
afterEach(cleanup);

describe("the programme", () => {
  it("has nine phases of 900 s, R A+ R A+ R A− R A− R, holding ∓P", () => {
    const ps = phases(r);
    expect(ps.map((p) => p.phase)).toEqual([1, 2, 3, 4, 5, 6, 7, 8, 9]);
    expect(ps.map((p) => p.to - p.from)).toEqual(Array(9).fill(900));
    expect(ps.map((p) => Math.sign(Math.round(p.setpoint)))).toEqual([0, 1, 0, 1, 0, -1, 0, -1, 0]);
    expect(ps[1]?.setpoint).toBeCloseTo(36, 1);
  });

  it("shows phase 5 failed when either direction failed it", () => {
    const neg = r.directions[1];
    if (!neg) throw new Error("fixture");
    const failed: RehearsalView = {
      ...r,
      directions: [
        r.directions[0] as RehearsalView["directions"][0],
        { ...neg, phases: neg.phases.map((p) => (p.phase === 5 ? { ...p, passed: false } : p)) },
      ],
    };
    expect(phases(failed)[4]?.passed).toBe(false);
    expect(phases(r)[4]?.passed).toBe(true);
  });
});

describe("the envelope", () => {
  it("keeps a one-second spike at any zoom", () => {
    const v = Array(900).fill(1);
    v[431] = 9;
    const e = envelope(v, 0, 900, 30);
    expect(e).toHaveLength(30);
    expect(Math.max(...e.map((b) => b.max))).toBe(9);
    expect(envelope(v, 0, 900, 900)).toHaveLength(900);
  });
});

describe("the first failure in words", () => {
  it("names the phase, its direction and the numbers", () => {
    expect(
      failureText(
        en,
        { phase: 6, direction: "negative", check: "outside", value: 42, limit: 0 },
        "en-GB",
      ),
    ).toBe("Phase 6 (A−, negative): 42 seconds outside the acceptable band; none are allowed.");
    expect(failureText(en, { check: "claimed-power", value: 30.5, limit: 36 }, "en-GB")).toBe(
      "Proven 30.5 MW of the 36 MW claimed.",
    );
    expect(failureText(en, { check: "fcr-power", value: 45, limit: 50 }, "en-GB")).toContain(
      "50 MW",
    );
  });
});

describe("the result", () => {
  it("shows the verdict, both directions, the chart, storage and the evidence links", () => {
    render(<Result t={en} loc="en-GB" r={r} />);
    expect(screen.getByRole("heading", { name: /Passed: FCR 36 MW/ })).toBeTruthy();
    expect(screen.getByRole("img", { name: /Double peak FCR 36 MW/ })).toBeTruthy();
    const table = screen.getByRole("table", { name: "The nine phases" });
    expect(table.querySelectorAll("tbody tr")).toHaveLength(9);
    expect(screen.getByText("FCR power (1.25 × P)")).toBeTruthy();
    const csv = screen.getByRole("link", { name: /Seconds \(CSV\)/ });
    expect(csv.getAttribute("href")).toBe(`/api/v1/pq/rehearsals/${r.seq}/evidence.csv`);
    // Per technical unit, never per asset (032-pq-evidence/SR-004): no asset id reaches the page.
    expect(document.body.textContent).not.toMatch(/bess-(hamburg|kiel|sued)-\d|home-/);
    expect(JSON.stringify(recorded)).not.toMatch(/bess-(hamburg|kiel|sued)-\d|home-/);
    // A mean that rounds to nothing is 0, never -0.
    expect(document.body.textContent).not.toContain("-0 MW");
  });

  it("zooms into a phase and back", () => {
    render(<Result t={en} loc="en-GB" r={r} />);
    fireEvent.click(screen.getByRole("button", { name: /Zoom into phase 2/ }));
    expect(screen.getByText(/power change 17 s/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /All phases/ }));
    expect(screen.getAllByRole("button", { name: /Zoom into phase/ })).toHaveLength(9);
  });
});

describe("KRITIS", () => {
  it("says when an FCR prequalification puts the portfolio above the threshold", () => {
    render(<Kritis t={en} loc="en-GB" k={kritis} />);
    expect(screen.getByText(/the 36 MW threshold applies, and it is exceeded/)).toBeTruthy();
    expect(screen.getByText(/flexrtd/)).toBeTruthy();
  });

  it("says when it would", () => {
    render(
      <Kritis
        t={en}
        loc="en-GB"
        k={{ ...kritis, fcr_prequalified: false, in_scope: false, in_scope_with_fcr: true }}
      />,
    );
    expect(screen.getByText(/lowers the threshold to 36 MW/)).toBeTruthy();
  });
});

describe("the handover", () => {
  it("names a rehearsal's journal entry in both languages (FR-009)", async () => {
    const { de } = await import("../i18n/de.ts");
    expect(en["ueb.kind.pq-rehearsal"]).toBe("PQ rehearsal");
    expect(de["ueb.kind.pq-rehearsal"]).toBe("PQ-Probelauf");
  });
});

describe("a Berlin wall-clock start", () => {
  it("is an instant in summer and winter, and nothing when invalid", () => {
    expect(berlinLocal("2025-10-01T18:30")).toBe("2025-10-01T16:30:00.000Z");
    expect(berlinLocal("2025-12-01T18:30")).toBe("2025-12-01T17:30:00.000Z");
    expect(berlinLocal("2025-03-30T02:30")).toBeUndefined();
    expect(berlinLocal("nonsense")).toBeUndefined();
  });
});
