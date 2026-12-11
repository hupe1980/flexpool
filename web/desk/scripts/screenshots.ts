// Screenshots of the desk for the README and the site, taken from a real flexpoold on the
// demo sandbox. Prerequisites: `cargo build -p flexpoold` and `npm run build`
// (`just screenshots` does both) and `cwebp` (libwebp). Writes
// site/static/img/desk-<view>[-dark].<lang>.webp, 1920 px wide.
import { type ChildProcess, spawn, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { chromium } from "playwright";

const repo = resolve(import.meta.dirname, "../../..");
const out = resolve(repo, "site/static/img");
const scratch = mkdtempSync(join(tmpdir(), "flexpool-shots-"));

// Every view in the delivery day: the orders released, the auction cleared, a battery tripped.
const views = ["overview", "plan", "book", "assets", "alarms", "timeline", "integrations"] as const;
const langs = ["en", "de"] as const;
// The hero of the README and the landing page also comes dark.
const dark = ["overview", "plan", "flex", "pq"] as const;

async function freePort(): Promise<number> {
  return new Promise((ok) => {
    const s = createServer().listen(0, "127.0.0.1", () => {
      const port = (s.address() as { port: number }).port;
      s.close(() => ok(port));
    });
  });
}

const port = await freePort();
const url = `http://127.0.0.1:${port}`;
const daemon: ChildProcess = spawn(resolve(repo, "target/debug/flexpoold"), [], {
  env: {
    ...process.env,
    FLEXPOOL_HTTP_LISTEN: `127.0.0.1:${port}`,
    FLEXPOOL_DESK_DIR: resolve(repo, "web/desk/dist"),
    FLEXPOOL_LOG_LEVEL: "warn",
    // The demo: the bundled market day on a test clock, 400 assets in two pools.
    FLEXPOOL_SANDBOX_SCENARIO: resolve(repo, "examples/scenarios/demo.toml"),
    FLEXPOOL_PORTFOLIO_DIR: resolve(repo, "examples/portfolios/demo"),
  },
  stdio: ["ignore", "ignore", "inherit"],
});

try {
  let up = false;
  for (let i = 0; i < 50 && !up; i++) {
    up = await fetch(`${url}/healthz`).then(
      (r) => r.ok,
      () => false,
    );
    if (!up) await new Promise((r) => setTimeout(r, 100));
  }
  if (!up) throw new Error("flexpoold did not start");

  const settle = (ms: number) => new Promise((r) => setTimeout(r, ms));
  const post = async (path: string, body: unknown) => {
    const r = await fetch(`${url}${path}`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(body),
    });
    if (!r.ok) throw new Error(`${path}: ${r.status} ${await r.text()}`);
  };

  mkdirSync(out, { recursive: true });
  const browser = await chromium.launch();
  const shoot = async (views: readonly string[]) => {
    for (const lang of langs) {
      for (const scheme of ["light", "dark"] as const) {
        const page = await browser.newPage({
          viewport: { width: 1440, height: 900 },
          deviceScaleFactor: 2,
          colorScheme: scheme,
        });
        for (const view of views) {
          if (scheme === "dark" && (lang !== "en" || !(dark as readonly string[]).includes(view)))
            continue;
          // Both shots of the book start at the intraday auctions: above them are the releases.
          const at = view === "intraday" ? "book" : view;
          await page.goto(`${url}/?view=${at}${lang === "en" ? "&lang=en" : ""}`);
          await page.getByRole("heading", { level: 1 }).first().waitFor();
          await page.waitForLoadState("networkidle");
          await page.waitForTimeout(1000);
          if (at === "book") {
            if (view === "intraday")
              await page.getByText(/Last 14 days on paper|Letzte 14 Tage auf Papier/).waitFor();
            await page
              .locator("section[aria-labelledby=book-ida]")
              .evaluate((e) => window.scrollTo(0, e.getBoundingClientRect().top - 110));
            await page.waitForTimeout(300);
          }
          const name = `desk-${view}${scheme === "dark" ? "-dark" : ""}.${lang}`;
          const png = join(scratch, `${name}.png`);
          await page.screenshot({ path: png });
          const webp = resolve(out, `${name}.webp`);
          const r = spawnSync("cwebp", [
            "-quiet",
            "-q",
            "82",
            "-resize",
            "1920",
            "0",
            png,
            "-o",
            webp,
          ]);
          if (r.status !== 0) throw new Error(`cwebp ${name}: ${r.error ?? r.stderr}`);
          process.stdout.write(`✓ ${webp.slice(repo.length + 1)}\n`);
        }
        await page.close();
      }
    }
  };

  // The balancing bids before their gates, the paper orders before the day-ahead gate (a person's
  // clicks on the desk).
  await post("/api/v1/book/balancing/release", {});
  await post("/api/v1/book/day-ahead/release", {});
  // IDA1 once the day-ahead results are out.
  await post("/api/v1/sandbox/clock/advance", { to: "2025-10-01T13:00:00+02:00" });
  await post("/api/v1/book/intraday/release", { auction: "ida1" });
  // The grid operator's request arrives; the offer is sent as a person would.
  await post("/api/v1/sandbox/clock/advance", { to: "2025-10-01T16:00:00+02:00" });
  await settle(4000);
  const offers = (await (await fetch(`${url}/api/v1/flex/offers`)).json()) as {
    message_id: string;
  }[];
  for (const o of offers) await post(`/api/v1/flex/offers/${o.message_id}/send`, {});
  await settle(3000);
  // IDA2 open against the IDA1 results, then released; IDA3 in the morning.
  await shoot(["intraday"]);
  await post("/api/v1/book/intraday/release", { auction: "ida2" });
  await post("/api/v1/sandbox/clock/advance", { to: "2025-10-02T09:00:00+02:00" });
  await post("/api/v1/book/intraday/release", { auction: "ida3" });
  // Into the delivery day: positions, the Fahrplan against measured power.
  await post("/api/v1/sandbox/clock/advance", { to: "2025-10-02T19:15:00+02:00" });
  await shoot(views);
  // After delivery the grid operator settles; Flexibilität shows the dispute.
  await post("/api/v1/sandbox/clock/advance", { to: "2025-10-02T20:15:00+02:00" });
  await settle(4000);
  await shoot(["flex"]);
  // Präqualifikation: a rehearsal across the Kiel trip (18:45–19:30) falls short, then one that
  // passes is shown.
  await post("/api/v1/pq/rehearsals", {
    group: "nord-rg1",
    product: "fcr",
    mw: 36,
    start: "2025-10-02T18:30:00+02:00",
  });
  await post("/api/v1/pq/rehearsals", { group: "nord-rg1", product: "fcr", mw: 36 });
  await shoot(["pq"]);
  await browser.close();
} finally {
  daemon.kill();
  rmSync(scratch, { recursive: true, force: true });
}
