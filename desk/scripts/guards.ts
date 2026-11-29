// Desk guards: no raw HTML or eval (desk-shell/SR-001), exact dependency pins
// (desk-shell/SR-004), and every German catalogue key in English (FR-004).
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, resolve } from "node:path";

// FLEXPOOL_DESK_ROOT lets the planted-fixture test point the guards at a temporary desk.
const root = process.env.FLEXPOOL_DESK_ROOT ?? resolve(import.meta.dirname, "..");
const problems: string[] = [];

function walk(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const p = join(dir, name);
    return statSync(p).isDirectory() ? walk(p) : /\.(ts|tsx)$/.test(name) ? [p] : [];
  });
}

const forbidden = [
  /dangerouslySetInnerHTML/,
  /\.innerHTML\s*=/,
  /\.outerHTML\s*=/,
  /\beval\s*\(/,
  /new Function\s*\(/,
];
for (const file of walk(join(root, "src"))) {
  if (file.endsWith(".test.ts") || file.endsWith(".test.tsx")) continue;
  readFileSync(file, "utf8")
    .split("\n")
    .forEach((line, i) => {
      for (const re of forbidden)
        if (re.test(line)) problems.push(`${file}:${i + 1}: ${re} renders or runs raw text`);
    });
}

// Visible text comes from the catalogues (FR-004): no literal words in JSX text or in
// user-facing attributes. Identifier names that are the same in every language are allowed.
const ALLOWED = new Set(["MaLo", "SR-ID", "TR-ID"]);
const jsxText = /(?<!=)>([^<>{}`]*[A-Za-zÄÖÜäöüß]{2,}[^<>{}`]*)</g;
const attr = /\b(aria-label|placeholder|title|alt)="([^"]*[A-Za-zÄÖÜäöüß]{2,}[^"]*)"/g;
for (const file of walk(join(root, "src")).filter(
  (f) => f.endsWith(".tsx") && !f.includes(".test."),
)) {
  readFileSync(file, "utf8")
    .split("\n")
    .forEach((line, i) => {
      if (line.trim().startsWith("//") || line.trim().startsWith("{/*")) return;
      for (const m of line.matchAll(jsxText)) {
        const text = (m[1] ?? "").trim();
        if (text && !ALLOWED.has(text) && !/=>|&&|\|\||\?\s/.test(text))
          problems.push(`${file}:${i + 1}: literal text "${text}" — use the catalogue`);
      }
      for (const m of line.matchAll(attr))
        problems.push(`${file}:${i + 1}: literal ${m[1]}="${m[2]}" — use the catalogue`);
    });
}

const pkg = JSON.parse(readFileSync(join(root, "package.json"), "utf8"));
for (const [name, version] of Object.entries({ ...pkg.dependencies, ...pkg.devDependencies })) {
  if (!/^\d+\.\d+\.\d+$/.test(String(version)))
    problems.push(`package.json: ${name}@${version} is not an exact version`);
}

const keys = (file: string) =>
  [...readFileSync(join(root, "src/i18n", file), "utf8").matchAll(/^\s*"?([a-z][\w.-]*)"?:/gm)].map(
    (m) => m[1],
  );
const de = new Set(keys("de.ts"));
const en = new Set(keys("en.ts"));
for (const k of de) if (!en.has(k)) problems.push(`i18n: "${k}" has no English text`);
for (const k of en) if (!de.has(k)) problems.push(`i18n: "${k}" exists only in English`);

if (problems.length > 0) {
  process.stderr.write(
    `✗ desk guards: ${problems.length} problem(s)\n${problems.map((p) => `  ${p}`).join("\n")}\n`,
  );
  process.exit(1);
}
process.stdout.write(`✓ desk guards (${de.size} catalogue keys)\n`);
