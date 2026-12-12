const { localBuildPath } = require('./scripts/local-build-paths.cjs');
import { defineConfig, devices } from "@playwright/test";
import { PADMIN_URL } from "./e2e/helpers/services";

export default defineConfig({
  testDir: "./e2e",
  testIgnore: ["**/example-stack/**"],
  fullyParallel: false,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 2 : 0,
  workers: 1,
  reporter: [["html", { open: "never", outputFolder: localBuildPath("meldry-visual-20261025/padmin/playwright-report") }], ["list"]],
  outputDir: localBuildPath("meldry-visual-20261025/padmin/test-results"),
  timeout: 60_000,
  expect: { timeout: 15_000 },

  use: {
    baseURL: PADMIN_URL,
    trace: "on-first-retry",
    screenshot: "only-on-failure",
    video: "on-first-retry",
  },

  projects: [
    // Setup: verify services are up, create admin user, authenticate
    {
      name: "setup",
      testMatch: /global-setup\.ts/,
    },
    {
      name: "chromium",
      use: {
        ...devices["Desktop Chrome"],
        storageState: "e2e/.auth/admin.json",
      },
      dependencies: ["setup"],
    },
  ],
});
