import { AxeBuilder } from "@axe-core/playwright";
import { expect, type Page, test } from "@playwright/test";
import { fake } from "./fake";
import { nothingSticksOut } from "./layout";

const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
const link = (page: Page, name: string) => page.getByRole("link", { name, exact: true });
const field = (page: Page, name: string) => page.getByLabel(name, { exact: true });
const profile = (page: Page, name: string) => page.getByRole("region", { name, exact: true });

const made = (name: string) => ({
  id: `id-of-${name}`,
  name,
  url: `https://machine.example/p/${name}/mcp`,
  servers: [],
  logins: [],
  apps: [],
});
const PROFILES = () => ({ profiles: [made("home"), made("work")] });

async function openForWork(page: Page) {
  await page.goto("/");
  await link(page, "work").click();
  await link(page, "Add server").click();
}

async function fillIn(page: Page) {
  await field(page, "Server URL").fill("https://maps.example/mcp");
  await field(page, "Name").fill("maps");
}

async function holdAnswers(page: Page, address: string) {
  let release = () => {};
  const released = new Promise<void>((resolve) => (release = resolve));
  await page.route(address, async (route) => {
    await released;
    await route.fallback();
  });
  return release;
}

test.afterEach(async ({ page }) => {
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
});

test("a new server goes to the profile it was opened from, and shows there", async ({ page }) => {
  const backend = await fake(page, PROFILES());
  await openForWork(page);
  await expect(page.getByRole("heading", { name: "Add server" })).toBeVisible();
  await expect(page.locator("form")).toContainText("Profilework");
  await expect(field(page, "Server URL")).toBeFocused();
  await fillIn(page);
  await button(page, "Add server").click();
  await expect(profile(page, "work")).toContainText("maps.example/mcp");
  expect(backend.requests).toContainEqual({
    request: "POST /api/servers",
    query: "",
    body: { url: "https://maps.example/mcp", name: "maps", profile: "id-of-work" },
  });

  await link(page, "home").click();
  await expect(profile(page, "home")).toContainText("No servers yet");
});

test("the rule for a server's name is said before you pick one", async ({ page }) => {
  await fake(page, PROFILES());
  await openForWork(page);
  await expect(field(page, "Name")).toHaveAccessibleDescription(/16 characters.*can't change/);
});

test("Cancel goes back to the profile and adds nothing", async ({ page }) => {
  const backend = await fake(page, PROFILES());
  await openForWork(page);
  await fillIn(page);
  await link(page, "Cancel").click();
  await expect(profile(page, "work")).toContainText("No servers yet");
  expect(backend.requests.map(({ request }) => request)).not.toContain("POST /api/servers");
});

test("while a server is checked, it says so and can't be sent again", async ({ page }) => {
  const backend = await fake(page, PROFILES());
  const release = await holdAnswers(page, "/api/servers");
  await openForWork(page);
  await fillIn(page);
  await Promise.all([page.keyboard.press("Enter"), page.keyboard.press("Enter")]);
  await expect(button(page, "Checking…")).toBeDisabled();
  await page.keyboard.press("Enter");
  await button(page, "Checking…").click({ force: true });
  release();
  await expect(profile(page, "work")).toContainText("maps");
  expect(backend.requests.filter(({ request }) => request === "POST /api/servers")).toHaveLength(1);
});

test("a page you went to while the server was checked stays open", async ({ page }) => {
  await fake(page, PROFILES());
  const release = await holdAnswers(page, "/api/servers");
  await openForWork(page);
  await fillIn(page);
  await page.keyboard.press("Enter");
  await link(page, "Cancel").click();
  await link(page, "home").click();
  release();
  await expect.poll(() => page.evaluate(() => performance.getEntriesByName(`${origin}/api/servers`).length)).toBe(1);
  await page.waitForLoadState("networkidle");
  await expect(profile(page, "home")).toBeVisible();
  await link(page, "work").click();
  await expect(profile(page, "work")).toContainText("maps");
});

test("a server that was refused says why, and keeps what was typed", async ({ page }) => {
  const sentence = "That server needs a sign-in.";
  const backend = await fake(page, { ...PROFILES(), refuse: { "POST /api/servers": [422, sentence] } });
  await openForWork(page);
  await fillIn(page);
  await button(page, "Add server").click();
  await expect(page.getByRole("alert")).toHaveText(sentence);
  await expect(field(page, "Server URL")).toHaveValue("https://maps.example/mcp");
  await expect(field(page, "Name")).toHaveValue("maps");
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);

  backend.refuse = {};
  await button(page, "Add server").dblclick();
  await expect(profile(page, "work")).toContainText("maps");
  expect(backend.requests.filter(({ request }) => request === "POST /api/servers")).toHaveLength(2);
});

test("what was typed is still there when the session has ended and you sign in again", async ({ page }) => {
  const backend = await fake(page, PROFILES());
  await openForWork(page);
  await fillIn(page);
  backend.state = "signed_out";
  await button(page, "Add server").click();
  await expect(field(page, "Password")).toBeFocused();
  await expect(field(page, "Server URL")).toBeHidden();

  await field(page, "Password").fill("made up password");
  await page.keyboard.press("Enter");
  await expect(field(page, "Server URL")).toHaveValue("https://maps.example/mcp");
  await expect(page.getByRole("alert")).toHaveCount(0);
  await button(page, "Add server").click();
  await expect(profile(page, "work")).toContainText("maps");
});

test("a new server for a profile that isn't there says so", async ({ page }) => {
  await fake(page, PROFILES());
  await page.goto("/profiles/no-such-profile/add-server");
  await expect(page.getByRole("heading", { name: "There's no page here" })).toBeVisible();
});

for (const width of [1280, 390]) {
  test(`a long name and a long reason fit on a page ${width} pixels wide`, async ({ page }) => {
    await page.setViewportSize({ width, height: 800 });
    const reason = `${"x".repeat(300)} can't be reached.`;
    await fake(page, { profiles: [made("W".repeat(60))], refuse: { "POST /api/servers": [422, reason] } });
    await page.goto("/");
    await link(page, "Add server").click();
    await fillIn(page);
    await button(page, "Add server").click();
    await expect(page.getByRole("alert")).toHaveText(reason);
    await nothingSticksOut(page);
  });
}

test.describe("on a phone", () => {
  test.use({ hasTouch: true, isMobile: true, viewport: { width: 390, height: 844 } });

  test("the text in a field is big enough that the page doesn't zoom in", async ({ page }) => {
    await fake(page, PROFILES());
    await openForWork(page);
    await expect(field(page, "Server URL")).toBeVisible();
    for (const box of await page.getByRole("textbox").all()) await expect(box).toHaveCSS("font-size", "16px");
  });
});
