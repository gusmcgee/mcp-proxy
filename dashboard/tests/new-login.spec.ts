import { AxeBuilder } from "@axe-core/playwright";
import { expect, type Page, test } from "@playwright/test";
import { fake } from "./fake";
import { nothingSticksOut } from "./layout";
import { APP, login, LOGINS, OPEN_AGAIN, profile as made } from "./sample";

const URL_TYPED = "https://maps.example/mcp";
const KEY = "made-up-key";
const IN_NO_PROFILE = "No app can use this login until it's in a profile.";

const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
const link = (page: Page, name: string) => page.getByRole("link", { name, exact: true });
const field = (page: Page, name: string) => page.getByLabel(name, { exact: true });
const box = (page: Page, name: string) => page.getByRole("checkbox", { name, exact: true });
const profile = (page: Page, name: string) => page.getByRole("region", { name, exact: true });
const sent = (backend: { requests: { request: string; body: unknown }[] }, request: string) =>
  backend.requests.filter((one) => one.request === request).map(({ body }) => body);

const PROFILES = () => ({ profiles: [made("home"), made("work")] });
const WANTS_A_KEY = { needs: "key", tools: null } as const;

async function openForWork(page: Page) {
  await page.goto("/");
  await link(page, "work").click();
  await link(page, "New login").click();
}

async function check(page: Page) {
  await field(page, "Server URL").fill(URL_TYPED);
  await button(page, "Check").click();
  await expect(field(page, "Name")).toBeVisible();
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

test("an open server needs a URL and a name, and its login goes to the profile it was opened from", async ({
  page,
}) => {
  const backend = await fake(page, { ...PROFILES(), found: { needs: "nothing", tools: login("calendar_home").tools } });
  await openForWork(page);
  await expect(page.getByRole("heading", { name: "New login" })).toBeVisible();
  await expect(field(page, "Server URL")).toBeFocused();
  await expect(field(page, "Name")).toHaveCount(0);
  await field(page, "Server URL").fill(URL_TYPED);
  await page.keyboard.press("Enter");

  await expect(field(page, "Name")).toBeFocused();
  await expect(page.getByRole("radio", { name: "Not needed" })).toBeChecked();
  await expect(field(page, "Key")).toHaveCount(0);
  await expect(box(page, "work")).toBeChecked();
  await expect(box(page, "home")).not.toBeChecked();
  await field(page, "Name").fill("maps");
  await button(page, "Add login").click();
  await expect(profile(page, "work")).toContainText("maps.example");
  expect(sent(backend, "POST /api/logins/check")).toEqual([{ url: URL_TYPED }]);
  expect(sent(backend, "POST /api/logins")).toEqual([
    { url: URL_TYPED, name: "maps", note: "", profiles: ["id-of-work"] },
  ]);
  await link(page, "home").click();
  await expect(profile(page, "home")).toContainText("No logins yet");
});

test("a server that wants a key gets the key, with a note and the profiles you pick", async ({ page }) => {
  const backend = await fake(page, { ...PROFILES(), found: WANTS_A_KEY });
  await page.goto("/logins");
  await link(page, "New login").click();
  await expect(page.getByRole("heading", { name: "New login" })).toBeVisible();
  await expect(link(page, "Logins")).toHaveAttribute("aria-current", "page");
  await check(page);
  await expect(page.getByRole("radio", { name: "With a key" })).toBeChecked();
  await expect(field(page, "Key")).toBeFocused();
  for (const name of ["home", "work"]) await expect(box(page, name)).not.toBeChecked();
  await field(page, "Key").fill(KEY);
  await field(page, "Name").fill("maps");
  await expect(field(page, "Note to apps")).toHaveAccessibleDescription(/Apps read it when they start/);
  await field(page, "Note to apps").fill("For trips");
  await box(page, "home").check();
  await box(page, "work").check();
  await box(page, "home").uncheck();
  await button(page, "Add login").click();
  await expect(page).toHaveURL("/logins");
  await expect(profile(page, "maps")).toContainText("For trips");
  expect(sent(backend, "POST /api/logins")).toEqual([
    { url: URL_TYPED, name: "maps", note: "For trips", profiles: ["id-of-work"], key: KEY },
  ]);
});

test("a key can go in another header", async ({ page }) => {
  const backend = await fake(page, { ...PROFILES(), found: WANTS_A_KEY });
  await page.goto("/new-login");
  await check(page);
  await field(page, "Key").fill(KEY);
  await expect(field(page, "Header")).toHaveAccessibleDescription(/Authorization/);
  await field(page, "Header").fill("X-API-Key");
  await field(page, "Name").fill("maps");
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL("/logins");
  expect(sent(backend, "POST /api/logins")).toMatchObject([{ key: KEY, key_header: "X-API-Key" }]);
});

test("the way to sign in can be picked by hand, and a key that isn't used isn't sent", async ({ page }) => {
  const backend = await fake(page, PROFILES());
  await page.goto("/new-login");
  await check(page);
  await page.getByText("With a key").click();
  await field(page, "Key").fill(KEY);
  await field(page, "Header").fill("X-API-Key");
  await page.getByRole("radio", { name: "With a key" }).press("ArrowRight");
  await expect(page.getByRole("radio", { name: "Not needed" })).toBeChecked();
  await expect(field(page, "Key")).toHaveCount(0);
  await field(page, "Name").fill("maps");
  await button(page, "Add login").click();
  await expect(page).toHaveURL("/logins");
  expect(sent(backend, "POST /api/logins")).toEqual([{ url: URL_TYPED, name: "maps", note: "", profiles: [] }]);
});

test("browsers don't fill the dashboard's own password into the key", async ({ page }) => {
  await fake(page, { ...PROFILES(), found: WANTS_A_KEY });
  await page.goto("/new-login");
  await check(page);
  await expect(field(page, "Key")).toHaveAttribute("type", "password");
  await expect(field(page, "Key")).toHaveAttribute("autocomplete", "new-password");
});

test("the address is saved as the backend understood it, and another one has to be checked again", async ({ page }) => {
  const backend = await fake(page, PROFILES());
  await page.goto("/new-login");
  await field(page, "Server URL").fill("HTTPS://Maps.example/mcp");
  await button(page, "Check").click();
  await expect(field(page, "Server URL")).toHaveValue(URL_TYPED);
  await expect(button(page, "Check")).toHaveCount(0);
  await field(page, "Name").fill("maps");

  await field(page, "Server URL").fill("https://elsewhere.example/mcp");
  await expect(button(page, "Add login")).toHaveCount(0);
  await page.keyboard.press("Enter");
  await expect(field(page, "Name")).toHaveValue("maps");
  await button(page, "Add login").click();
  await expect(page).toHaveURL("/logins");
  expect(sent(backend, "POST /api/logins")).toMatchObject([{ url: "https://elsewhere.example/mcp" }]);
});

test("a key typed for one address isn't kept for another", async ({ page }) => {
  await fake(page, { ...PROFILES(), found: WANTS_A_KEY });
  await page.goto("/new-login");
  await check(page);
  await field(page, "Key").fill(KEY);
  await field(page, "Header").fill("X-API-Key");
  await field(page, "Server URL").fill("https://elsewhere.example/mcp");
  await button(page, "Check").click();
  await expect(field(page, "Key")).toHaveValue("");
  await expect(field(page, "Header")).toHaveValue("");
});

test("what was wrong with one address isn't said about another", async ({ page }) => {
  const backend = await fake(page, {
    ...PROFILES(),
    refuse: { "POST /api/logins": [422, "This server needs a sign-in, so it can't be added without one."] },
  });
  await page.goto("/new-login");
  await check(page);
  await field(page, "Name").fill("maps");
  await button(page, "Add login").click();
  await expect(page.getByRole("alert")).toHaveText(/needs a sign-in/);

  backend.refuse = { "POST /api/logins/check": [422, "Nothing answers there."] };
  await field(page, "Server URL").fill("https://elsewhere.example/mcp");
  await button(page, "Check").click();
  await expect(page.getByRole("alert")).toHaveText("Nothing answers there.");

  backend.refuse = {};
  await field(page, "Server URL").fill("https://third.example/mcp");
  await expect(page.getByRole("alert")).toHaveCount(0);
  await button(page, "Check").click();
  await expect(button(page, "Add login")).toBeVisible();
  await expect(page.getByRole("alert")).toHaveCount(0);
});

for (const { found, says } of [
  {
    found: { needs: "nothing", tools: login("mail_home").tools },
    says: "Its 30 tools will all be on. You turn off the ones you don't want on the profile's page.",
  },
  { found: WANTS_A_KEY, says: "All its tools will be on. You turn off the ones you don't want on the profile's page." },
  {
    found: { needs: "nothing", tools: [] },
    says: "All its tools will be on. You turn off the ones you don't want on the profile's page.",
  },
] as const) {
  test(`with ${found.tools?.length ?? "unknown"} tools, it says that all will be on`, async ({ page }) => {
    await fake(page, { ...PROFILES(), found: { ...found, tools: found.tools && [...found.tools] } });
    await page.goto("/new-login");
    await check(page);
    const profiles = page.getByRole("group", { name: "Profiles" });
    await expect(profiles).toHaveAccessibleDescription(IN_NO_PROFILE);
    await box(page, "home").check();
    await expect(profiles).toHaveAccessibleDescription(says);
  });
}

for (const { query, hint } of [
  { query: "?key=made-up-key-0001", hint: /^If this address has a key in it/ },
  { query: "?project=garden-2", hint: "" },
]) {
  test(`an address with "${query}" ${hint ? "gets" : "needs"} ${hint ? "a" : "no"} hint about keys`, async ({
    page,
  }) => {
    await fake(page, PROFILES());
    await page.goto("/new-login");
    await field(page, "Server URL").fill(`${URL_TYPED}${query}`);
    await button(page, "Check").click();
    await expect(field(page, "Name")).toBeVisible();
    await expect(field(page, "Server URL")).toHaveAccessibleDescription(hint);
  });
}

test("the rule for a login's name is said before you pick one", async ({ page }) => {
  await fake(page, PROFILES());
  await page.goto("/new-login");
  await check(page);
  await expect(field(page, "Name")).toHaveAccessibleDescription(/16 characters.*can't change/);
});

test("Cancel goes back to where it was opened, and adds nothing", async ({ page }) => {
  const backend = await fake(page, PROFILES());
  await openForWork(page);
  await check(page);
  await field(page, "Name").fill("maps");
  await link(page, "Cancel").click();
  await expect(profile(page, "work")).toContainText("No logins yet");
  await link(page, "Logins").click();
  await link(page, "New login").click();
  await link(page, "Cancel").click();
  await expect(page).toHaveURL("/logins");
  expect(sent(backend, "POST /api/logins")).toEqual([]);
});

test("a login for a profile with apps comes with the hint to open them again", async ({ page }) => {
  await fake(page, { profiles: [made("home"), made("work", [], [APP])] });
  await page.goto("/new-login");
  await check(page);
  await box(page, "home").check();
  await expect(page.getByText("All its tools will be on")).toBeVisible();
  await expect(page.getByText(OPEN_AGAIN)).toBeHidden();
  await box(page, "work").check();
  await expect(page.getByText(OPEN_AGAIN)).toBeVisible();
});

test("while it waits for an answer, it says so and can't be sent again", async ({ page }) => {
  const backend = await fake(page, PROFILES());
  const checked = await holdAnswers(page, "/api/logins/check");
  const added = await holdAnswers(page, "/api/logins");
  await page.goto("/profiles/id-of-work/new-login");
  await field(page, "Server URL").fill(URL_TYPED);
  await Promise.all([page.keyboard.press("Enter"), page.keyboard.press("Enter")]);
  await expect(button(page, "Checking…")).toBeDisabled();
  await expect(field(page, "Server URL")).not.toBeEditable();
  await button(page, "Checking…").click({ force: true });
  checked();
  await field(page, "Name").fill("maps");
  await Promise.all([page.keyboard.press("Enter"), page.keyboard.press("Enter")]);
  await expect(button(page, "Adding…")).toBeDisabled();
  await button(page, "Adding…").click({ force: true });
  added();
  await expect(profile(page, "work")).toContainText("maps");
  expect(sent(backend, "POST /api/logins/check")).toHaveLength(1);
  expect(sent(backend, "POST /api/logins")).toHaveLength(1);
});

test("a page you went to while the login was added stays open", async ({ page }) => {
  await fake(page, PROFILES());
  await openForWork(page);
  await check(page);
  await field(page, "Name").fill("maps");
  const release = await holdAnswers(page, "/api/logins");
  await page.keyboard.press("Enter");
  await link(page, "Cancel").click();
  await link(page, "home").click();
  release();
  await page.waitForLoadState("networkidle");
  await expect(profile(page, "home")).toBeVisible();
  await link(page, "work").click();
  await expect(profile(page, "work")).toContainText("maps");
});

test("a server that can't be used says why, and nothing more is asked", async ({ page }) => {
  const sentence = "Nothing answers at that address.";
  const backend = await fake(page, { ...PROFILES(), refuse: { "POST /api/logins/check": [422, sentence] } });
  await page.goto("/new-login");
  await field(page, "Server URL").fill(URL_TYPED);
  await button(page, "Check").click();
  await expect(page.getByRole("alert")).toHaveText(sentence);
  await expect(field(page, "Server URL")).toHaveValue(URL_TYPED);
  await expect(field(page, "Name")).toHaveCount(0);
  backend.refuse = {};
  await button(page, "Check").click();
  await expect(field(page, "Name")).toBeVisible();
  await expect(page.getByRole("alert")).toHaveCount(0);
});

test("a login that was refused says why, and keeps what was typed", async ({ page }) => {
  const sentence = "The server refused this key.";
  const backend = await fake(page, {
    ...PROFILES(),
    found: WANTS_A_KEY,
    refuse: { "POST /api/logins": [422, sentence] },
  });
  await openForWork(page);
  await check(page);
  await field(page, "Key").fill(KEY);
  await field(page, "Name").fill("maps");
  await button(page, "Add login").click();
  await expect(page.getByRole("alert")).toHaveText(sentence);
  await expect(field(page, "Key")).toHaveValue(KEY);
  await expect(field(page, "Name")).toHaveValue("maps");
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);

  backend.refuse = {};
  await button(page, "Add login").dblclick();
  await expect(profile(page, "work")).toContainText("maps");
  expect(sent(backend, "POST /api/logins")).toHaveLength(2);
});

test("what was typed is still there when the session has ended and you sign in again", async ({ page }) => {
  const backend = await fake(page, PROFILES());
  await openForWork(page);
  await check(page);
  await field(page, "Name").fill("maps");
  backend.state = "signed_out";
  await button(page, "Add login").click();
  await expect(field(page, "Password")).toBeFocused();
  await expect(field(page, "Server URL")).toBeHidden();

  await field(page, "Password").fill("made up password");
  await page.keyboard.press("Enter");
  await expect(field(page, "Name")).toHaveValue("maps");
  await expect(page.getByRole("alert")).toHaveCount(0);
  await button(page, "Add login").click();
  await expect(profile(page, "work")).toContainText("maps");
});

test("before there is a profile, a login can be added without one", async ({ page }) => {
  await fake(page, {});
  await page.goto("/new-login");
  await check(page);
  await expect(page.getByText(IN_NO_PROFILE)).toBeVisible();
  await field(page, "Name").fill("maps");
  await button(page, "Add login").click();
  await expect(profile(page, "maps")).toContainText("No profiles");
});

test("a new login for a profile that isn't there says so", async ({ page }) => {
  await fake(page, PROFILES());
  await page.goto("/profiles/no-such-profile/new-login");
  await expect(page.getByRole("heading", { name: "There's no page here" })).toBeVisible();
});

for (const width of [1280, 390]) {
  test(`long names and a long reason fit on a page ${width} pixels wide`, async ({ page }) => {
    await page.setViewportSize({ width, height: 800 });
    const reason = `${"x".repeat(300)} can't be reached.`;
    const profiles = Array.from({ length: 12 }, (_, i) => made(`${i}`.padEnd(60, "W")));
    await fake(page, { profiles, logins: LOGINS, found: WANTS_A_KEY, refuse: { "POST /api/logins": [422, reason] } });
    await page.goto("/new-login");
    await check(page);
    await field(page, "Key").fill(KEY);
    await field(page, "Name").fill("m".repeat(100));
    await page.keyboard.press("Enter");
    await expect(page.getByRole("alert")).toHaveText(reason);
    await nothingSticksOut(page);
  });
}

test.describe("on a phone", () => {
  test.use({ hasTouch: true, isMobile: true, viewport: { width: 390, height: 844 } });

  test("the text in a field is big enough that the page doesn't zoom in", async ({ page }) => {
    await fake(page, { ...PROFILES(), found: WANTS_A_KEY });
    await page.goto("/new-login");
    await check(page);
    const fields = page.locator("input:not([type=radio], [type=checkbox])");
    await expect(fields).toHaveCount(5);
    for (const field of await fields.all()) await expect(field).toHaveCSS("font-size", "16px");
  });

  test("the two buttons stay in one line below a short refusal", async ({ page }) => {
    await fake(page, { ...PROFILES(), refuse: { "POST /api/logins": [422, "The server refused this key."] } });
    await page.goto("/new-login");
    await check(page);
    await field(page, "Name").fill("maps");
    await button(page, "Add login").click();
    await expect(page.getByRole("alert")).toBeVisible();
    const top = async (name: string) => (await page.getByText(name, { exact: true }).boundingBox())!.y;
    expect(await top("Cancel")).toBe(await top("Add login"));
  });
});
