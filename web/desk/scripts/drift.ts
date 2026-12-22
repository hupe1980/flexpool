// Report drift between the stack's design files copied here and the umbrella's originals
// (PROVENANCE.md). Each copy must start with the stack's stamp line. Reports a difference, never
// fails on one: adopting a new stack design is a decision, not an automatic merge. The umbrella
// checkout is `../open-utility-stack` beside this repository, or FLEXPOOL_UMBRELLA.
import { existsSync, readFileSync } from "node:fs";
import { resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const umbrella = process.env.FLEXPOOL_UMBRELLA ?? resolve(root, "../../../open-utility-stack");
const copies: [string, string][] = [
  ["src/design/stack.css", "design/stack.css"],
  ["src/design/Icon.tsx", "design/Icon.tsx"],
];
const stamp = (text: string) => /^(?:\/\*|\/\/) \S+ ([0-9a-f]{12}): generated/.exec(text)?.[1];
let broken = false;
for (const [copy, origin] of copies) {
  const mine = readFileSync(resolve(root, copy), "utf8");
  const own = stamp(mine);
  if (!own) {
    process.stderr.write(`✗ drift: ${copy} carries no stack stamp on its first line\n`);
    broken = true;
    continue;
  }
  const o = resolve(umbrella, origin);
  if (!existsSync(o)) {
    process.stdout.write(`· drift: ${copy} (stamp ${own}) — umbrella checkout absent, skipped\n`);
    continue;
  }
  const theirs = readFileSync(o, "utf8");
  process.stdout.write(
    mine === theirs
      ? `✓ drift: ${copy} matches the stack (stamp ${own})\n`
      : `⚠ drift: ${copy} (stamp ${own}) differs from the stack's ${origin} (stamp ${stamp(theirs) ?? "none"}) — copy it again unchanged, then update PROVENANCE.md\n`,
  );
}
if (broken) process.exit(1);
