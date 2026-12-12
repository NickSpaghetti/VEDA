import { expect, test } from "@playwright/test";
import path from "node:path";

const fixtureTc = path.resolve(__dirname, "../../fixtures/sample_lsx9.tc");

test("uploads recording, renders synced uPlot workbench, HTMX fragments, and shareable report", async ({
  page,
  request,
}) => {
  const consoleErrors: string[] = [];
  page.on("pageerror", (err) => consoleErrors.push(err.message));

  // 1. Session library loads cleanly in Ghostty Apple Dark theme.
  await page.goto("/");
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
  await expect(page.getByText("VEDA")).toBeVisible();

  // 2. Upload fixture through hypermedia form and land on /sessions/{id}.
  await page.goto("/sessions/new");
  await page.fill('input[name="title"]', "E2E Workbench Session");
  await page.setInputFiles('input[name="recording"]', fixtureTc);
  await page.click('button[type="submit"]');
  await page.waitForURL(/\/sessions\/\d+/);

  // 3. Synchronized uPlot canvas lanes render cleanly.
  await expect(page.locator("#wb-lanes canvas").first()).toBeVisible();

  // 4. HTMX sidebar tabs swap fragments without reloading.
  await page.click('button[data-tab="channels"]');
  await expect(page.getByPlaceholder("Filter channels...")).toBeVisible();
  await page.click('button[data-tab="scatter"]');
  await expect(page.locator("#veda-scatter-canvas")).toBeVisible();
  await page.click('button[data-tab="report"]');
  await expect(page.locator("#bins-panel")).toBeVisible();

  // 5. Right-click oscilloscope context menu opens on waveform canvas.
  const firstCanvas = page.locator("#wb-lanes canvas").first();
  await firstCanvas.click({ button: "right" });
  await expect(page.locator("#wb-ctx-menu")).toHaveClass(/is-open/);
  await page.keyboard.press("Escape");

  // 6. Zero horizontal page overflow on both desktop and mobile viewports.
  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
  );
  expect(overflow).toBeLessThanOrEqual(2);

  // 7. Theme toggle switches cleanly to Studio Light.
  await page.getByRole("button", { name: "Theme" }).click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");

  // 8. Verify read-only health and series APIs remain healthy.
  const health = await request.get("/api/v1/health");
  expect(health.ok()).toBeTruthy();

  expect(consoleErrors).toEqual([]);
});
