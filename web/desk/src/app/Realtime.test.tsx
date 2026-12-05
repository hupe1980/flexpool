// The real-time card draws what flexrtd's reports say: calm while it follows the TSO, an alert
// when a setpoint is missing or the core falls silent, and never a control (033-afrr-loop/SR-002).
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import recorded from "../../fixtures/realtime.json";
import type { RtGroup, RtView } from "../data/schema.ts";
import { de } from "../i18n/de.ts";
import { en } from "../i18n/en.ts";
import { GroupCard, ModeChip, path, silent } from "./Realtime.tsx";

const v = recorded as RtView;
const g = v.groups[0] as RtGroup;
afterEach(cleanup);

describe("the core's freshness", () => {
  it("is silent without a report or past 30 s", () => {
    expect(silent(v)).toBe(false);
    expect(silent({ ...v, core: null })).toBe(true);
    if (!v.core) throw new Error("fixture");
    expect(silent({ ...v, core: { ...v.core, received_s_ago: 31 } })).toBe(true);
  });
});

describe("the chart", () => {
  it("breaks its line where a second is missing", () => {
    expect(path([1, 2, null, 3], (x) => x)).toBe("M0,1.00L1,2.00M3,3.00");
    expect(path([null, null], (x) => x)).toBe("");
  });
});

describe("a reserve group", () => {
  it("following the TSO is calm and says so in words", () => {
    render(<GroupCard t={en} loc="en-GB" group={g} stale={false} />);
    expect(screen.getByText("Following the TSO")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByRole("img").getAttribute("aria-label")).toContain("last 15 minutes");
    expect(screen.getByText(/896 of 900 s/)).toBeTruthy();
  });

  it("with the setpoint missing asks for a call and offers no control", () => {
    render(<GroupCard t={de} loc="de-DE" group={{ ...g, mode: "setpoint-lost" }} stale={false} />);
    expect(screen.getByRole("alert").textContent).toContain("ÜNB anrufen");
    expect(screen.queryByRole("button")).toBeNull();
    expect(screen.queryByRole("textbox")).toBeNull();
  });

  it("under a manual setpoint names who set it and why", () => {
    const manual = {
      ...g,
      mode: "manual",
      manual: { mw: 2, by: "alice", reason: "TSO call 19:10", since: g.since },
    };
    render(<GroupCard t={en} loc="en-GB" group={manual} stale={false} />);
    expect(screen.getByText(/2 MW by alice: “TSO call 19:10”/)).toBeTruthy();
  });

  it("marks every mode with an icon, not colour alone", () => {
    for (const m of ["following", "setpoint-lost", "manual", "no-plan", "off"]) {
      const { container } = render(<ModeChip t={en} mode={m} />);
      expect(container.querySelector("[aria-hidden]")?.textContent).toBeTruthy();
      cleanup();
    }
  });
});
