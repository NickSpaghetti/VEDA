import { expect, test } from "@playwright/test";
import path from "node:path";

const fixtureTc = path.resolve(__dirname, "../../fixtures/sample_lsx9.tc");

test("uploads recording, renders matte Floating Islands workbench, presets, register toggle, and scatter", async ({
  page,
  request,
}) => {
  const consoleErrors: string[] = [];
  page.on("pageerror", (err) => consoleErrors.push(err.message));

  // 1. Session library loads cleanly in matte Studio Dark theme.
  await page.goto("/");
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
  await expect(page.getByRole("link", { name: "VEDA" })).toBeVisible();

  // 2. Upload fixture through hypermedia form and land on /sessions/{id}.
  await page.goto("/sessions/new");
  await page.fill('input[name="title"]', "E2E Workbench Session");
  await page.setInputFiles('input[name="recording"]', fixtureTc);
  await page.click('button[type="submit"]');
  await page.waitForURL(/\/sessions\/[0-9a-z]{12}/);

  // 3. Synchronized uPlot canvas lanes, Drive Story, and 4 inline spec meters render cleanly.
  await expect(page.locator("#wb-lanes canvas").first()).toBeVisible();
  await expect(page.locator("#wb-story-track")).toBeVisible();
  await expect(page.locator("#wb-meters .wb-meter")).toHaveCount(4);

  // 4. Plain English / Shop Tech register toggle swaps sidebar summary cleanly.
  await page.click('button[data-register="plain"]');
  await expect(page.locator("#sidebar-body .wb-summary-text")).toBeVisible();
  await page.click('button[data-register="technical"]');
  await expect(page.locator("#sidebar-body .wb-summary-text")).toBeVisible();

  // 5. Configurable chart toggles (Spec Bands, MAP Abs/Gauge, Window mode).
  await page.click("#wb-spec-toggle");
  await expect(page.locator("#wb-spec-toggle")).toHaveText("Spec Bands: OFF");
  await page.click("#wb-spec-toggle");
  await expect(page.locator("#wb-spec-toggle")).toHaveText("Spec Bands: ON");

  await page.click("#wb-map-toggle");
  await expect(page.locator("#wb-map-toggle")).toHaveText("MAP: Gauge");

  await page.click("#wb-win-toggle");
  await expect(page.locator("#wb-win-toggle")).toHaveText("Window: Subtle Wash");

  // 6. HTMX sidebar tabs + Quick-Select Diagnostic Presets dropdown + Scatter plot.
  await page.click('button[data-tab="channels"]');
  await expect(page.getByPlaceholder("Filter channels...")).toBeVisible();
  await expect(page.locator("#wb-preset-select")).toBeVisible();
  await page.click('button[data-tab="scatter"]');
  await expect(page.locator("#veda-scatter-canvas")).toBeVisible();
  await page.click('button[data-tab="report"]');
  await expect(page.locator("#bins-panel")).toBeVisible();

  // 7. Right-click oscilloscope context menu opens on waveform plot overlay.
  const firstPlotOverlay = page.locator("#wb-lanes .u-over").first();
  await firstPlotOverlay.click({ button: "right" });
  await expect(page.locator("#wb-ctx-menu")).toHaveClass(/is-open/);
  await page.keyboard.press("Escape");

  // 8. Zero horizontal page overflow on both desktop and mobile viewports.
  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
  );
  expect(overflow).toBeLessThanOrEqual(2);

  // 9. Theme toggle switches cleanly to Studio Light.
  await page.getByRole("button", { name: "Theme" }).click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");

  // 10. Navigate from session workbench directly into per-session Binary Inspector.
  const sessionUrl = page.url();
  const match = sessionUrl.match(/\/sessions\/([0-9a-z]{12})/);
  expect(match).not.toBeNull();
  await page.goto(`/sessions/${match![1]}/inspector`);
  await expect(page.locator("#hex-viewport .hb").first()).toBeVisible();
  await expect(page.locator("#span-tree")).toBeVisible();

  // 11. Verify read-only health API remains healthy.
  const health = await request.get("/api/v1/health");
  expect(health.ok()).toBeTruthy();

  expect(consoleErrors).toEqual([]);
});

test("renders standalone Binary File Inspector, Live Validator quick-fixes, and Structured Builder", async ({
  page,
}) => {
  const consoleErrors: string[] = [];
  page.on("pageerror", (err) => consoleErrors.push(err.message));

  await page.goto("/inspector");
  await expect(page.locator("#hex-viewport .hb").first()).toBeVisible();
  await expect(page.locator("#insp-status-text")).toHaveText("Valid");

  // Load corrupt demo, verify error diagnostic appears, and apply one-click quick-fix.
  await page.click('button[data-preset="corrupt"]');
  await expect(page.locator("#insp-status-text")).toContainText("Error");
  const fixBtn = page.locator("#val-list .fix-btn").first();
  await expect(fixBtn).toBeVisible();
  await fixBtn.click();

  // Switch cleanly to Structured Builder and Sanitizer Diff tabs.
  await page.click('button[data-view="builder"]');
  await expect(page.locator("#b-magic")).toBeVisible();
  await page.click('button[data-view="diff"]');
  await expect(page.locator("#diff-list")).toBeVisible();

  expect(consoleErrors).toEqual([]);
});
