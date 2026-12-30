import { AxeBuilder } from "@axe-core/playwright";
import { expect, type Page, test } from "@playwright/test";
import { fake } from "./fake";

const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
const field = (page: Page, name: string) => page.getByLabel(name, { exact: true });
const profile = (page: Page, name: string) => page.getByRole("region", { name, exact: true });

const made = (name: string) => ({ id: `id-of-${name}`, name, url: `https://machine.example/p/${name}/mcp`, servers: [], apps: [] });

test.afterEach(async ({ page }) => {
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
});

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

test("with nothing added yet, it says the three first steps", async ({ page }) => {
  const backend = await fake(page, {});
  await page.goto("/");
  await expect(page.getByRole("listitem")).toHaveText([/profile/, /server/, /app/]);
  await expect(button(page, "Add server")).toBeDisabled();
  await expect(page.getByRole("combobox", { name: "Profile" })).toBeDisabled();
  await field(page, "Server URL").fill("https://maps.example/mcp");
  await field(page, "Name").fill("maps");
  await field(page, "Name").press("Enter");

  await field(page, "Profile name").fill("trip");
  await button(page, "Make profile").click();
  await expect(profile(page, "trip")).toBeVisible();
  await expect(page.getByText("Make a profile")).toHaveCount(0);
  await expect(button(page, "Add server")).toBeEnabled();
  expect(backend.requests.filter(({ request }) => request === "POST /api/servers")).toEqual([]);
});

test("a new profile and a new server show without reloading", async ({ page }) => {
  const backend = await fake(page, { profiles: [made("general")] });
  await page.goto("/");
  await field(page, "Profile name").fill("trip");
  await button(page, "Make profile").click();
  await expect(profile(page, "trip")).toContainText("https://machine.example/p/trip/mcp");
  await expect(field(page, "Profile name")).toHaveValue("");

  await field(page, "Server URL").fill("https://maps.example/mcp");
  await field(page, "Name").fill("maps");
  await page.getByRole("combobox", { name: "Profile", exact: true }).selectOption("trip");
  await button(page, "Add server").click();
  await expect(profile(page, "trip").getByRole("listitem")).toHaveText(["mapsmaps.example/mcp"]);
  await expect(field(page, "Server URL")).toHaveValue("");
  await expect(field(page, "Name")).toHaveValue("");
  expect(backend.requests).toContainEqual({
    request: "POST /api/servers",
    query: "",
    body: { url: "https://maps.example/mcp", name: "maps", profile: "trip" },
  });
});

test("the rule for a server's name is said before you pick one", async ({ page }) => {
  await fake(page, { profiles: [made("general")] });
  await page.goto("/");
  await expect(field(page, "Name")).toHaveAccessibleDescription(/16 characters.*can't change/);
});

test("a server never goes to a profile that you didn't pick", async ({ page }) => {
  const backend = await fake(page, { profiles: [made("home"), made("work")] });
  await page.goto("/");
  await field(page, "Server URL").fill("https://maps.example/mcp");
  await field(page, "Name").fill("maps");
  await button(page, "Add server").click();
  await expect(page.getByRole("combobox", { name: "Profile", exact: true })).toBeFocused();
  expect(backend.requests.map(({ request }) => request)).not.toContain("POST /api/servers");
});

test("while a server is checked, it says so and can't be sent again", async ({ page }) => {
  const backend = await fake(page, { profiles: [made("general")] });
  const release = await holdAnswers(page, "/api/servers");
  await page.goto("/");
  await field(page, "Server URL").fill("https://maps.example/mcp");
  await field(page, "Name").fill("maps");
  await page.keyboard.press("Enter");
  await expect(button(page, "Checking…")).toBeDisabled();
  await page.keyboard.press("Enter");
  await button(page, "Checking…").click({ force: true });
  release();
  await expect(profile(page, "general")).toContainText("maps");
  await expect(button(page, "Add server")).toBeEnabled();
  expect(backend.requests.filter(({ request }) => request === "POST /api/servers")).toHaveLength(1);
});

for (const { how, send } of [
  { how: "a double click", send: (page: Page, name: string) => button(page, name).dblclick() },
  { how: "Enter pressed twice", send: (page: Page) => Promise.all([page.keyboard.press("Enter"), page.keyboard.press("Enter")]) },
]) {
  test(`${how} sends a form once`, async ({ page }) => {
    const backend = await fake(page, { profiles: [made("general")] });
    await page.goto("/");
    await field(page, "Profile name").fill("trip");
    await send(page, "Make profile");
    await expect(profile(page, "trip")).toBeVisible();
    await page.getByRole("combobox", { name: "Profile", exact: true }).selectOption("trip");
    await field(page, "Server URL").fill("https://maps.example/mcp");
    await field(page, "Name").fill("maps");
    await send(page, "Add server");
    await expect(profile(page, "trip")).toContainText("maps");
    const changes = backend.requests.filter(({ request }) => request.startsWith("POST"));
    expect(changes.map(({ request }) => request)).toEqual(["POST /api/profiles", "POST /api/servers"]);
  });
}

for (const { request, sentence, fields, name } of [
  { request: "POST /api/profiles", sentence: "There's already a profile with that name.", fields: ["Profile name"], name: "Make profile" },
  { request: "POST /api/servers", sentence: "That server needs a sign-in.", fields: ["Server URL", "Name"], name: "Add server" },
] as const) {
  test(`${name} says why it was refused, and keeps what was typed`, async ({ page }) => {
    const backend = await fake(page, { profiles: [made("general")], refuse: { [request]: [422, sentence] } });
    await page.goto("/");
    for (const label of fields) await field(page, label).fill(`my ${label}`);
    await button(page, name).click();
    const form = page.locator("form").filter({ has: button(page, name) });
    await expect(form.getByRole("alert")).toHaveText(sentence);
    await expect(page.getByRole("alert")).toHaveCount(1);
    for (const label of fields) await expect(field(page, label)).toHaveValue(`my ${label}`);
    expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);

    backend.refuse = {};
    await button(page, name).click();
    await expect(page.getByRole("alert")).toHaveCount(0);
    for (const label of fields) await expect(field(page, label)).toHaveValue("");
  });
}

test("what was typed is still there when the session has ended and you sign in again", async ({ page }) => {
  const backend = await fake(page, { profiles: [made("home"), made("work")] });
  await page.goto("/");
  await field(page, "Profile name").fill("half a na");
  await field(page, "Server URL").fill("https://maps.example/mcp");
  await field(page, "Name").fill("maps");
  await page.getByRole("combobox", { name: "Profile", exact: true }).selectOption("work");
  backend.state = "signed_out";
  await button(page, "Add server").click();
  await expect(field(page, "Password")).toBeFocused();
  await expect(profile(page, "home")).toBeHidden();

  await field(page, "Password").fill("made up password");
  await page.keyboard.press("Enter");
  await expect(profile(page, "home")).toBeVisible();
  await expect(field(page, "Server URL")).toHaveValue("https://maps.example/mcp");
  await expect(field(page, "Profile name")).toHaveValue("half a na");
  await expect(page.getByRole("alert")).toHaveCount(0);
  await button(page, "Add server").click();
  await page.getByRole("link", { name: "work", exact: true }).click();
  await expect(profile(page, "work")).toContainText("maps");
});

test.describe("on a phone", () => {
  test.use({ hasTouch: true, isMobile: true, viewport: { width: 390, height: 844 } });

  test("the text in a field is big enough that the page doesn't zoom in", async ({ page }) => {
    await fake(page, { profiles: [made("general")] });
    await page.goto("/");
    await expect(field(page, "Server URL")).toBeVisible();
    for (const box of await page.locator("input, select").all()) await expect(box).toHaveCSS("font-size", "16px");
  });
});
