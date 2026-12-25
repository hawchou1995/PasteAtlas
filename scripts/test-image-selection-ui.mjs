import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { createServer } from "vite";

// Script is only run on disposable hosted CI; no real application/clipboard.
if (
  process.env.GITHUB_ACTIONS !== "true" ||
  process.env.RUNNER_ENVIRONMENT !== "github-hosted"
)
  throw new Error("Hosted CI guest required");
const { chromium } = await import(
  pathToFileURL(process.env.PLAYWRIGHT_MODULE).href
);
const out = resolve("image-selection-qa");
await mkdir(out, { recursive: true });
const hostDir = process.env.PASTE3000_HOST_SELECTION_FIXTURE;
const hostReport = hostDir ? await readFile(resolve(hostDir, "host-selection.json")) : null;
const hostGeometry = hostReport ? JSON.parse(hostReport.toString("utf8")) : null;
const hostImage = hostDir ? await readFile(resolve(hostDir, "source.png")) : null;
if (hostGeometry) {
  assert.equal(createHash("sha256").update(hostReport).digest("hex"), "3cf8c70782d92827ed436b2e5c75dd8f2e8453b95eb0ffdaeb4d5de5d92d1172");
  assert.equal(createHash("sha256").update(hostImage).digest("hex"), "fef548506b255e4db6eb4314d4f84fd022a0de767129b7248babed495c3f8724");
  assert.ok(["token", "mixed"].includes(hostGeometry.precision));
  assert.ok(hostGeometry.spans.length > 4);
  assert.ok(new Set(hostGeometry.spans.map(s => Math.round(s.width))).size > 1);
  assert.equal(hostGeometry.spans.map(s => s.separator + s.text).join(""), hostGeometry.fullText);
  assert.ok(hostGeometry.fullText.includes("SAMPLE 42") && hostGeometry.fullText.includes("NAME BOX"));
  for (const s of hostGeometry.spans) {
    assert.ok(s.width > 0 && s.height > 0 && s.x >= 0 && s.y >= 0);
    assert.ok(s.x + s.width <= hostGeometry.width && s.y + s.height <= hostGeometry.height);
    assert.equal([...new Intl.Segmenter(undefined, {granularity: "grapheme"}).segment(s.text)].length, s.graphemeCount);
  }
}
const server = await createServer({
  server: { host: "127.0.0.1", port: 0, strictPort: false },
});
await server.listen();
const address = server.httpServer.address();
const browser = await chromium.launch({ headless: true });
const results = [];
let lastPage;
let lastErrors = [];
const synthetic =
  '<svg xmlns="http://www.w3.org/2000/svg" width="600" height="240"><rect width="600" height="240" fill="#f0efea"/><text x="40" y="56" font-family="sans-serif" font-size="32" textLength="150" lengthAdjust="spacingAndGlyphs">ABC</text><text x="40" y="126" font-size="32" textLength="150" lengthAdjust="spacingAndGlyphs">\u4e2d\u6587\u7532</text></svg>';
try {
  for (const variant of [
    { dpi: 1, height: 720, name: "compact-light", theme: "light", width: 360 },
    { dpi: 2, height: 540, name: "wide-dark-dpi2", theme: "dark", width: 780 },
    ...(hostGeometry ? [
      { dpi: 1, height: 720, name: "host-token-compact-light", theme: "light", width: 360, host: true },
      { dpi: 2, height: 540, name: "host-token-wide-dark-dpi2", theme: "dark", width: 780, host: true },
    ] : []),
  ]) {
    const context = await browser.newContext({
      deviceScaleFactor: variant.dpi,
      viewport: { height: variant.height, width: variant.width },
    });
    const page = await context.newPage();
    const errors = [];
    lastPage = page;
    lastErrors = errors;
    page.on("pageerror", (e) => errors.push(e.message));
    page.on("console", (msg) => {
      if (msg.type() === "error") errors.push(msg.text());
    });
    if (variant.host) await page.addInitScript(payload => {
      window.hostImageSelectionGeometry = payload;
    }, hostGeometry);
    await page.route("http://asset.localhost/**", (route) =>
      route.fulfill(variant.host ? {body: hostImage,contentType:"image/png"} : { body: synthetic, contentType: "image/svg+xml" }),
    );
    await page.goto(
      `http://127.0.0.1:${address.port}/scripts/image-selection-fixture/index.html?theme=${variant.theme}`,
    );
    await page.getByRole("button", { name: "Open fixture" }).click();
    const svg = page.locator('svg[aria-label="Select text on image"]');
    await page.getByRole("button", { name: "Select all" }).waitFor();
    await page.waitForFunction(() =>
      [...document.querySelectorAll("button")].some(
        (b) => b.textContent.trim() === "Select all" && !b.disabled,
      ),
    );
    // Ant Design animates the modal with a scale; use settled display geometry,
    // not a transient animation transform to evaluate source hit coordinates.
    await page.waitForFunction(() => {
      const overlay = document.querySelector(
        'svg[aria-label="Select text on image"]',
      );
      if (!overlay) return false;
      const rect = overlay.getBoundingClientRect();
      return (
        rect.width > 150 &&
        rect.height > 20 &&
        overlay.clientWidth > 0 &&
        Math.abs(rect.width / overlay.clientWidth - 1) < 0.02
      );
    });
    const box = await svg.boundingBox();
    assert.ok(box && box.width > 100 && box.height > 0);
    const point = (x, y) => ({
      x: box.x + (x * box.width) / (variant.host ? hostGeometry.width : 600),
      y: box.y + (y * box.height) / (variant.host ? hostGeometry.height : 240),
    });
    let start = point(90,46), end = point(140,116);
    let partial = "BC\n\u4e2d\u6587", full = "ABC\n\u4e2d\u6587\u7532";
    const selectedBoxes = 2;
    if (variant.host) {
      const spans=hostGeometry.spans;
      const first=1, last=2;
      assert.equal(spans[last].separator,"");
      const a=spans[first], b=spans[last];
      start=point(a.x+a.width*(0.25/a.graphemeCount),a.y+a.height/2);
      end=point(b.x+b.width*(1-0.25/b.graphemeCount),b.y+b.height/2);
      partial=a.text+b.separator+b.text;
      full=hostGeometry.fullText;
      assert.ok(partial.length>0 && partial!==full);
      await page.getByText(hostGeometry.precision==="token" ? "Estimated token boxes" : "Token and line boxes",{exact:false}).waitFor();
    }
    await page.mouse.move(start.x, start.y);
    await page.mouse.down();
    await page.mouse.move(end.x, end.y, { steps: 6 });
    await page.mouse.up();
    const copy = page.getByRole("button", { exact: true, name: "Copy" });
    await page.waitForFunction(() =>
      [...document.querySelectorAll("button")].some(
        (b) => b.textContent.trim() === "Copy" && !b.disabled,
      ),
    );
    await copy.click();
    await page.waitForFunction(
      expected => window.imageSelectionFixture.copy === expected, partial,
    );
    await page.getByRole("button", { exact: true, name: "Highlight" }).click();
    assert.equal(await svg.locator('rect[fill="#E8C746"]').count(), selectedBoxes);
    await page.getByRole("button", { exact: true, name: "Underline" }).click();
    assert.equal(await svg.locator("line").count(), selectedBoxes);
    await page.getByRole("button", { exact: true, name: "Wavy line" }).click();
    assert.equal(await svg.locator("polyline").count(), selectedBoxes);
    await page.getByRole("button", { exact: true, name: "Undo mark" }).click();
    assert.equal(await svg.locator("polyline").count(), 0);
    assert.equal(await svg.locator("line").count(), selectedBoxes);
    await page.screenshot({ path: resolve(out, `${variant.name}.png`) });
    await page.getByRole("button", { exact: true, name: "Zoom in" }).click();
    const larger = await svg.boundingBox();
    assert.ok(larger.width > box.width * 1.3);
    await page
      .getByRole("button", { exact: true, name: "Clear marks" })
      .click();
    assert.equal(
      await svg.locator('rect[fill="#E8C746"],line,polyline').count(),
      0,
    );
    await page.getByRole("button", { exact: true, name: "Select all" }).click();
    await page.waitForFunction(() =>
      [...document.querySelectorAll("button")].some(
        (b) => b.textContent.trim() === "Copy" && !b.disabled,
      ),
    );
    await copy.click();
    await page.waitForFunction(
      expected => window.imageSelectionFixture.copy === expected, full,
    );
    await page.evaluate(() => {
      window.imageSelectionFixture.expired = true;
    });
    await copy.click();
    await page
      .getByText("Could not open image text selection.", { exact: false })
      .waitFor();
    await page
      .getByRole("button", { exact: true, name: "Recognize again" })
      .click();
    await page.waitForFunction(
      () => window.imageSelectionFixture.sessions === 2,
    );
    await page.getByRole("button", { exact: true, name: "Close" }).click();
    await page.waitForFunction(() => window.imageSelectionFixture.closed >= 2);
    assert.deepEqual(errors, []);
    assert.deepEqual(
      await page.evaluate(() => window.imageSelectionFixture.unexpected),
      [],
    );
    results.push({
      ...variant,
      passed: true,
      scope: variant.host
        ? "actual React dialog, verified guest host OCR coordinates and source PNG, mocked IPC; not native GUI or Windows clipboard"
        : "actual React dialog, mocked IPC and synthetic image; not native OCR or Windows clipboard",
      selectedText: partial,
    });
    await context.close();
  }
} catch (error) {
  if (lastPage) {
    await lastPage
      .screenshot({ path: resolve(out, "failure.png") })
      .catch(() => undefined);
    const visible = await lastPage
      .locator("body")
      .innerText()
      .catch(() => "");
    await writeFile(
      resolve(out, "failure.json"),
      JSON.stringify(
        { errors: lastErrors, failure: String(error), visible },
        null,
        2,
      ),
    );
    process.stderr.write(
      `${JSON.stringify({ errors: lastErrors, failure: String(error), visible })}\n`,
    );
  }
  throw error;
} finally {
  await browser.close();
  await server.close();
  await writeFile(
    resolve(out, "results.json"),
    JSON.stringify(results, null, 2),
  );
}
process.stdout.write(`${JSON.stringify(results)}\n`);
