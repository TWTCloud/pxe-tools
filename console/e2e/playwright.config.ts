// SPDX-License-Identifier: LGPL-3.0-only
import { defineConfig } from "@playwright/test";

const ci = Boolean(process.env.CI);

export default defineConfig({
  testDir: ".",
  // Pas `.test.ts` ni `.spec.ts` : `vitest run` les prendrait pour des essais unitaires.
  testMatch: "**/*.e2e.ts",
  outputDir: "resultats",
  forbidOnly: ci,
  fullyParallel: true,
  // Aucune reprise : un essai qui passe à la seconde tentative cache un défaut.
  retries: 0,
  workers: ci ? 4 : 1,
  timeout: 30_000,
  expect: { timeout: 7_000 },
  reporter: [["list"], ["./outils/bilan.ts"], ["html", { outputFolder: "rapport", open: "never" }], ...(ci ? [["github"] as const] : [])],
  use: {
    ignoreHTTPSErrors: true,
    locale: "fr-FR",
    timezoneId: "Europe/Paris",
    serviceWorkers: "block",
    viewport: { width: 1280, height: 800 },
    contextOptions: { reducedMotion: "reduce" },
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
  },
  projects: [
    { name: "chromium", use: { browserName: "chromium", ...(process.env.E2E_CANAL ? { channel: process.env.E2E_CANAL } : {}) } },
    { name: "firefox", use: { browserName: "firefox" } },
    { name: "webkit", use: { browserName: "webkit" } },
  ],
});
