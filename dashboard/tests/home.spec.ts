import { AxeBuilder } from "@axe-core/playwright";
import { expect, type Page, test } from "@playwright/test";
import { fake } from "./fake";
import { nothingSticksOut } from "./layout";

const NOW_IN_NEW_YORK = "Dec 31, 2026, 11:30 PM";
test.use({ locale: "en-US", timezoneId: "America/New_York" });
test.beforeEach(({ page }) => page.clock.setFixedTime(`${NOW_IN_NEW_YORK} GMT-0500`));

const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
const link = (page: Page, name: string) => page.getByRole("link", { name, exact: true });
const field = (page: Page, name: string) => page.getByLabel(name, { exact: true });
const profile = (page: Page, name: string) => page.getByRole("region", { name, exact: true });
const tabs = (page: Page) => page.getByRole("navigation", { name: "Profiles" });
const app = (page: Page, name: string) => page.getByRole("listitem").filter({ hasText: name });

const made = (name: string) => ({
  id: `id-of-${name}`,
  name,
  url: `https://machine.example/p/${name}/mcp`,
  logins: [],
  apps: [],
});
const connected = (name: string, last_used_at: string | null = "2026-12-28T04:30:00Z") => ({
  id: `id/of ${name}`,
  name,
  connected_at: "2026-12-20T15:04:00Z",
  last_used_at,
});

async function askToRemove(page: Page, name: string) {
  await button(page, `More for ${name}`).click();
  await page.getByRole("menuitem", { name: "Remove", exact: true }).click();
  return page.getByRole("dialog", { name: `Remove ${name}?`, exact: true });
}

test.afterEach(async ({ page }) => {
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
});

test("with nothing added yet, it shows the three first steps, and the first one can be done there", async ({
  page,
}) => {
  await fake(page, {});
  await page.goto("/");
  await expect(page.getByRole("listitem")).toHaveText([/Make profile/, /Add server/, /Connect app/]);
  await expect(button(page, "New profile")).toHaveCount(0);

  await expect(field(page, "Profile name")).toBeFocused();
  await expect(field(page, "Profile name")).toHaveValue("general");
  await field(page, "Profile name").fill("trip");
  await button(page, "Make profile").click();
  await expect(profile(page, "trip")).toContainText("https://machine.example/p/trip/mcp");
  await expect(page.getByText("Set up MCP Trunk")).toHaveCount(0);
});

test("one profile shows at a time, and its tab has an address of its own", async ({ page }) => {
  const [home, work] = [made("home"), made("work")];
  await fake(page, {
    profiles: [
      { ...home, apps: [connected("Codex")] },
      { ...work, apps: [connected("Claude Code")] },
    ],
  });
  await page.goto("/");
  await expect(profile(page, "home")).toContainText("Codex");
  await expect(profile(page, "work")).toHaveCount(0);
  await expect(link(page, "home")).toHaveAttribute("aria-current", "page");

  await link(page, "work").click();
  await expect(profile(page, "work")).toContainText("Claude Code");
  await expect(profile(page, "home")).toHaveCount(0);
  await expect(tabs(page).locator("[aria-current]")).toHaveText(["work"]);

  await page.reload();
  await expect(profile(page, "work")).toBeVisible();
  await page.goBack();
  await expect(profile(page, "home")).toBeVisible();
});

test("the address of a profile that isn't there says so", async ({ page }) => {
  await fake(page, { profiles: [made("home")] });
  await page.goto("/profiles/no-such-profile");
  await expect(page.getByRole("heading", { name: "There's no page here" })).toBeVisible();
  await expect(profile(page, "home")).toHaveCount(0);
});

test("a new profile opens as soon as it's made", async ({ page }) => {
  await fake(page, { profiles: [made("general")] });
  await page.goto("/");
  await button(page, "New profile").click();
  await expect(field(page, "Profile name")).toBeFocused();
  await page.keyboard.type("trap");
  await page.keyboard.press("Escape");
  await button(page, "New profile").click();
  await expect(field(page, "Profile name")).toHaveValue("");
  await page.keyboard.type("trip");
  await page.keyboard.press("Enter");
  await expect(profile(page, "trip")).toContainText("https://machine.example/p/trip/mcp");
  await expect(tabs(page).getByRole("link")).toHaveText(["general", "trip"]);
});

for (const { where, profiles } of [
  { where: "the first steps", profiles: [] },
  { where: "the dialog", profiles: [made("general")] },
]) {
  test(`in ${where}, a profile that was refused keeps its name and says why`, async ({ page }) => {
    const sentence = "There's already a profile with this name.";
    const backend = await fake(page, { profiles, refuse: { "POST /api/profiles": [422, sentence] } });
    await page.goto("/");
    if (profiles.length > 0) await button(page, "New profile").click();
    await field(page, "Profile name").fill("trip");
    await button(page, "Make profile").click();
    await expect(page.getByRole("alert")).toHaveText(sentence);
    await expect(field(page, "Profile name")).toHaveValue("trip");
    expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);

    backend.refuse = {};
    await button(page, "Make profile").dblclick();
    await expect(profile(page, "trip")).toBeVisible();
    await expect(page.getByRole("alert")).toHaveCount(0);
    expect(backend.requests.filter(({ request }) => request === "POST /api/profiles")).toHaveLength(2);
  });
}

test("a profile without logins or apps says what to do", async ({ page }) => {
  await fake(page, { profiles: [made("general")] });
  await page.goto("/");
  await expect(profile(page, "general")).toContainText(
    "No apps yet. Give one this URL, and it signs in through your browser.",
  );
  await expect(profile(page, "general")).toContainText("No logins yet.");
  await profile(page, "general").getByRole("link", { name: "Add one" }).click();
  await expect(page.getByRole("heading", { name: "New login" })).toBeVisible();
});

test("an app shows when it was last used: the time if that's today, and the year if it isn't this one", async ({
  page,
}) => {
  const apps = [
    connected("Today", "2026-12-31T05:00:00Z"),
    connected("Yesterday", "2026-12-31T04:59:00Z"),
    connected("This year", "2026-01-01T05:00:00Z"),
    connected("Last year", "2026-01-01T04:59:00Z"),
    connected("Never", null),
  ];
  await fake(page, { profiles: [{ ...made("general"), apps }] });
  await page.goto("/");
  await expect(profile(page, "general").getByRole("listitem")).toHaveText([
    /^Today used 12:00\sAM/,
    /^Yesterday used Dec 30(?!,)/,
    /^This year used Jan 1(?!,)/,
    /^Last year used Dec 31, 2025/,
    /^Never not used yet/,
  ]);
});

test("on a page left open past midnight, yesterday's time becomes a date", async ({ page }) => {
  await page.clock.install({ time: "2027-01-02T04:50:00Z" });
  const apps = [connected("Codex", "2027-01-02T04:00:00Z")];
  await fake(page, { profiles: [{ ...made("general"), apps }] });
  await page.goto("/");
  await expect(app(page, "Codex")).toHaveText(/used 11:00\sPM/);
  await page.clock.runFor(11 * 60_000);
  await expect(app(page, "Codex")).toHaveText(/used Jan 1/);
});

test("removing an app asks first, and takes away only that one", async ({ page }) => {
  const backend = await fake(page, {
    profiles: [{ ...made("general"), apps: [connected("Claude Code"), connected("Codex")] }],
  });
  await page.goto("/");
  let dialog = await askToRemove(page, "Codex");
  await expect(dialog).toContainText("general");
  await expect(dialog.getByRole("button", { name: "Cancel" })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(dialog).toBeHidden();
  await expect(app(page, "Codex")).toBeVisible();

  dialog = await askToRemove(page, "Codex");
  await dialog.getByRole("button", { name: "Remove" }).dblclick();
  await expect(app(page, "Codex")).toHaveCount(0);
  await expect(app(page, "Claude Code")).toBeVisible();
  expect(backend.requests.filter(({ request }) => request.startsWith("DELETE"))).toEqual([
    { request: "DELETE /api/apps/id%2Fof%20Codex", query: "", body: null },
  ]);
});

test("an app that couldn't be removed is still there, and the dialog says why", async ({ page }) => {
  await fake(page, {
    profiles: [{ ...made("general"), apps: [connected("Codex")] }],
    refuse: { "DELETE /api/apps/{id}": [503, "That didn't work."] },
  });
  await page.goto("/");
  const dialog = await askToRemove(page, "Codex");
  await dialog.getByRole("button", { name: "Remove" }).click();
  await expect(dialog.getByRole("alert")).toHaveText("That didn't work.");
  await page.keyboard.press("Escape");
  await expect(app(page, "Codex")).toBeVisible();
});

test("a profile's URL can be copied", async ({ page, context }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await fake(page, { profiles: [made("general"), made("trip")] });
  await page.goto("/");
  await link(page, "trip").click();
  await profile(page, "trip").getByRole("button", { name: "Copy URL" }).click();
  await expect(button(page, "Copied")).toBeVisible();
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe("https://machine.example/p/trip/mcp");

  await expect(button(page, "Copy URL")).toBeVisible();
});

test("a URL that can't be copied says so, only at its profile", async ({ page }) => {
  await page.addInitScript(() => {
    navigator.clipboard.writeText = () => Promise.reject(new Error("not allowed"));
  });
  await fake(page, { profiles: [made("general"), made("trip")] });
  await page.goto("/profiles/id-of-general");
  await button(page, "Copy URL").click();
  await expect(profile(page, "general").getByRole("alert")).toContainText("Copy it by hand");

  await link(page, "trip").click();
  await expect(profile(page, "trip")).toBeVisible();
  await expect(page.getByRole("alert")).toHaveCount(0);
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
  const backend = await fake(page, {
    profiles: [made("general")],
    refuse: { "GET /api/profiles": [503, "Something went wrong."] },
  });
  await page.goto("/");
  await expect(page.getByRole("alert")).toHaveText("The profiles couldn't be loaded. Something went wrong.");
  await expect(button(page, "New profile")).toHaveCount(0);
  backend.refuse = {};
  await button(page, "Try again").click();
  await expect(profile(page, "general")).toBeVisible();
  await expect(page.getByRole("alert")).toHaveCount(0);
});

for (const width of [1280, 390]) {
  test(`long names and many logins fit on a page ${width} pixels wide`, async ({ page }) => {
    await page.setViewportSize({ width, height: 800 });
    const long = "W".repeat(60);
    const tools = (["read", "change", "delete"] as const).map((effect) => ({
      name: effect.repeat(25),
      effect,
      description: "",
    }));
    const logins = Array.from({ length: 30 }, (_, i) => ({
      id: i,
      name: `${i}`.padEnd(60, "m"),
      server: `https://${"maps".repeat(15)}${i >> 1}.example`,
      tools,
      account: `${"sam".repeat(30)}@maps.example`,
      kind: "sign_in" as const,
      own_client: false,
      permissions: [],
      note: "",
      problem: "client_id" as const,
      reason: null,
      tools_from: null,
    }));
    const inside = logins.map(({ id }) => ({ login: id, tools_off: tools.slice(1).map(({ name }) => name) }));
    const apps = [connected("X".repeat(200)), connected("Codex")];
    const others = Array.from({ length: 12 }, (_, i) => made(`profile number ${i}`));
    await fake(page, { logins, profiles: [{ ...made(long), logins: inside, apps }, ...others] });
    await page.goto("/");
    await expect(profile(page, long).getByRole("listitem")).toHaveCount(32);
    await nothingSticksOut(page);
    await page.getByRole("button", { name: logins[0]!.name, exact: true }).click();
    await expect(page.getByRole("switch")).toHaveCount(6);
    await nothingSticksOut(page);
  });
}
