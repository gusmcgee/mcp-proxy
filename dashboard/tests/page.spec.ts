import { AxeBuilder } from "@axe-core/playwright";
import { expect, test } from "@playwright/test";
import { fake } from "./fake";

for (const { address, heading } of [
  { address: "/", heading: "MCP Trunk" },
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
    await expect(page.locator("body")).toHaveCSS(
      "background-color",
      project.name === "dark" ? "rgb(8, 11, 13)" : "rgb(227, 233, 235)",
    );
    for (const font of [
      '400 1em "Barlow Semi Condensed"',
      '600 1em "Barlow Semi Condensed"',
      '400 1em "JetBrains Mono"',
    ]) {
      expect(await page.evaluate(async (font) => (await document.fonts.load(font)).length, font), font).toBeGreaterThan(
        0,
      );
    }
    await expect(page.locator("body")).toHaveCSS("font-family", /^"Barlow Semi Condensed"/);
    expect((await page.getByRole("banner").boundingBox())!.height).toBe(44);
    expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);

    expect(complaints).toEqual([]);
    expect(elsewhere).toEqual([]);
  });
}

test("the header's name and button sit on one line", async ({ page }) => {
  await fake(page, { state: "signed_in" });
  await page.goto("/");
  const middle = async (role: "link" | "button", name: string) => {
    const { y, height } = (await page.getByRole(role, { name }).boundingBox())!;
    return y + height / 2;
  };
  expect(Math.abs((await middle("link", "MCP Trunk")) - (await middle("button", "Sign out")))).toBeLessThanOrEqual(1);
});
