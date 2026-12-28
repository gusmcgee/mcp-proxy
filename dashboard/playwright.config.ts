import { defineConfig } from "@playwright/test";

export default defineConfig({
  forbidOnly: true,
  use: {
    baseURL: "http://localhost:4173",
    // Where this is set, the machine has a browser of its own.
    launchOptions: { executablePath: process.env.PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD ? "/opt/pw-browsers/chromium" : undefined },
  },
  projects: [
    { name: "light", use: { colorScheme: "light" } },
    { name: "dark", use: { colorScheme: "dark" }, testIgnore: ["fake.spec.ts", "image.spec.ts"] },
  ],
  webServer: {
    command: "tests/serve.sh",
    url: "http://localhost:4173",
    timeout: 300_000,
    gracefulShutdown: { signal: "SIGTERM", timeout: 10_000 },
    stdout: "pipe",
  },
});
