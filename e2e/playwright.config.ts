import { defineConfig, devices } from "@playwright/test";

const baseURL = process.env.VEDA_BASE_URL || "http://127.0.0.1:18082";

export default defineConfig({
  testDir: "./tests",
  workers: 1,
  timeout: 30_000,
  retries: 0,
  use: {
    baseURL,
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
  },
  projects: [
    {
      name: "desktop",
      use: { ...devices["Desktop Chrome"], viewport: { width: 1440, height: 900 } },
    },
    {
      name: "mobile",
      use: { ...devices["Pixel 7"], viewport: { width: 390, height: 844 } },
    },
  ],
});
