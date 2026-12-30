import { AxeBuilder } from "@axe-core/playwright";
import { expect, type Page, test } from "@playwright/test";
import { fake } from "./fake";

test.use({ locale: "en-US", timezoneId: "America/New_York" });

// This year, and just before midnight on the last day of it in New York.
test.beforeEach(({ page }) => page.clock.setFixedTime("2027-01-01T04:30:00Z"));

const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
const field = (page: Page, name: string) => page.getByLabel(name, { exact: true });
const profile = (page: Page, name: string) => page.getByRole("region", { name, exact: true });

const made = (name: string) => ({ id: `id-of-${name}`, name, url: `https://machine.example/p/${name}/mcp`, servers: [], apps: [] });
const app = (id: string, name = "Claude Code") => ({ id, name, connected_at: "2026-12-20T15:04:00Z", last_used_at: "2026-12-28T04:30:00Z" });

/** Holds back every answer to this request until it's called. */
async function hold(page: Page, address: string) {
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
  await expect(profile(page, "trip").getByRole("listitem")).toHaveText([/maps.*https:\/\/maps\.example\/mcp/]);
  await expect(profile(page, "general").getByRole("listitem")).toHaveCount(0);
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
  const release = await hold(page, "/api/servers");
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

test("a double click on Remove leaves the app that moves up into its place", async ({ page }) => {
  const backend = await fake(page, { profiles: [{ ...made("general"), apps: [app("1"), app("2", "Codex")] }] });
  await page.goto("/");
  const items = profile(page, "general").getByRole("listitem");
  const { x, y } = (await items.first().getByRole("button").boundingBox())!;
  await page.mouse.click(x + 5, y + 5);
  await expect(items).toHaveText([/Codex/]);
  await page.mouse.move(x + 5, y + 5);
  await page.mouse.down({ clickCount: 2 });
  await page.mouse.up({ clickCount: 2 });
  await expect(items).toHaveText([/Codex/]);
  // A click of its own still works.
  await items.getByRole("button").click();
  await expect(items).toHaveCount(0);
  expect(backend.requests.filter(({ request }) => request.startsWith("DELETE"))).toHaveLength(2);
});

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

test("an app shows when it was connected and last used, with the year if it isn't this one", async ({ page }) => {
  const old = { ...app("3", "Old one"), connected_at: "2026-01-01T04:59:00Z", last_used_at: "2026-01-01T05:00:00Z" };
  await fake(page, { profiles: [{ ...made("general"), apps: [app("1"), { ...app("2", "Codex"), last_used_at: null }, old] }] });
  await page.goto("/");
  await expect(profile(page, "general").getByRole("listitem")).toHaveText([
    /Claude Code.*Connected Dec 20, 10:04\sAM.*Last used Dec 27, 11:30\sPM/,
    /Codex.*Connected Dec 20, 10:04\sAM.*Not used yet/,
    /Old one.*Connected Dec 31, 2025, 11:59\sPM.*Last used Jan 1, 12:00\sAM/,
  ]);
});

test("Remove takes away the right one of two with the same name", async ({ page }) => {
  const second = { ...app("b/2"), connected_at: "2026-12-21T15:04:00Z" };
  const backend = await fake(page, { profiles: [{ ...made("general"), apps: [app("a/1"), second] }], refuse: { "DELETE /api/apps/{id}": [500, "That didn't work."] } });
  await page.goto("/");
  const items = profile(page, "general").getByRole("listitem");
  const remove = items.filter({ hasText: "Dec 21" }).getByRole("button", { name: "Remove", exact: true });
  await expect(remove).toHaveAccessibleDescription(/^Claude Code Connected Dec 21/);
  await remove.press("Enter");
  await expect(items.filter({ hasText: "Dec 21" }).getByRole("alert")).toHaveText("That didn't work.");
  // While it was busy, the button kept the keyboard's place.
  await expect(remove).toBeFocused();
  await expect(page.getByRole("alert")).toHaveCount(1);

  backend.refuse = {};
  await remove.click();
  await expect(items).toHaveText([/Dec 20/]);
  expect(backend.profiles[0]!.apps.map(({ id }) => id)).toEqual(["a/1"]);
});

test("a profile's URL can be copied", async ({ page, context }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await fake(page, { profiles: [made("general"), made("trip")] });
  await page.goto("/");
  await profile(page, "trip").getByRole("button", { name: "Copy URL" }).click();
  await expect(profile(page, "trip").getByRole("button", { name: "Copied" })).toBeVisible();
  await expect(profile(page, "general").getByRole("button", { name: "Copy URL", exact: true })).toBeVisible();
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe("https://machine.example/p/trip/mcp");
});

test("a URL that can't be copied says so", async ({ page }) => {
  await page.addInitScript(() => {
    navigator.clipboard.writeText = () => Promise.reject(new Error("not allowed"));
  });
  await fake(page, { profiles: [made("general")] });
  await page.goto("/");
  await profile(page, "general").getByRole("button", { name: "Copy URL" }).click();
  await expect(profile(page, "general").getByRole("alert")).toContainText("Copy it by hand");
});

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
  await expect(profile(page, "work")).toContainText("maps");
});

test("Sign out shows the sign-in and none of the profiles", async ({ page }) => {
  await fake(page, { profiles: [made("general")] });
  await page.goto("/");
  await expect(profile(page, "general")).toBeVisible();
  await button(page, "Sign out").click();
  await expect(field(page, "Password")).toBeVisible();
  await expect(page.getByText("general")).toHaveCount(0);
});

test("profiles that can't be loaded say so, and can be asked for again", async ({ page }) => {
  const backend = await fake(page, { profiles: [made("general")], refuse: { "GET /api/profiles": [500, "Something went wrong."] } });
  await page.goto("/");
  await expect(page.getByRole("alert")).toHaveText("Something went wrong.");
  await expect(button(page, "Add server")).toHaveCount(0);
  backend.refuse = {};
  await button(page, "Try again").click();
  await expect(profile(page, "general")).toBeVisible();
  await expect(page.getByRole("alert")).toHaveCount(0);
});

for (const width of [1280, 390]) {
  test(`long names and many servers fit on a page ${width} pixels wide`, async ({ page }) => {
    await page.setViewportSize({ width, height: 800 });
    const long = "W".repeat(60);
    const servers = Array.from({ length: 30 }, (_, i) => ({ name: `${i}`.padEnd(60, "m"), url: `https://${"maps".repeat(15)}.example/mcp?part=${i}` }));
    const wide = { ...made(long), servers, apps: [app("1", "X".repeat(200)), app("2")] };
    await fake(page, { profiles: [wide, made("trip")], refuse: { "POST /api/servers": [422, `${"x".repeat(300)} can't be reached.`] } });
    await page.goto("/");
    await field(page, "Server URL").fill("https://maps.example/mcp");
    await field(page, "Name").fill("maps");
    await page.getByRole("combobox", { name: "Profile", exact: true }).selectOption("trip");
    await button(page, "Add server").click();
    await expect(page.getByRole("alert")).toBeVisible();
    await expect(profile(page, long).getByRole("listitem")).toHaveCount(32);

    // Every line of text stays inside the block that holds it, and every block inside the window.
    const outside = await page.evaluate(() => {
      const found: string[] = [];
      const texts = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
      while (texts.nextNode()) {
        const text = texts.currentNode as Text;
        const range = document.createRange();
        range.selectNodeContents(text);
        const block = text.parentElement!.closest("p, h1, h2, label, button, li");
        if (!block) continue;
        const { right } = block.getBoundingClientRect();
        if (range.getBoundingClientRect().right > right + 1 || right > innerWidth) found.push(text.data);
      }
      return found;
    });
    expect(outside).toEqual([]);
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(width);
  });
}

test.describe("on a phone", () => {
  test.use({ hasTouch: true, isMobile: true, viewport: { width: 390, height: 844 } });

  test("the text in a field is big enough that the page doesn't zoom in", async ({ page }) => {
    await fake(page, { profiles: [made("general")] });
    await page.goto("/");
    await expect(field(page, "Server URL")).toBeVisible();
    for (const box of await page.locator("input, select").all()) await expect(box).toHaveCSS("font-size", "16px");
  });
});
