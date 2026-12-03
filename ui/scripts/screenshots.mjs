// Regenerates docs/screenshots/*.png from fake fixtures. Run: pnpm -C ui screenshots
import { spawn } from "node:child_process";
import { existsSync, mkdirSync } from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";
import { chromium } from "playwright-core";
import * as fx from "./screenshot-fixtures.mjs";

const uiDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const outDir = path.resolve(uiDir, "../docs/screenshots");
const port = 5199;
const origin = `http://127.0.0.1:${port}`;
const base = `${origin}/ui`;

const chromePath =
  process.env.CHROME_PATH ||
  ["/usr/bin/google-chrome", "/usr/bin/chromium", "/usr/bin/chromium-browser"].find(existsSync);
if (!chromePath) throw new Error("Set CHROME_PATH to a Chrome or Chromium binary");

const shots = [
  { name: "usage", nav: "Usage", path: "/", height: 1060, ready: "demo-oss" },
  { name: "accounts", nav: "Accounts", path: "/accounts", height: 1360, zoom: 0.7, ready: "demo-oss" },
  { name: "credentials", nav: "Credentials", path: "/credentials", height: 860, ready: "Claude (web session)" },
  { name: "gateway", nav: "API Keys", path: "/gateway/keys", height: 560, ready: "demo-old-phone", refresh: true },
];

const json = (body) => ({ status: 200, contentType: "application/json", body: JSON.stringify(body) });

async function handleApi(route) {
  const url = new URL(route.request().url());
  const now = Date.now() / 1000;
  switch (url.pathname) {
    case "/api/auth/session":
      return route.fulfill(json({ configured: false, authenticated: true }));
    case "/api/usage/stream":
      return route.fulfill({
        status: 200,
        contentType: "application/x-ndjson",
        body: fx.usageStream(now).map((l) => JSON.stringify(l)).join("\n") + "\n",
      });
    case "/api/accounts":
      return route.fulfill(json(fx.accounts(now)));
    case "/api/auth":
      return route.fulfill(json(fx.authEntries));
    case "/api/gateway/keys":
      return route.fulfill(json(fx.gatewayKeys(now)));
    case "/api/gateway/models":
      return route.fulfill(json(fx.gatewayModels));
    case "/api/gateway/providers":
      return route.fulfill(json(fx.gatewayProviders));
    case "/api/gateway/logs":
      return route.fulfill(json(fx.gatewayLogs));
    case "/api/gateway/routes":
      return route.fulfill(json(fx.gatewayRoutes));
    default:
      return route.fulfill({ status: 404, contentType: "application/json", body: '{"error":"not stubbed"}' });
  }
}

async function waitForServer() {
  for (let i = 0; i < 60; i++) {
    try {
      if ((await fetch(`${base}/`)).ok) return;
    } catch {
      /* not up yet */
    }
    await new Promise((r) => setTimeout(r, 500));
  }
  throw new Error("Vite dev server did not start");
}

const server = spawn(process.execPath, ["node_modules/vite/bin/vite.js", "--port", String(port), "--strictPort", "--host", "127.0.0.1"], {
  cwd: uiDir,
  stdio: "ignore",
});
try {
  await waitForServer();
  mkdirSync(outDir, { recursive: true });
  const browser = await chromium.launch({ executablePath: chromePath });
  // The first visit to each page can make Vite optimize dependencies and reload, so visit them all unrecorded.
  const warm = await browser.newPage();
  await warm.route("**/api/**", handleApi);
  await warm.goto(`${base}/`, { waitUntil: "networkidle" });
  await warm.waitForURL(`${origin}/`);
  for (const s of shots.slice(1)) {
    await warm.getByRole("link", { name: s.nav, exact: true }).click();
    await warm.waitForTimeout(2500);
  }
  await warm.close();
  for (const s of shots) {
    const page = await browser.newPage({ viewport: { width: 1280, height: s.height }, deviceScaleFactor: 1 });
    const errors = [];
    page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
    page.on("pageerror", (e) => errors.push(String(e)));
    await page.route("**/api/**", handleApi);
    await page.route(`${base}/`, async (route) => {
      const res = await route.fetch();
      const html = (await res.text()).replace("{{VERSION}}", "0.1.0");
      await route.fulfill({ response: res, body: html });
    });
    await page.goto(`${base}/`, { waitUntil: "networkidle" });
    // The app has no basename, so /ui/ redirects to / and a click before that is lost.
    await page.waitForURL(`${origin}/`);
    if (s.nav !== "Usage") await page.getByRole("link", { name: s.nav, exact: true }).click();
    await page.waitForURL(`${origin}${s.path}`);
    await page.getByText(s.ready).first().waitFor();
    if (s.refresh) await page.getByRole("button", { name: "Refresh" }).click();
    await page.waitForFunction(() => !document.body.innerText.includes("Loading..."));
    if (s.zoom) await page.addStyleTag({ content: `html{zoom:${s.zoom}}` });
    await page.waitForTimeout(800);
    if (page.url().includes("/login")) throw new Error(`${s.name} redirected to /login`);
    await page.screenshot({ path: path.join(outDir, `${s.name}.png`) });
    if (errors.length) {
      console.warn(`${s.name}: console errors\n${errors.join("\n")}`);
    }
    await page.close();
  }
  await browser.close();
  console.log(`wrote ${shots.length} screenshots to ${outDir}`);
} finally {
  server.kill();
}
