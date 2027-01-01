import { AxeBuilder } from "@axe-core/playwright";
import { expect, type Locator, type Page, test } from "@playwright/test";
import type { Login } from "../src/home/logins";
import { fake } from "./fake";
import { nothingSticksOut } from "./layout";
import { inProfile, LOGINS, login, profile as made, PROFILES } from "./sample";

const IN_ORDER = ["desktop", "mail_club", "mail_work", "mail_home", "calendar_home", "calendar_work", "desktop_old"];
const SAMPLE = { logins: LOGINS, profiles: PROFILES };

const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
const profile = (page: Page, name: string) => page.getByRole("region", { name, exact: true });
const tab = (page: Page, name: string) => page.getByRole("link", { name, exact: true });
const menus = (page: Page) => page.getByRole("button", { name: /^More for / });
const row = (page: Page, name: string) => page.getByRole("listitem").filter({ has: button(page, `More for ${name}`) });
const item = (page: Page, name: string) => page.getByRole("menuitem", { name, exact: true });
const box = (page: Page, name: string) => page.getByRole("checkbox", { name, exact: true });
const sent = (backend: { requests: { request: string; body: unknown }[] }, method: string) =>
  backend.requests.filter(({ request }) => request.startsWith(method)).map(({ request, body }) => [request, body]);

const oneMail = (tools_on?: string[], more: Partial<Login> = {}) => ({
  logins: [{ ...login("mail_home"), ...more }],
  profiles: [made("general", [inProfile("mail_home", tools_on)])],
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

test("a login shows its server, account, problem and how many tools are on, each column in one line", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1440, height: 790 });
  await fake(page, SAMPLE);
  await page.goto("/");
  await expect(row(page, "mail_home")).toHaveText(
    /mail_home\s*mail\.example\s*sam@home\.example\s*7 of 7\s*0 of 14\s*0 of 9/,
  );
  await expect(row(page, "mail_work")).toContainText("Needs sign-in");
  await expect(row(page, "mail_club")).toContainText("Client ID rejected");
  await expect(row(page, "desktop")).toContainText("Can't reach");
  await expect(row(page, "desktop")).toContainText("No tools yet");
  await expect(row(page, "desktop")).toContainText("http://localhost:8931");
  await expect(row(page, "calendar_work")).toContainText("Not known");

  const left = async (name: string, text: string) =>
    (await row(page, name).getByText(text, { exact: true }).filter({ visible: true }).first().boundingBox())!.x;
  const head = async (text: string) =>
    (await profile(page, "general").getByText(text, { exact: true }).first().boundingBox())!.x;
  expect(await left("mail_home", "mail.example")).toBe(await head("Server"));
  expect(await left("calendar_home", "calendar.example")).toBe(await head("Server"));
  expect(await left("mail_home", "sam@home.example")).toBe(await head("Account"));
  expect(await left("calendar_work", "Not known")).toBe(await head("Account"));
  expect(await left("calendar_home", "5 of 5")).toBe(await head("Read"));
  expect(await left("mail_home", "0 of 14")).toBe(await head("Change"));
});

test("logins with a problem come first, then by name, and those of one server stay together", async ({ page }) => {
  await fake(page, { logins: LOGINS.toReversed(), profiles: [made("general", PROFILES[0]!.logins.toReversed())] });
  await page.goto("/");
  await expect(menus(page)).toHaveCount(7);
  const order = await menus(page).evaluateAll((all) =>
    all.map((one) => one.getAttribute("aria-label")!.replace("More for ", "")),
  );
  expect(order).toEqual(IN_ORDER);
});

test("accounts and problems that no login has take no column", async ({ page }) => {
  await fake(page, oneMail(undefined, { account: undefined, problem: undefined }));
  await page.goto("/");
  await expect(row(page, "mail_home")).toContainText("7 of 7");
  await expect(profile(page, "general").getByText("Server", { exact: true })).toBeVisible();
  await expect(profile(page, "general").getByText("Account", { exact: true })).toHaveCount(0);
  await expect(profile(page, "general").getByText("Problem", { exact: true })).toHaveCount(0);
});

test("logins are added from those that aren't in the profile yet, and the others keep their switches", async ({
  page,
}) => {
  const backend = await fake(page, SAMPLE);
  await page.goto("/");
  await expect(row(page, "mail_home")).toBeVisible();
  await expect(button(page, "Add logins")).toHaveCount(0);

  await tab(page, "work").click();
  await button(page, "Add logins").click();
  const dialog = page.getByRole("dialog", { name: "Add logins" });
  await expect(dialog.getByRole("checkbox")).toHaveCount(5);
  await expect(box(page, "mail_work")).toHaveCount(0);
  await expect(box(page, "mail_club")).toHaveAccessibleDescription(
    /mail\.example.*sam@club\.example.*Client ID rejected/,
  );
  await dialog.getByRole("button", { name: "Add logins" }).click({ force: true });
  await expect(dialog).toBeVisible();
  await box(page, "mail_home").check();
  await expect(button(page, "Add 1 login")).toBeVisible();
  await dialog.getByText("calendar.example").click();
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
  await button(page, "Add 2 logins").click();
  await expect(dialog).toBeHidden();
  await expect(row(page, "mail_home")).toContainText("7 of 7");
  await expect(row(page, "calendar_work")).toContainText("1 of 4");
  const ids = ["mail_work", "calendar_work", "mail_home", "calendar_home"].map((name) => login(name).id);
  const [request, body] = sent(backend, "PUT")[0]!;
  expect(request).toBe("PUT /api/profiles/id-of-work/logins");
  expect(new Set((body as { logins: number[] }).logins)).toEqual(new Set(ids));
});

test("a login is taken out of this profile only, after a question", async ({ page }) => {
  const backend = await fake(page, SAMPLE);
  await page.goto("/profiles/id-of-work");
  await button(page, "More for mail_work").click();
  await item(page, "Take out of this profile").click();
  const dialog = page.getByRole("dialog", { name: "Take mail_work out of work?" });
  const release = await holdAnswers(page, "**/api/profiles");
  await dialog.getByRole("button", { name: "Take out" }).click();
  await expect(row(page, "mail_work")).toHaveCount(0);
  await expect(row(page, "calendar_work")).toBeVisible();
  expect(sent(backend, "PUT")).toEqual([
    ["PUT /api/profiles/id-of-work/logins", { logins: [login("calendar_work").id] }],
  ]);
  await tab(page, "general").click();
  await expect(row(page, "mail_work")).toBeVisible();
  release();
});

test("logins picked before Cancel aren't picked any more", async ({ page }) => {
  await fake(page, SAMPLE);
  await page.goto("/profiles/id-of-work");
  for (const opens of ["Add logins", "New profile"]) {
    await button(page, opens).click();
    await box(page, "mail_home").check();
    await button(page, "Cancel").click();
    await button(page, opens).click();
    await expect(box(page, "mail_home")).not.toBeChecked();
    await button(page, "Cancel").click();
  }
});

test("a new profile starts with the logins picked for it", async ({ page }) => {
  const backend = await fake(page, SAMPLE);
  await page.goto("/");
  await button(page, "New profile").click();
  await page.getByLabel("Profile name").fill("trip");
  const order = page.getByRole("checkbox").evaluateAll((all) => all.map((one) => one.getAttribute("aria-label")));
  expect(await order).toEqual(IN_ORDER);
  await page.getByRole("group", { name: "Logins" }).getByRole("checkbox", { name: "calendar_home" }).check();
  await button(page, "Make profile").click();
  await expect(row(page, "calendar_home")).toContainText("5 of 5");
  await expect(menus(page)).toHaveCount(1);
  expect(sent(backend, "POST")).toEqual([
    ["POST /api/profiles", { name: "trip", logins: [login("calendar_home").id] }],
  ]);
});

test("a list of logins longer than the window scrolls, and the buttons stay in sight", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 420 });
  await fake(page, SAMPLE);
  await page.goto("/");
  await button(page, "New profile").click();
  const make = button(page, "Make profile");
  await expect(make).toBeInViewport({ ratio: 1 });
  const bottom = async (place: Locator) => {
    const { y, height } = (await place.boundingBox())!;
    return y + height;
  };
  expect(await bottom(make)).toBeLessThan(await bottom(page.getByRole("dialog")));
  for (let i = 0; i < 7; i++) await page.keyboard.press("Tab");
  await expect(box(page, IN_ORDER[6]!)).toBeFocused();
  await expect(make).toBeInViewport({ ratio: 1 });
  expect(await bottom(box(page, IN_ORDER[6]!))).toBeLessThan((await make.boundingBox())!.y);
});

test("logins that can't be loaded say so, and can be asked for again", async ({ page }) => {
  const backend = await fake(page, { ...SAMPLE, refuse: { "GET /api/logins": [503, "Something went wrong."] } });
  await page.goto("/");
  await expect(page.getByRole("alert")).toHaveText("The logins couldn't be loaded. Something went wrong.");
  backend.refuse = {};
  await button(page, "Try again").click();
  await expect(row(page, "mail_home")).toBeVisible();
});

test("a login that only the profile knows yet doesn't break the page", async ({ page }) => {
  await fake(page, {
    logins: [login("mail_home")],
    profiles: [made("general", [inProfile("mail_home"), { login: 99, tools_on: [] }])],
  });
  await page.goto("/");
  await expect(row(page, "mail_home")).toBeVisible();
  await expect(menus(page)).toHaveCount(1);
});

test("in a narrow window, a login takes two lines", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await fake(page, {
    logins: LOGINS,
    profiles: [
      made("general", [inProfile("mail_work", ["get_draft", "reply", "trash_thread"]), inProfile("mail_home", [])]),
    ],
  });
  await page.goto("/");
  const top = async (text: string) =>
    (await row(page, "mail_work").getByText(text).filter({ visible: true }).boundingBox())!.y;
  const first = await top("mail_work");
  const second = await top("sam@work.example");
  expect(Math.abs((await top("Needs sign-in")) - first)).toBeLessThan(4);
  expect(Math.abs((await top("1 Read, 1 Change, 1 Delete or overwrite")) - second)).toBeLessThan(4);
  expect(second - first).toBeGreaterThan(14);
  await expect(row(page, "mail_home")).toContainText("No tools on");
  await nothingSticksOut(page);
});
