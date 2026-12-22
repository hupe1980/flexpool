// The design lint fails on planted violations and passes a clean desk.
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { describe, expect, it } from "vitest";

const script = resolve(import.meta.dirname, "../scripts/design.ts");

function run(files: Record<string, string>) {
  const root = mkdtempSync(join(tmpdir(), "desk-design-"));
  const all: Record<string, string> = {
    "src/design/stack.css": ":root { --text: #000; --accent: #0b6e66; }\n",
    "src/design/tokens.css": ":root { --p1: var(--accent); }\n",
    "src/app/Ok.tsx":
      'export const Ok = () => <p className="text-body text-[var(--p1)]" aria-label={t.x} />;\n',
    ...files,
  };
  for (const [path, text] of Object.entries(all)) {
    mkdirSync(join(root, path, ".."), { recursive: true });
    writeFileSync(join(root, path), text);
  }
  const r = spawnSync(process.execPath, [script], {
    env: { ...process.env, FLEXPOOL_DESK_ROOT: root },
    encoding: "utf8",
  });
  return { code: r.status, out: `${r.stdout}${r.stderr}` };
}

describe("design lint", () => {
  it("passes a clean desk", () => {
    expect(run({}).code).toBe(0);
  });

  it("fails on raw colours, durations, off-ramp type and unknown tokens", () => {
    const r = run({
      "src/app/Bad.tsx": [
        'const a = <p style={{ color: "#ff0000" }} />;',
        'const b = "rgb(0 0 0 / 0.3)";',
        'const c = <p className="bg-black/30 duration-200 text-sm font-bold uppercase" />;',
        'const d = <p className="text-[var(--gone)]" />;',
        'const e = <div tabIndex={-1} className="outline-none" />;',
      ].join("\n"),
    });
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/Bad\.tsx:1: a raw colour/);
    expect(r.out).toMatch(/Bad\.tsx:2: a raw colour/);
    expect(r.out).toMatch(/Bad\.tsx:3: a Tailwind palette colour/);
    expect(r.out).toMatch(/Bad\.tsx:3: a raw duration/);
    expect(r.out).toMatch(/Bad\.tsx:3: an off-ramp font size/);
    expect(r.out).toMatch(/Bad\.tsx:3: a weight off the ramp/);
    expect(r.out).toMatch(/Bad\.tsx:3: letter-spacing or all-caps/);
    expect(r.out).toMatch(/Bad\.tsx:4: --gone is not a token/);
    expect(r.out).toMatch(/Bad\.tsx:5: the focus ring is never hidden/);
  });

  it("fails on a hard-coded accessible name, passes one built from the catalogue", () => {
    const r = run({
      "src/app/Names.tsx": [
        'const a = <button aria-label={"Close"} />;',
        'const b = <Icon name="close" label="Schließen" />;',
        // biome-ignore lint/suspicious/noTemplateCurlyInString: the planted source is a template literal
        "const c = <button aria-label={`${t.zoom} — ${t.ok}`} />;",
      ].join("\n"),
    });
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/Names\.tsx:1: a hard-coded accessible name/);
    expect(r.out).toMatch(/Names\.tsx:2: a hard-coded icon label/);
    expect(r.out).not.toMatch(/Names\.tsx:3/);
  });

  it("fails when tokens.css redefines a stack token", () => {
    const r = run({ "src/design/tokens.css": ":root { --accent: red; }\n" });
    expect(r.code).toBe(1);
    expect(r.out).toContain("redefines the stack token --accent");
  });
});
