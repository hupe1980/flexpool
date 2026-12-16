// The control documentation as Markdown (029-trading-controls/SR-004): values stay inside their code span and cell.
import { describe, expect, it } from "vitest";
import type { ControlsView, ControlView } from "../data/schema.ts";
import { de } from "../i18n/de.ts";
import { en } from "../i18n/en.ts";
import { code, controlName, controlsFilename, controlsMarkdown } from "./Controls.tsx";

const IDS = [
  "plan-parameters",
  "order-size",
  "members",
  "day-buy",
  "price-limits",
  "units",
  "gate",
  "kill-switch",
  "person-release",
  "alarms",
  "paging",
  "journal",
  "decision-record",
  "authentication",
];

const view: ControlsView = {
  version: "0.10.0",
  sandbox: true,
  day: "2026-12-05",
  fingerprint: "sha256:0123456789abcdef",
  algorithm: { models: ["persistence"], risks: ["balanced"], rules: "sha256:feed" },
  controls: [
    {
      id: "paging",
      group: "monitoring",
      status: "gap",
      settings: [{ key: "alarms.webhooks", value: "not set" }],
      evidence: [],
    },
    {
      id: "authentication",
      group: "access",
      status: "in-force",
      settings: [{ key: "auth.proxy_user_header", value: "x-user|`evil`\n| injected |" }],
      evidence: ["sr_001_remote_requests_need_a_valid_token"],
    },
  ],
};

/** The cells of one GFM table row, splitting on unescaped pipes only. */
const cells = (row: string) =>
  row
    .slice(1, -1)
    .split(/(?<!\\)\|/)
    .map((c) => c.trim());

describe("code", () => {
  it("keeps pipes and backticks inside one span", () => {
    expect(code("a|b")).toBe("`a\\|b`");
    expect(code("x``y")).toBe("```x``y```");
    expect(code("`edge`")).toBe("`` `edge` ``");
    expect(code("two\nlines")).toBe("`two lines`");
  });
});

describe("controlsMarkdown", () => {
  it("keeps every table row at its four columns, whatever a value holds", () => {
    const md = controlsMarkdown(en, view, "05/12/2026, 10:00");
    const rows = md.split("\n").filter((l) => l.startsWith("|"));
    expect(rows.length).toBe(6);
    for (const r of rows) expect(cells(r)).toHaveLength(4);
    expect(md).toContain("``x-user\\|`evil` \\| injected \\|``");
    expect(md).not.toMatch(/^\| injected/m);
  });
  it("puts gaps first with what closes them, and the fingerprint and sandbox note", () => {
    const md = controlsMarkdown(de, view, "05.12.2026, 10:00");
    expect(md.indexOf("## Lücken")).toBeLessThan(md.indexOf("Kontrollen in Kraft"));
    expect(md).toContain("alarms.webhooks und alarms.webhook_secret setzen.");
    expect(md).toContain("`sha256:0123456789abcdef`");
    expect(md).toContain(de["controls.sandbox"]);
    expect(md.startsWith("# Handelskontrollen — flexpool 0.10.0")).toBe(true);
  });
  it("names the file after the fingerprint", () => {
    expect(controlsFilename(view)).toBe("flexpool-controls-01234567.md");
  });
});

describe("every control", () => {
  it("has a name, a description and a group in both languages", () => {
    for (const t of [de, en]) {
      for (const id of IDS) {
        const c: ControlView = {
          id,
          group: "records",
          status: "in-force",
          settings: [],
          evidence: [],
        };
        expect(controlName(t, c)).not.toBe(id);
        expect((t as Record<string, unknown>)[`controls.${id}.what`]).toBeTypeOf("string");
      }
      for (const g of [
        "algorithm",
        "pre-trade",
        "kill-switch",
        "release",
        "monitoring",
        "records",
        "access",
      ]) {
        expect((t as Record<string, unknown>)[`controls.group.${g}`]).toBeTypeOf("string");
      }
    }
  });
});
