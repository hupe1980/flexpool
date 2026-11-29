// The desk guards fail on planted violations (desk-shell/SR-001, desk-shell/SR-004).
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { describe, expect, it } from "vitest";

const script = resolve(import.meta.dirname, "../scripts/guards.ts");

function plantedDesk(files: Record<string, string>): string {
  const root = mkdtempSync(join(tmpdir(), "desk-guards-"));
  const all: Record<string, string> = {
    "package.json": JSON.stringify({ dependencies: { react: "19.3.1" }, devDependencies: {} }),
    "src/i18n/de.ts": 'export const de = {\n  "a.b": "x",\n} as const;\n',
    "src/i18n/en.ts": 'export const en = {\n  "a.b": "x",\n};\n',
    "src/app/Ok.tsx": "export const Ok = () => null;\n",
    ...files,
  };
  for (const [path, text] of Object.entries(all)) {
    mkdirSync(join(root, path, ".."), { recursive: true });
    writeFileSync(join(root, path), text);
  }
  return root;
}

function run(root: string) {
  const r = spawnSync(process.execPath, [script], {
    env: { ...process.env, FLEXPOOL_DESK_ROOT: root },
    encoding: "utf8",
  });
  return { code: r.status, out: `${r.stdout}${r.stderr}` };
}

describe("desk guards", () => {
  it("pass a clean desk", () => {
    expect(run(plantedDesk({})).code).toBe(0);
  });

  it("desk-shell/SR-001: fail on raw HTML or eval in the sources", () => {
    const r = run(
      plantedDesk({
        "src/app/Bad.tsx":
          "export const B = () => <div dangerouslySetInnerHTML={{ __html: x }} />;\n",
        "src/app/Worse.ts": "el.innerHTML = text;\neval(code);\n",
      }),
    );
    expect(r.code).toBe(1);
    expect(r.out).toMatch(/Bad\.tsx:1/);
    expect(r.out).toMatch(/Worse\.ts:1/);
    expect(r.out).toMatch(/Worse\.ts:2/);
  });

  it("desk-shell/SR-004: fail on a dependency that is not pinned exactly", () => {
    const r = run(
      plantedDesk({
        "package.json": JSON.stringify({
          dependencies: { react: "^19.3.1" },
          devDependencies: { vite: "~8.3.5" },
        }),
      }),
    );
    expect(r.code).toBe(1);
    expect(r.out).toContain("react@^19.3.1 is not an exact version");
    expect(r.out).toContain("vite@~8.3.5 is not an exact version");
  });

  it("fail on a catalogue key missing in English", () => {
    const r = run(plantedDesk({ "src/i18n/en.ts": "export const en = {};\n" }));
    expect(r.code).toBe(1);
    expect(r.out).toContain('"a.b" has no English text');
  });
});

describe("literal text guard", () => {
  it("fails on literal words in JSX text and user-facing attributes", () => {
    const r = run(
      plantedDesk({
        "src/app/Literal.tsx":
          'export const L = () => <nav aria-label="Main"><p>Hello world</p><span>{t.ok}</span></nav>;\n',
      }),
    );
    expect(r.code).toBe(1);
    expect(r.out).toContain('literal aria-label="Main"');
    expect(r.out).toContain('literal text "Hello world"');
  });
});
