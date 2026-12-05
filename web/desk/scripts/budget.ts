// SC-003: the production bundle stays under 200 KB gzipped.
import { readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { gzipSync } from "node:zlib";

const LIMIT = 200 * 1024;
const dir = resolve(import.meta.dirname, "../dist/assets");
const total = readdirSync(dir)
  .filter((f) => /\.(js|css)$/.test(f))
  .reduce((sum, f) => sum + gzipSync(readFileSync(join(dir, f))).length, 0);
const kb = (n: number) => `${(n / 1024).toFixed(1)} KB`;
if (total > LIMIT) {
  process.stderr.write(`✗ bundle ${kb(total)} gzipped exceeds ${kb(LIMIT)}\n`);
  process.exit(1);
}
process.stdout.write(`✓ bundle ${kb(total)} gzipped (budget ${kb(LIMIT)})\n`);
