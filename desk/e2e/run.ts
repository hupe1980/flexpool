// End-to-end tests of the desk against real flexpoold processes (Playwright + axe).
// Prerequisites: `cargo build -p flexpoold` and `npm run build` (just desk-e2e does both).
import { type ChildProcess, spawn } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import AxeBuilder from "@axe-core/playwright";
import { type Browser, chromium, type Page } from "playwright";

const repo = resolve(import.meta.dirname, "../..");
const daemonBin = resolve(repo, "target/debug/flexpoold");
const deskDir = resolve(repo, "desk/dist");

type Daemon = { url: string; proc: ChildProcess };

async function freePort(): Promise<number> {
  return new Promise((ok) => {
    const s = createServer().listen(0, "127.0.0.1", () => {
      const port = (s.address() as { port: number }).port;
      s.close(() => ok(port));
    });
  });
}

async function startDaemon(scenario?: string, portfolio?: string): Promise<Daemon> {
  const port = await freePort();
  const env: Record<string, string> = {
    ...process.env,
    FLEXPOOL_HTTP_LISTEN: `127.0.0.1:${port}`,
    FLEXPOOL_DESK_DIR: deskDir,
    FLEXPOOL_LOG_LEVEL: "warn",
  } as Record<string, string>;
  if (scenario) env.FLEXPOOL_SANDBOX_SCENARIO = scenario;
  if (portfolio) env.FLEXPOOL_PORTFOLIO_DIR = portfolio;
  const proc = spawn(daemonBin, [], {
    env,
    stdio: ["ignore", "ignore", "inherit"],
  });
  const url = `http://127.0.0.1:${port}`;
  for (let i = 0; i < 50; i++) {
    try {
      if ((await fetch(`${url}/healthz`)).ok) return { url, proc };
    } catch {}
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error("flexpoold did not start");
}

function scenarioFile(name: string): string {
  const dir = mkdtempSync(join(tmpdir(), "flexpool-e2e-"));
  const file = join(dir, "s.toml");
  writeFileSync(
    file,
    `name = ${JSON.stringify(name)}\nday = "2025-10-02"\n[market]\nsource = "synthetic"\nseed = 7\n`,
  );
  return file;
}

const results: { name: string; ok: boolean; error?: string }[] = [];
async function test(name: string, fn: () => Promise<void>) {
  try {
    await fn();
    results.push({ name, ok: true });
  } catch (e) {
    results.push({
      name,
      ok: false,
      error: e instanceof Error ? e.message : String(e),
    });
  }
}
function expect(cond: unknown, message: string): asserts cond {
  if (!cond) throw new Error(message);
}

async function axe(page: Page, label: string) {
  for (const scheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    const r = await new AxeBuilder({ page })
      .withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"])
      .analyze();
    expect(
      r.violations.length === 0,
      `axe ${label} (${scheme}): ${r.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`).join("; ")}`,
    );
  }
}

async function openPage(browser: Browser, url: string): Promise<{ page: Page; errors: string[] }> {
  const context = await browser.newContext({
    viewport: { width: 1280, height: 800 },
  });
  const page = await context.newPage();
  const errors: string[] = [];
  page.on("console", (m) => {
    // A 4xx from the API is an answer the desk renders (e.g. 425 not-yet-known), not an error.
    if (
      m.type() === "error" &&
      !/^Failed to load resource: the server responded with a status of 4\d\d/.test(m.text())
    )
      errors.push(m.text());
  });
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("dialog", (d) => {
    errors.push(`dialog: ${d.message()}`);
    void d.dismiss();
  });
  await page.goto(url);
  return { page, errors };
}

const browser = await chromium.launch();
const sandbox = await startDaemon(
  resolve(repo, "scenarios/demo.toml"),
  resolve(repo, "portfolio/demo"),
);
try {
  await test("Lage shows mode, next gate and day-ahead status (US1/AC1, SC-001)", async () => {
    const { page, errors } = await openPage(browser, sandbox.url);
    const opened = Date.now();
    await page.getByText("Day-Ahead-Gate · 12:00").waitFor({ timeout: 5000 });
    expect(await page.getByText("Sandbox").first().isVisible(), "no sandbox badge");
    await page.getByText("Veröffentlichung um 12:57").waitFor({ timeout: 5000 });
    expect(Date.now() - opened < 2500, `Lage facts took ${Date.now() - opened} ms (SC-001)`);
    expect(errors.length === 0, `console: ${errors.join(" | ")}`);
    await axe(page, "Lage before publication");
    await page.close();
  });

  await test("Zeitstrahl: pending, then n n draws 96 prices (US2/AC1–3)", async () => {
    const { page, errors } = await openPage(browser, `${sandbox.url}/?view=timeline`);
    await page.getByText(/Preise werden um 12:57 veröffentlicht/).waitFor({ timeout: 2500 });
    await axe(page, "Zeitstrahl pending");
    await page.keyboard.press("n");
    await page.getByText(/Uhr gestellt: Day-Ahead-Gate/).waitFor();
    await page.keyboard.press("n");
    await page.getByText(/Raster nach Regel da\.mtu/).waitFor({ timeout: 2500 });
    expect((await page.locator("canvas").count()) >= 1, "no chart");
    await axe(page, "Zeitstrahl published");
    expect(errors.length === 0, `console (CSP?): ${errors.join(" | ")}`);
    await page.close();
  });

  await test("Zeitstrahl: the fan before publication, scored after it; models switch (007 US1–US3)", async () => {
    const own = await startDaemon(
      resolve(repo, "scenarios/demo.toml"),
      resolve(repo, "portfolio/demo"),
    );
    try {
      const { page, errors } = await openPage(browser, `${own.url}/?view=timeline`);
      // Before publication: a forecast fan is drawn, no price is.
      await page.getByText(/Prognose blend, erstellt/).waitFor({ timeout: 5000 });
      expect((await page.locator("canvas").count()) >= 1, "no fan before publication");
      await page.getByText(/Bis dahin zeigt der Fächer/).waitFor();
      await axe(page, "Zeitstrahl forecast before publication");
      // After publication: the day is scored against the prices.
      await page.keyboard.press("n");
      await page.getByText(/Uhr gestellt: Day-Ahead-Gate/).waitFor();
      await page.keyboard.press("n");
      await page.getByText(/80-%-Band hielt/).waitFor({ timeout: 5000 });
      // The ladder lists every built-in model, the reference with a skill of zero.
      await page.getByRole("heading", { name: /Prognosegüte der letzten/ }).waitFor();
      for (const m of ["blend", "naive-day", "naive-week"])
        expect(
          await page.getByRole("button", { name: m, exact: true }).isVisible(),
          `no ladder row ${m}`,
        );
      // Switching the model changes the URL and the forecast shown.
      await page.getByRole("button", { name: "naive-day", exact: true }).click();
      await page.getByText(/Prognose naive-day, erstellt/).waitFor();
      expect(page.url().includes("model=naive-day"), `model not in URL: ${page.url()}`);
      await page.reload();
      await page.getByText(/Prognose naive-day, erstellt/).waitFor();
      await axe(page, "Zeitstrahl forecast scored");
      expect(errors.length === 0, `console: ${errors.join(" | ")}`);
      await page.close();
    } finally {
      own.proc.kill();
    }
  });

  await test("Plan: schedule and reasons before the gate, risk in the URL, result after n n (008 US1, US2)", async () => {
    const own = await startDaemon(
      resolve(repo, "scenarios/demo.toml"),
      resolve(repo, "portfolio/demo"),
    );
    try {
      const { page, errors } = await openPage(browser, `${own.url}/`);
      await page.getByText("Day-Ahead-Gate · 12:00").waitFor({ timeout: 5000 });
      await page.keyboard.press("g");
      await page.keyboard.press("p");
      await page.getByRole("heading", { name: "Plan", level: 1 }).waitFor();
      expect(page.url().includes("view=plan"), `g p did not open the plan: ${page.url()}`);
      // Before the gate: every battery pool with figures, a reason and its orders.
      await page.getByText(/Folgt der Prognose blend/).waitFor({ timeout: 8000 });
      for (const pool of ["Pool Nord", "Pool Süd"])
        await page.getByRole("heading", { name: new RegExp(pool), level: 2 }).waitFor();
      expect(
        (await page.getByText(/^Lädt .* Wasserwert/).count()) === 2,
        "no reason sentence per pool",
      );
      await page
        .getByText(/Letzte 14 Tage: \d+\s% der perfekten Voraussicht/)
        .waitFor({ timeout: 15000 });
      await page
        .getByText(/Gebote als Tabelle/)
        .first()
        .click();
      await page.getByRole("columnheader", { name: "Limit" }).first().waitFor();
      await axe(page, "Plan before the gate");
      // Risk is a choice in the URL.
      await page.getByRole("button", { name: "vorsichtig" }).click();
      await page.waitForURL(/risk=cautious/);
      expect(
        (await page.getByRole("button", { name: "vorsichtig" }).getAttribute("aria-pressed")) ===
          "true",
        "risk not pressed",
      );
      // After publication: committed at the gate and judged.
      await page.keyboard.press("n");
      await page.getByText(/Uhr gestellt: Day-Ahead-Gate/).waitFor();
      await page.getByText(/Festgelegt am Gate um 12:00/).waitFor();
      await page.keyboard.press("n");
      await page
        .getByText(/\d+\s% davon erreicht/)
        .first()
        .waitFor({ timeout: 8000 });
      await page.getByText("Perfekte Voraussicht").first().waitFor();
      await axe(page, "Plan after publication");
      expect(errors.length === 0, `console: ${errors.join(" | ")}`);
      await page.close();
    } finally {
      own.proc.kill();
    }
  });

  await test("Buch: checks, release, kill switch with banner, resume, positions and Fahrplan (009 US1–US3)", async () => {
    const own = await startDaemon(
      resolve(repo, "scenarios/demo.toml"),
      resolve(repo, "portfolio/demo"),
    );
    try {
      const { page, errors } = await openPage(browser, `${own.url}/`);
      await page.getByText("Day-Ahead-Gate · 12:00").waitFor({ timeout: 5000 });
      await page.keyboard.press("g");
      await page.keyboard.press("b");
      await page.getByRole("heading", { name: "Buch", level: 1 }).waitFor();
      await page.getByText("Vorhandelsprüfungen").waitFor({ timeout: 15000 });
      expect((await page.getByText("✗").count()) === 0, "a check failed in the demo");
      await page.getByText("Nicht freigegeben — es wird nichts gehandelt.").waitFor();
      await axe(page, "Buch before release");
      // 029: the trading controls, gaps first, and their Markdown for the control documentation.
      await page.getByRole("heading", { name: "Handelskontrollen", level: 2 }).waitFor();
      await page.getByText(/^\d+ Lücken? · \d+ in Kraft$/).waitFor();
      await page.getByText("journal.path setzen", { exact: false }).waitFor();
      await page.getByText(/Kontrollen in Kraft$/).click();
      await page.getByText("Notaus", { exact: true }).first().waitFor();
      await axe(page, "Handelskontrollen open");
      const [download] = await Promise.all([
        page.waitForEvent("download"),
        page.getByRole("button", { name: "Als Markdown herunterladen" }).click(),
      ]);
      expect(
        /^flexpool-controls-[0-9a-f]{8}\.md$/.test(download.suggestedFilename()),
        `controls file ${download.suggestedFilename()}`,
      );
      const md = await readFile((await download.path()) ?? "", "utf8");
      expect(md.startsWith("# Handelskontrollen — flexpool "), "controls document title");
      expect(md.includes("## Lücken") && md.includes("`sha256:"), "controls document body");
      // Release: one action, journaled.
      await page.getByRole("button", { name: /Gebote freigeben/ }).click();
      await page.getByText(/Freigegeben von .* Gebote/).waitFor();
      await page.getByText(/Prüfsumme [0-9a-f]{64}/).waitFor();
      // The kill switch: reason required, banner on every view, release withdrawn.
      await page.getByRole("button", { name: "Handel anhalten" }).click();
      const dialog = page.getByRole("dialog");
      await dialog.getByLabel("Begründung").fill("Marktzugang gestört");
      await dialog.getByRole("button", { name: "Handel anhalten" }).click();
      await page.getByText(/Zurückgezogen durch den Halt/).waitFor();
      await page.getByRole("alert").filter({ hasText: "Handel angehalten seit" }).waitFor();
      await axe(page, "Buch halted");
      await page
        .getByRole("button", { name: "Lage" })
        .first()
        .click()
        .catch(() => page.goto(`${own.url}/`));
      await page.goto(`${own.url}/?view=timeline`);
      await page
        .getByRole("alert")
        .filter({ hasText: "Marktzugang gestört" })
        .waitFor({ timeout: 8000 });
      // Resume and release again; then the auction.
      await page.goto(`${own.url}/?view=book`);
      await page.getByRole("button", { name: "Handel fortsetzen" }).click();
      await page.getByRole("dialog").getByLabel("Begründung").fill("Zugang wieder da");
      await page.getByRole("dialog").getByRole("button", { name: "Handel fortsetzen" }).click();
      await page.getByText("Handel aktiv").waitFor();
      expect(
        (await page.getByRole("alert").filter({ hasText: "Handel angehalten" }).count()) === 0,
        "banner after resume",
      );
      await page.getByRole("button", { name: /Gebote freigeben/ }).click();
      // The new release replaces the withdrawn one.
      await page
        .getByText(/Zurückgezogen durch den Halt/)
        .waitFor({ state: "detached", timeout: 5000 });
      await page.getByText(/Freigegeben von .* Gebote/).waitFor();
      await page.getByRole("heading", { name: "Buch", level: 1 }).click();
      await page.keyboard.press("n");
      await page.getByText(/Uhr gestellt: Day-Ahead-Gate/).waitFor();
      await page.keyboard.press("n");
      await page.getByText("Positionen nach der Auktion").waitFor({ timeout: 10000 });
      await page.getByRole("link", { name: "Fahrplan als CSV" }).waitFor();
      // 014: where the Fahrplan goes, per pool, and the nomination for mako.
      await page.getByRole("heading", { name: "Wohin der Fahrplan geht" }).waitFor();
      await page.getByText("11XFLEXPOOLNORDQ → 11XFLEXPOOL-TRDF").waitFor();
      await page.getByText("11XFLEXPOOLSUEDG → 11XFLEXPOOL-TRDF").waitFor();
      const nomination = page.getByRole("link", {
        name: "Nominierung als JSON",
      });
      const href = await nomination.getAttribute("href");
      const res = await page.request.get(`${own.url}${href}`);
      expect(res.ok(), `nomination ${res.status()}`);
      expect((await res.json()).pools.length === 2, "two pools nominated");
      await axe(page, "Buch positions");
      // 028: a route edited after the release (only possible across a restart, so the book's answer
      // is amended here): the pool is marked and the next release's route shown beside it.
      await page.route(/\/api\/v1\/book\/day-ahead\?/, async (route) => {
        const res = await route.fetch();
        const book = await res.json();
        for (const p of book.positions ?? [])
          if (p.pool === "nord" && p.route)
            p.next_route = { ...p.route, counterparty: "11XFLEXPOOLSUEDG" };
        await route.fulfill({ response: res, json: book });
      });
      await page.reload();
      await page.getByText("Route geändert seit Freigabe").waitFor({ timeout: 10000 });
      await page.getByText("11XFLEXPOOLNORDQ → 11XFLEXPOOLSUEDG").waitFor();
      await axe(page, "Buch route changed since release");
      await page.unroute(/\/api\/v1\/book\/day-ahead\?/);
      // 030: IDA1 re-plans against the day-ahead results; a person releases the change.
      await page.getByRole("heading", { name: "IDA1 · erste Intraday-Auktion" }).waitFor({
        timeout: 15000,
      });
      await page.getByText("Offen bis 15:00").waitFor({ timeout: 15000 });
      await page.getByText("Prüfungen der Position nach IDA1").waitFor();
      await axe(page, "Buch IDA1 open");
      await page.getByRole("button", { name: /IDA1-Gebote freigeben/ }).click();
      await page.getByText(/IDA1 freigegeben von .* Gebote/).waitFor();
      // Past the IDA1 results: each pool's position per auction.
      for (let i = 0; i < 4; i++) {
        if ((await page.getByRole("rowheader", { name: "IDA1", exact: true }).count()) > 0) break;
        await page.getByRole("heading", { name: "Buch", level: 1 }).click();
        await page.keyboard.press("n");
        await page.waitForTimeout(1500);
      }
      await page
        .getByRole("rowheader", { name: "IDA1", exact: true })
        .first()
        .waitFor({ timeout: 10000 });
      await axe(page, "Buch positions per auction");
      // The handover lists the trading events.
      await page.goto(`${own.url}/?view=handover`);
      await page.getByRole("heading", { name: "Handel" }).waitFor({ timeout: 8000 });
      await page.getByText("Freigabe IDA1").first().waitFor();
      expect(errors.length === 0, `console: ${errors.join(" | ")}`);
      await page.close();
    } finally {
      own.proc.kill();
    }
  });

  await test("Lieferung: the batteries follow the Fahrplan; a trip is a shortfall and an alarm (010 US1, US2)", async () => {
    const own = await startDaemon(
      resolve(repo, "scenarios/demo.toml"),
      resolve(repo, "portfolio/demo"),
    );
    try {
      const post = (path: string, body: unknown) =>
        fetch(`${own.url}${path}`, {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify(body),
        });
      expect((await post("/api/v1/book/day-ahead/release", {})).ok, "release");
      for (const to of ["next-gate", "next-gate", "2025-10-02T19:15:00+02:00"])
        expect((await post("/api/v1/sandbox/clock/advance", { to })).ok, `advance ${to}`);
      const { page, errors } = await openPage(browser, `${own.url}/?view=book`);
      await page.getByRole("heading", { name: "Lieferung" }).waitFor({ timeout: 15000 });
      await page
        .getByText(/77 von 96 Viertelstunden geliefert/)
        .first()
        .waitFor();
      await page.getByRole("columnheader", { name: "Abweichung", exact: true }).waitFor();
      // 012: the running quarter projected, Kiel named, buy proposals for the next hour.
      await page.getByText("Nachhandeln in der nächsten Stunde").waitFor();
      await page.getByText(/bess-kiel-1 liefert 0 MW von 15 MW/).waitFor();
      expect(
        (await page.getByText(/^Kauf 14,9 MW$/).count()) >= 1,
        "a buy proposal for Kiel's share",
      );
      expect(
        (await page.getByText("Bisher jede Viertelstunde im Fahrplan.").count()) === 1,
        "Pool Süd on schedule",
      );
      await axe(page, "Lieferung with a shortfall");
      await page.goto(`${own.url}/?view=alarms`);
      await page
        .getByText(/Pool Nord: Lieferung weicht vom Fahrplan ab/)
        .waitFor({ timeout: 8000 });
      expect(errors.length === 0, `console: ${errors.join(" | ")}`);
      await page.close();
    } finally {
      own.proc.kill();
    }
  });

  await test("Warum? explains an order from facts; Nachrechnen proves the release (011 US1, US2)", async () => {
    const own = await startDaemon(
      resolve(repo, "scenarios/demo.toml"),
      resolve(repo, "portfolio/demo"),
    );
    try {
      const { page, errors } = await openPage(browser, `${own.url}/?view=plan`);
      await page
        .getByText(/Gebote als Tabelle/)
        .first()
        .click();
      const opener = page.getByRole("button", { name: "Warum?" }).first();
      await opener.click();
      const dialog = page.getByRole("dialog");
      await dialog.getByText(/Angewendete Regeln/).waitFor({ timeout: 10000 });
      await dialog.getByText(/(Verkauf|Kauf) .* (ab|bis) .*Erwartet sind/).waitFor();
      await dialog.getByRole("link", { name: /ACER/ }).waitFor();
      await axe(page, "Warum? dialog");
      await page.keyboard.press("Escape");
      expect(
        await opener.evaluate((el) => el === document.activeElement),
        "focus returns to the row's button",
      );
      await page.goto(`${own.url}/?view=book`);
      await page.getByRole("button", { name: /Gebote freigeben/ }).click();
      await page.getByRole("button", { name: "Nachrechnen" }).click();
      await page
        .getByText(/Nachgerechnet: identisch — Journal-Eintrag \d+/)
        .waitFor({ timeout: 10000 });
      await axe(page, "Nachrechnen verdict");
      // 029: controls changed since the release are said beside the verdict, not as a failure.
      await page.route(/\/api\/v1\/book\/day-ahead\/replay/, async (route) => {
        const res = await route.fetch();
        await route.fulfill({
          response: res,
          json: { ...(await res.json()), controls_current_match: false },
        });
      });
      await page.getByRole("button", { name: "Nachrechnen" }).click();
      await page.getByText("Kontrollen seit der Freigabe geändert").waitFor({ timeout: 10000 });
      await page.getByText(/Nachgerechnet: identisch/).waitFor();
      await axe(page, "Nachrechnen controls changed");
      await page.unroute(/\/api\/v1\/book\/day-ahead\/replay/);
      expect(errors.length === 0, `console: ${errors.join(" | ")}`);
      await page.close();
    } finally {
      own.proc.kill();
    }
  });

  await test("Language is in the URL and survives reload (US3/AC2)", async () => {
    const { page } = await openPage(browser, `${sandbox.url}/?view=timeline&lang=en`);
    await page.getByRole("heading", { name: "Timeline" }).waitFor();
    await page.reload();
    await page.getByRole("heading", { name: "Timeline" }).waitFor();
    await page.keyboard.press("?");
    await page.getByRole("dialog", { name: "Keyboard shortcuts" }).waitFor();
    await axe(page, "shortcut sheet");
    await page.close();
  });

  await test("An unknown view shows not-found with a way back (edge case)", async () => {
    const { page } = await openPage(browser, `${sandbox.url}/?view=nope`);
    await page.getByText("Diese Ansicht gibt es nicht.").waitFor({ timeout: 2500 });
    await page.getByRole("button", { name: "Zur Lage" }).click();
    await page.getByRole("heading", { name: "Lage" }).waitFor();
    expect(new URL(page.url()).search === "", `URL not reset: ${page.url()}`);
    await page.close();
  });

  await test("Anlagen: find an asset by MaLo within 1 s and open its detail (004 US2/AC1–2, SC-002)", async () => {
    const page1 = await (await fetch(`${sandbox.url}/api/v1/assets?kind=pv&limit=3`)).json();
    const target = page1.items[2];
    const { page, errors } = await openPage(browser, `${sandbox.url}/?view=assets`);
    await page.getByRole("button", { name: /Pool Nord/ }).waitFor({ timeout: 2500 });
    await axe(page, "Anlagen list");
    const started = Date.now();
    await page.getByRole("searchbox").fill(target.malo);
    await page.getByRole("button", { name: target.id, exact: true }).waitFor({ timeout: 2000 });
    expect(Date.now() - started < 1000, `search took ${Date.now() - started} ms (SC-002)`);
    await page.getByRole("button", { name: target.id, exact: true }).click();
    await page.getByRole("heading", { name: target.id }).waitFor();
    expect(page.url().includes(`asset=${target.id}`), `URL lacks the asset: ${page.url()}`);
    await page.reload();
    await page.getByRole("heading", { name: target.id }).waitFor({ timeout: 2500 });
    await axe(page, "Anlagen detail");
    expect(errors.length === 0, `console: ${errors.join(" | ")}`);
    await page.close();
  });

  await test("Lage shows the portfolio tile (004 US4/AC1)", async () => {
    const { page } = await openPage(browser, sandbox.url);
    await page.getByText("2 Pools · 400 Anlagen").waitFor({ timeout: 2500 });
    await page.close();
  });

  await test("g then a pause then a still opens Anlagen (review H1)", async () => {
    const { page } = await openPage(browser, sandbox.url);
    await page.getByRole("heading", { name: "Lage" }).waitFor();
    await page.keyboard.press("g");
    await page.waitForTimeout(700);
    await page.keyboard.press("a");
    await page.getByRole("heading", { name: "Anlagen" }).waitFor({ timeout: 1500 });
    await page.close();
  });

  await test("Shortcuts do not fire inside form controls (review M1)", async () => {
    const before = await (await fetch(`${sandbox.url}/api/v1/sandbox/clock`)).json();
    const { page } = await openPage(browser, sandbox.url);
    await page.getByRole("combobox", { name: "Sprache" }).focus();
    await page.keyboard.press("n");
    await page.waitForTimeout(300);
    const after = await (await fetch(`${sandbox.url}/api/v1/sandbox/clock`)).json();
    expect(before.now === after.now, "n moved the clock from inside a select");
    await page.close();
  });

  await test("The shortcut sheet gives focus back to its opener (review M2)", async () => {
    const { page } = await openPage(browser, sandbox.url);
    const opener = page.getByRole("button", { name: "Tastenkürzel" });
    await opener.focus();
    await page.keyboard.press("Enter");
    await page.getByRole("dialog", { name: "Tastenkürzel" }).waitFor();
    await page.keyboard.press("Escape");
    await page.waitForTimeout(100);
    const focused = await page.evaluate(() => document.activeElement?.getAttribute("aria-label"));
    expect(focused === "Tastenkürzel", `focus went to ${focused}`);
    await page.close();
  });

  await test("Anlagen detail shows the asset now and its day (005 US1/AC1)", async () => {
    const { page, errors } = await openPage(
      browser,
      `${sandbox.url}/?view=assets&asset=bess-kiel-1`,
    );
    const live = page.getByRole("region", { name: "Jetzt" });
    await live.getByText(/kW|MW/).first().waitFor({ timeout: 4000 });
    await live.getByText("Ladezustand").waitFor();
    await live.getByText("Aktuell").waitFor();
    await live.getByRole("img", { name: /Mittlere Leistung je Viertelstunde/ }).waitFor();
    await axe(page, "Anlagen live block");
    expect(errors.length === 0, `console: ${errors.join(" | ")}`);
    await page.close();
  });

  await test("Lage counts assets without data and links to them (005 US2/AC1–2)", async () => {
    const { page } = await openPage(browser, sandbox.url);
    const link = page.getByRole("button", { name: "1 ohne Daten ansehen" });
    await link.waitFor({ timeout: 4000 });
    await page.getByText(/von 400 Anlagen in den Summen/).waitFor();
    await page.getByText(/Einspeisung .* · Bezug /).waitFor();
    await link.click();
    await page.getByRole("heading", { name: "Anlagen" }).waitFor();
    expect(page.url().includes("quality=offline"), `URL: ${page.url()}`);
    await page
      .getByRole("button", { name: "home-nord-00008-ev", exact: true })
      .waitFor({ timeout: 4000 });
    expect(
      (await page.getByRole("row").count()) === 2,
      "exactly one asset without data, plus the header",
    );
    await page.getByRole("button", { name: "home-nord-00008-ev", exact: true }).click();
    await page.getByText(/Ohne Daten seit/).waitFor({ timeout: 4000 });
    await page.close();
  });

  await test("Integrationen shows every connection and the scenario's faults (005 US4)", async () => {
    const { page, errors } = await openPage(browser, sandbox.url);
    await page.getByRole("heading", { name: "Lage" }).waitFor();
    await page.keyboard.press("g");
    await page.keyboard.press("i");
    await page.getByRole("heading", { name: "Integrationen" }).waitFor({ timeout: 2000 });
    const sim = page.getByRole("region", { name: "simulator" });
    await sim.getByText("Verbunden").waitFor({ timeout: 4000 });
    await sim.getByText(/home-nord-00008-ev offline/).waitFor();
    await sim.getByText(/pv-sued-1 stuck/).waitFor();
    await page
      .getByText(/edge\.toml/)
      .first()
      .waitFor();
    await axe(page, "Integrationen");
    expect(errors.length === 0, `console: ${errors.join(" | ")}`);
    await page.close();
  });

  await test("Meldungen: the demo faults raise a P1 with what to do; one tap acknowledges (006 US1, SC-005)", async () => {
    const { page, errors } = await openPage(browser, sandbox.url);
    const badge = page.getByRole("img", {
      name: "1 unquittierte hohe oder mittlere Meldungen",
    });
    await badge.waitFor({ timeout: 4000 });
    await page
      .getByText(/weniger als 90 % der Leistung/)
      .first()
      .waitFor();
    await page.keyboard.press("g");
    await page.keyboard.press("m");
    await page.getByRole("heading", { name: "Meldungen" }).waitFor({ timeout: 2000 });
    const p1 = page.getByRole("listitem", {
      name: /Pool Süd: weniger als 90 %/,
    });
    await p1.getByText("Hoch").waitFor();
    await p1.getByText(/Einzelheiten/).click();
    await p1.getByText("Was tun").waitFor();
    await axe(page, "Meldungen");
    await p1.getByRole("button", { name: "Quittieren" }).click();
    await p1.getByText(/Quittiert von local@127\.0\.0\.1/).waitFor({ timeout: 3000 });
    await badge.waitFor({ state: "detached", timeout: 3000 });
    expect(errors.length === 0, `console: ${errors.join(" | ")}`);
    await page.close();
  });

  await test("Shelving needs a reason and moves the alarm to Zurückgestellt (006 US1/AC6, alarms/SR-004)", async () => {
    const { page } = await openPage(browser, `${sandbox.url}/?view=alarms`);
    const stale = page.getByRole("listitem", {
      name: /pv-sued-1 meldet veraltete Werte/,
    });
    await stale.getByRole("button", { name: "Zurückstellen" }).click();
    const dialog = page.getByRole("dialog", { name: "Meldung zurückstellen" });
    await dialog.waitFor();
    await axe(page, "Shelve dialog");
    await dialog.getByRole("button", { name: "Zurückstellen" }).click();
    expect(await dialog.isVisible(), "an empty reason keeps the dialog open");
    await dialog.getByLabel("Grund").fill("Messung wird vor Ort getauscht");
    await dialog.getByLabel("Dauer").selectOption("2");
    await dialog.getByRole("button", { name: "Zurückstellen" }).click();
    await dialog.waitFor({ state: "detached", timeout: 3000 });
    await page.getByRole("heading", { name: "Zurückgestellt" }).waitFor();
    await page.getByText(/„Messung wird vor Ort getauscht“/).waitFor();
    await page.close();
  });

  await test("Übergabe: notes stay text, the handover is accepted on the record (006 US3, alarms/SR-008)", async () => {
    const { page, errors } = await openPage(browser, sandbox.url);
    await page.getByRole("heading", { name: "Lage" }).waitFor();
    await page.keyboard.press("g");
    await page.keyboard.press("u");
    await page.getByRole("heading", { name: "Übergabe" }).waitFor({ timeout: 2000 });
    await page.getByLabel("Notiz für die nächste Schicht").fill("<b>fett?</b> Gateway Süd morgen");
    await page.getByRole("button", { name: "Notiz speichern" }).click();
    await page.getByText("<b>fett?</b> Gateway Süd morgen").waitFor({ timeout: 3000 });
    expect((await page.locator("main b").count()) === 0, "the note is never rendered as markup");
    await page.getByRole("button", { name: "Übernehmen" }).click();
    await page.getByText(/Übernommen von local@127\.0\.0\.1/).waitFor({ timeout: 3000 });
    await axe(page, "Übergabe");
    expect(errors.length === 0, `console: ${errors.join(" | ")}`);
    await page.close();
  });

  await test("No horizontal scrolling at 360 px (review M5)", async () => {
    for (const view of [
      "",
      "?view=timeline",
      "?view=plan",
      "?view=book",
      "?view=assets&asset=bess-kiel-1",
      "?view=integrations",
      "?view=flex",
    ]) {
      const context = await browser.newContext({
        viewport: { width: 360, height: 740 },
      });
      const page = await context.newPage();
      await page.goto(`${sandbox.url}/${view}`);
      await page.waitForTimeout(800);
      const overflow = await page.evaluate(
        () => document.documentElement.scrollWidth - window.innerWidth,
      );
      expect(overflow <= 1, `${view || "Lage"} scrolls ${overflow}px horizontally at 360 px`);
      await context.close();
    }
  });

  await test("End of the day disables the next-gate control (edge case)", async () => {
    await fetch(`${sandbox.url}/api/v1/sandbox/clock/advance`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ to: "2030-01-01T00:00:00Z" }),
    });
    const { page } = await openPage(browser, `${sandbox.url}/?view=timeline`);
    const button = page.getByRole("button", { name: /Zum nächsten Gate/ });
    await button.waitFor();
    expect(await button.isDisabled(), "button still enabled at the end of the day");
    await page.close();
  });

  await test("A scenario name is rendered as text, never as HTML (desk-shell/SR-001)", async () => {
    const evil = await startDaemon(scenarioFile("<img src=x onerror=alert(1)>"));
    try {
      const { page, errors } = await openPage(browser, evil.url);
      await page.getByText("Szenario „<img src=x onerror=alert(1)>").waitFor();
      expect(!errors.some((e) => e.startsWith("dialog")), "script ran");
      expect((await page.locator("img[src=x]").count()) === 0, "img element injected");
      await page.close();
    } finally {
      evil.proc.kill();
    }
  });

  await test("Without a scenario the desk says so (US1/AC3)", async () => {
    const plain = await startDaemon();
    try {
      const { page } = await openPage(browser, plain.url);
      await page.getByText(/läuft ohne Szenario/).waitFor();
      await axe(page, "Lage without scenario");
      await page.goto(`${plain.url}/?view=assets`);
      await page.getByRole("heading", { name: "Noch kein Portfolio" }).waitFor({ timeout: 2500 });
      await axe(page, "Anlagen without portfolio");
      await page.close();
    } finally {
      plain.proc.kill();
    }
  });

  await test("Connection loss: banner within 10 s and the chart marked stale (US1/AC2, SC-004, FR-005)", async () => {
    const doomed = await startDaemon(scenarioFile("doomed"));
    for (let i = 0; i < 2; i++)
      await fetch(`${doomed.url}/api/v1/sandbox/clock/advance`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ to: "next-gate" }),
      });
    const { page } = await openPage(browser, `${doomed.url}/?view=timeline`);
    const chart = page.locator("section[data-quality]");
    await page.locator("canvas").first().waitFor({ timeout: 2500 });
    expect((await chart.getAttribute("data-quality")) === "live", "chart not live at first");
    doomed.proc.kill();
    const started = Date.now();
    await page
      .getByRole("alert")
      .getByText(/Verbindung zu flexpoold getrennt/)
      .waitFor({ timeout: 12_000 });
    expect(Date.now() - started <= 12_000, "banner too late");
    expect((await chart.getAttribute("data-quality")) === "stale", "chart still shown as live");
    await page.close();
  });
  await test("Flexibilität: request, draft, a confirmed send, order and a disputed settlement (013 US1–US3)", async () => {
    const own = await startDaemon(
      resolve(repo, "scenarios/demo.toml"),
      resolve(repo, "portfolio/demo"),
    );
    try {
      const advance = (to: string) =>
        fetch(`${own.url}/api/v1/sandbox/clock/advance`, {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ to }),
        });
      const { page, errors } = await openPage(browser, `${own.url}/?view=flex`);
      await page.getByRole("heading", { name: "Noch keine Anfrage" }).waitFor({ timeout: 8000 });
      await axe(page, "Flexibilität empty");
      expect((await advance("2025-10-01T16:00:00+02:00")).ok, "advance to the request");
      const send = page.getByRole("button", { name: "Angebot senden …" });
      await send.waitFor({ timeout: 10_000 });
      await page.getByText("mehr halten die Speicher nicht").waitFor();
      await axe(page, "Flexibilität draft");
      // An operator without a configured market: the desk says what to set instead of offering a
      // send the daemon would refuse (028 US4).
      const noMarket = /\/api\/v1\/flex\/offers$/;
      await page.route(noMarket, async (r) => {
        const live = (await (await r.fetch()).json()) as Record<string, unknown>[];
        await r.fulfill({
          json: live.map((o) => ({ ...o, market_configured: false })),
        });
      });
      const hint = page.getByRole("note").filter({ hasText: "flex.market_secrets" });
      await hint.waitFor({ timeout: 10_000 });
      expect((await send.count()) === 0, "a send is offered without a market");
      await axe(page, "Flexibilität draft without a market");
      await page.unroute(noMarket);
      await send.waitFor({ timeout: 10_000 });
      // Cancelling the dialog sends nothing (013-flex-market/SR-005).
      await send.click();
      const dialog = page.getByRole("dialog");
      await dialog.getByText(/verbindlich an/).waitFor();
      await dialog.getByRole("button", { name: "Abbrechen" }).click();
      const offers = (await (await fetch(`${own.url}/api/v1/flex/offers`)).json()) as {
        status: string;
      }[];
      expect(offers[0]?.status === "draft", "cancel sent the offer");
      await send.click();
      await page.getByRole("dialog").getByRole("button", { name: "Verbindlich senden" }).click();
      await page.getByText(/Gesendet von .* um/).waitFor({ timeout: 5000 });
      await page.getByText(/Abruf SBX-0001/).waitFor({ timeout: 10_000 });
      expect((await advance("2025-10-02T20:15:00+02:00")).ok, "advance past delivery");
      await page
        .getByRole("alert")
        .filter({ hasText: "Abrechnung bestritten: ISP 72" })
        .waitFor({ timeout: 10_000 });
      await axe(page, "Flexibilität disputed");
      expect(errors.length === 0, `console: ${errors.join(" | ")}`);
      await page.close();
    } finally {
      own.proc.kill();
    }
  });

  await test("Flexibilität renders a counterparty's text as text (013-flex-market/SR-010)", async () => {
    const { page, errors } = await openPage(browser, "about:blank");
    const evil = "<img src=x onerror=window.__pwned=1>";
    await page.route("**/api/v1/flex/requests", (r) =>
      r.fulfill({
        json: [
          {
            message_id: "m-1",
            congestion_point: evil,
            date: "2025-10-02",
            zone: "Europe/Berlin",
            sender: evil,
            expiration: "2025-10-01T20:00:00Z",
            event_id: "e",
            source: "s",
            correlation_id: "c",
            received_at: "2025-10-01T14:00:00Z",
            status: "open",
            revision: 1,
            no_offer: evil,
            document: { isps: [] },
          },
        ],
      }),
    );
    await page.goto(`${sandbox.url}/?view=flex`);
    await page.getByText(`von ${evil}`).waitFor({ timeout: 8000 });
    expect((await page.locator("img[src='x']").count()) === 0, "markup was rendered");
    expect(
      (await page.evaluate(() => (window as { __pwned?: number }).__pwned)) === undefined,
      "script ran",
    );
    expect(errors.length === 0, `console: ${errors.join(" | ")}`);
    await page.close();
  });

  await test("Flexibilität: Versand shows a failed delivery and resends it (027 US3)", async () => {
    const { page, errors } = await openPage(browser, "about:blank");
    const row = (status: string, extra: Record<string, unknown> = {}) => ({
      id: 7,
      event_id: "offer-1",
      event_type: "de.flexpool.flex.offer.sent",
      alarm: "ea1.2026-11.netz-nord.example:cp-hh-nord",
      priority: 0,
      url: "https://dso.example/…",
      receiver: "3f9a0c1d2e4b5a69",
      durable: true,
      status,
      attempts: 9,
      last_status: 503,
      last_error: "the receiver answered 503",
      next_at: null,
      created_at: 1759320000,
      ...extra,
    });
    let state = "failed";
    let resent = 0;
    await page.route("**/api/v1/flex/deliveries", (r) => r.fulfill({ json: [row(state)] }));
    await page.route("**/api/v1/flex/deliveries/resend", (r) => {
      resent++;
      state = "pending";
      return r.fulfill({
        json: row("pending", { id: 8, attempts: 0, next_at: 1759320060 }),
      });
    });
    await page.goto(`${sandbox.url}/?view=flex`);
    await page.getByRole("heading", { name: "Versand" }).waitFor({ timeout: 8000 });
    await page.getByRole("link", { name: "1 Zustellung fehlgeschlagen" }).waitFor();
    await page.getByText("the receiver answered 503").waitFor();
    await axe(page, "Flexibilität Versand failed");
    const button = page.getByRole("button", { name: "Erneut senden" });
    await button.focus();
    await page.keyboard.press("Enter");
    await page.getByText("Wartet").first().waitFor();
    expect(resent === 1, `resent ${resent} times`);
    expect(
      (await page.getByRole("button", { name: "Erneut senden" }).count()) === 0,
      "a pending delivery has no resend",
    );
    expect(
      (await page.getByRole("link", { name: /fehlgeschlagen/ }).count()) === 0,
      "the failed count is gone",
    );
    await axe(page, "Flexibilität Versand pending");
    expect(errors.length === 0, `console: ${errors.join(" | ")}`);
    await page.close();
  });
} finally {
  sandbox.proc.kill();
  await browser.close();
}

for (const r of results)
  process.stdout.write(`${r.ok ? "✓" : "✗"} ${r.name}${r.error ? `\n    ${r.error}` : ""}\n`);
const failed = results.filter((r) => !r.ok).length;
process.stdout.write(`${results.length - failed}/${results.length} desk e2e tests passed\n`);
process.exit(failed > 0 ? 1 : 0);
