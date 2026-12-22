// The design lint (the stack's design, "For the people who build it"). Outside the token files
// it fails on a raw colour, a raw duration, an off-ramp font size, weight or tracking, a hidden
// focus ring and a hard-coded aria-label. Everywhere it fails on a `var(--…)` no token file
// defines: Tailwind and the browser drop an unknown one silently. And `tokens.css` never
// redefines a stack token.
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative, resolve } from "node:path";

// FLEXPOOL_DESK_ROOT lets the planted-fixture test point the lint at a temporary desk.
const root = process.env.FLEXPOOL_DESK_ROOT ?? resolve(import.meta.dirname, "..");
const problems: string[] = [];

function walk(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const p = join(dir, name);
    return statSync(p).isDirectory() ? walk(p) : /\.(ts|tsx|css)$/.test(name) ? [p] : [];
  });
}

const definitions = (file: string) =>
  [...readFileSync(join(root, "src/design", file), "utf8").matchAll(/(--[a-z][\w-]*)\s*:/g)].map(
    (m) => m[1] as string,
  );
const stack = new Set(definitions("stack.css"));
const own = definitions("tokens.css");
for (const name of own)
  if (stack.has(name)) problems.push(`src/design/tokens.css: redefines the stack token ${name}`);
const defined = new Set([...stack, ...own]);

const PALETTE =
  "black|white|slate|gray|zinc|neutral|stone|red|orange|amber|yellow|lime|green|emerald|teal|cyan|sky|blue|indigo|violet|purple|fuchsia|pink|rose";
const rules: [RegExp, string][] = [
  [/(?<![\w&-])#[0-9a-fA-F]{3,8}\b/, "a raw colour: use a token"],
  [/\b(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch)\(/, "a raw colour: use a token"],
  [
    new RegExp(
      `(?<![\\w-])(?:bg|text|border|fill|stroke|ring|outline|from|via|to|decoration|shadow|accent|caret|divide)-(?:${PALETTE})(?![\\w-])`,
    ),
    "a Tailwind palette colour: use a token",
  ],
  [/(?<![\w-])(?:duration|delay)-(?:\d|\[)/, "a raw duration: use --dur-fade or --dur-move"],
  [/\b(?:transition|animation)(?:Duration)?\b[^;\n]*?\b\d+(?:\.\d+)?m?s\b/, "a raw duration"],
  [
    /(?<![\w-])text-(?:xs|sm|base|lg|[2-9]?xl|\[\d[^\]]*\])(?![\w-])/,
    "an off-ramp font size: text-caption … text-large-title",
  ],
  [/\bfontSize\b|font-size\s*:/, "a raw font size: use a ramp class"],
  [
    /(?<![\w-])font-(?:thin|extralight|light|medium|bold|extrabold|black)(?![\w-])/,
    "a weight off the ramp: Regular or Semibold only",
  ],
  [/(?<![\w-])(?:tracking-[\w[\]-]+|uppercase)(?![\w-])/, "letter-spacing or all-caps"],
  [
    /(?<![\w-])outline-(?:none|0|hidden)(?![\w-])|outline:\s*(?:none|0)/,
    "the focus ring is never hidden",
  ],
];

const sources = walk(join(root, "src")).filter(
  (f) =>
    !f.includes(".test.") &&
    !f.endsWith("src/data/schema.ts") &&
    !["stack.css", "Icon.tsx", "tokens.css"].some((n) => f.endsWith(`src/design/${n}`)),
);
for (const file of sources) {
  const name = relative(root, file);
  readFileSync(file, "utf8")
    .split("\n")
    .forEach((line, i) => {
      const at = `${name}:${i + 1}`;
      const code = line.trim();
      if (code.startsWith("//") || code.startsWith("*") || code.startsWith("/*")) return;
      for (const [re, why] of rules) if (re.test(line)) problems.push(`${at}: ${why}`);
      for (const m of line.matchAll(/var\((--[a-z][\w-]*)|colour\("(--[a-z][\w-]*)"/g)) {
        const token = m[1] ?? m[2];
        if (token && !defined.has(token)) problems.push(`${at}: ${token} is not a token`);
      }
      // A hard-coded accessible name: a string or template literal with words of its own.
      for (const m of line.matchAll(/\b(?:aria-label|label)=\{\s*(["'`])((?:(?!\1).)*)\1/g)) {
        const words = (m[2] ?? "").replace(/\$\{[^}]*\}/g, "");
        if (/[A-Za-zÄÖÜäöüß]{2,}/.test(words))
          problems.push(`${at}: a hard-coded accessible name — use the catalogue`);
      }
      if (/<Icon\b[^>]*\blabel="[^"]*[A-Za-zÄÖÜäöüß]{2,}/.test(line))
        problems.push(`${at}: a hard-coded icon label — use the catalogue`);
    });
}

if (problems.length > 0) {
  process.stderr.write(
    `✗ design lint: ${problems.length} problem(s)\n${problems.map((p) => `  ${p}`).join("\n")}\n`,
  );
  process.exit(1);
}
process.stdout.write(`✓ design lint (${sources.length} files, ${defined.size} tokens)\n`);
