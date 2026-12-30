import { defineConfig } from "@playwright/test";

const machineHasItsOwnBrowser = process.env.PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD;

export default defineConfig({
  forbidOnly: true,
  use: {
    baseURL: "http://localhost:4173",
    launchOptions: { executablePath: machineHasItsOwnBrowser ? "/opt/pw-browsers/chromium" : undefined },
  },
  projects: [
    { name: "light", use: { colorScheme: "light" } },
    { name: "dark", use: { colorScheme: "dark" }, testIgnore: "image.spec.ts" },
  ],
  webServer: {
    command: "tests/serve.sh",
    url: "http://localhost:4173",
    timeout: 300_000,
    gracefulShutdown: { signal: "SIGTERM", timeout: 10_000 },
    stdout: "pipe",
  },
});
