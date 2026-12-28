import { AxeBuilder } from "@axe-core/playwright";
import { expect, test } from "@playwright/test";
import { fake } from "./fake";

for (const { address, heading } of [
  { address: "/", heading: "mcp-proxy" },
  { address: "/no/such/page", heading: "There's no page here" },
]) {
  test(`${address} loads with its look and without a complaint`, async ({ page }, { project }) => {
    const complaints: string[] = [];
    const elsewhere: string[] = [];
    page.on("console", (message) => complaints.push(message.text()));
    page.on("pageerror", (error) => complaints.push(error.message));
    page.on("request", (request) => {
      if (!request.url().startsWith("http://localhost:4173/")) elsewhere.push(request.url());
    });
    await fake(page, { state: "signed_in" });

    await page.goto(address);
    await expect(page.getByRole("heading", { name: heading })).toBeVisible();
    await expect(page.locator("body")).toHaveCSS("background-color", project.name === "dark" ? "rgb(8, 11, 13)" : "rgb(223, 229, 232)");
    for (const font of ['600 1em "Chakra Petch"', '400 1em "Barlow Semi Condensed"', '400 1em "JetBrains Mono"']) {
      expect(await page.evaluate(async (font) => (await document.fonts.load(font)).length, font), font).toBeGreaterThan(0);
    }
    expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);

    expect(complaints).toEqual([]);
    expect(elsewhere).toEqual([]);
  });
}
