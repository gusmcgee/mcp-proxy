import { AxeBuilder } from "@axe-core/playwright";
import { expect, type Locator, type Page, test } from "@playwright/test";
import type { Login } from "../src/home/logins";
import { fake } from "./fake";
import { nothingSticksOut } from "./layout";
import { APP, inProfile, LOGINS, login, OPEN_AGAIN, profile as made, PROFILES } from "./sample";

const IN_ORDER = ["desktop", "mail_club", "mail_work", "mail_home", "calendar_home", "calendar_work", "desktop_old"];
const SAMPLE = { logins: LOGINS, profiles: PROFILES };

const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
const profile = (page: Page, name: string) => page.getByRole("region", { name, exact: true });
const tab = (page: Page, name: string) => page.getByRole("link", { name: new RegExp(`^${name}( has a problem)?$`) });
const menus = (page: Page) => page.getByRole("button", { name: /^More for / });
const row = (page: Page, name: string) => page.getByRole("listitem").filter({ has: button(page, `More for ${name}`) });
const item = (page: Page, name: string) => page.getByRole("menuitem", { name, exact: true });
const tool = (page: Page, name: string) => page.getByRole("switch", { name, exact: true });
const group = (page: Page, name: string) => page.getByRole("list", { name, exact: true });
const box = (page: Page, name: string) => page.getByRole("checkbox", { name, exact: true });
const sent = (backend: { requests: { request: string; body: unknown }[] }, method: string) =>
  backend.requests.filter(({ request }) => request.startsWith(method)).map(({ request, body }) => [request, body]);

const oneMail = (on?: string[], more: Partial<Login> = {}) => ({
  logins: [{ ...login("mail_home"), ...more }],
  profiles: [made("general", [inProfile("mail_home", on)])],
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
    /mail_home\s*mail\.example\s*sam@home\.example\s*7 of 7\s*14 of 14\s*9 of 9/,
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
  expect(await left("mail_home", "14 of 14")).toBe(await head("Change"));
  const box = async (text: string) => (await row(page, "mail_work").getByText(text, { exact: true }).boundingBox())!;
  const name = await box("mail_work");
  expect((await box("Needs sign-in")).y).toBeGreaterThanOrEqual(name.y + name.height);
});

test("a problem that you can solve leads to the page where you do", async ({ page }) => {
  await fake(page, SAMPLE);
  for (const [name, problem] of [
    ["mail_work", "Needs sign-in"],
    ["mail_club", "Client ID rejected"],
  ] as const) {
    await page.goto("/");
    await row(page, name).getByRole("link", { name: problem, exact: true }).click();
    await expect(page).toHaveURL("/logins");
  }
  await page.goto("/");
  await expect(row(page, "desktop")).toContainText("Can't reach");
  await expect(row(page, "desktop").getByRole("link")).toHaveCount(0);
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

test("accounts that no login has take no column", async ({ page }) => {
  await fake(page, oneMail(undefined, { account: null, problem: null }));
  await page.goto("/");
  await expect(row(page, "mail_home")).toContainText("7 of 7");
  await expect(profile(page, "general").getByText("Server", { exact: true })).toBeVisible();
  await expect(profile(page, "general").getByText("Account", { exact: true })).toHaveCount(0);
});

test("a login opens to its tools by what they do, and closes again", async ({ page }) => {
  await fake(page, oneMail(["get_draft", "reply"]));
  await page.goto("/");
  await expect(row(page, "mail_home")).toContainText("1 of 7");
  await expect(page.getByRole("switch")).toHaveCount(0);

  await button(page, "mail_home").click();
  await expect(page.getByRole("switch")).toHaveCount(30);
  await expect(group(page, "Read").first().getByRole("switch", { name: "mail_home__get_draft" })).toBeChecked();
  await expect(page.getByRole("switch", { checked: true })).toHaveCount(2);
  await expect(group(page, "Change").getByRole("switch", { name: "mail_home__reply" })).toBeChecked();
  await expect(group(page, "Delete or overwrite").getByRole("switch")).toHaveCount(9);
  await expect(page.getByText("trash_thread", { exact: true })).toHaveAttribute("title", "What trash_thread does");

  await button(page, "mail_home").click();
  await expect(page.getByRole("switch")).toHaveCount(0);
});

test("logins of one server share a list, with a column of switches each, dimmed where they have no effect, and by name also when one has a problem", async ({
  page,
}) => {
  await fake(page, {
    logins: LOGINS,
    profiles: [made("general", [inProfile("mail_home"), inProfile("mail_work"), inProfile("calendar_home")])],
  });
  await page.goto("/");
  await button(page, "mail_home").click();
  await expect(page.getByText("search_threads")).toHaveCount(1);
  await expect(page.getByRole("switch")).toHaveCount(60);
  await expect(page.getByText("_home", { exact: true }).first()).toBeVisible();
  const look = (name: string) =>
    tool(page, name)
      .locator("span")
      .evaluate((it) => Number(getComputedStyle(it).opacity));
  expect(await look("mail_work__search_threads")).toBeLessThan(1);
  expect(await look("mail_home__search_threads")).toBe(1);

  const left = async (place: Locator) => (await place.boundingBox())!.x;
  const right = (place: Locator) => place.evaluate((it) => it.getBoundingClientRect().right);
  const work = await left(tool(page, "mail_work__search_threads"));
  const home = await left(tool(page, "mail_home__search_threads"));
  const name = await left(page.getByText("search_threads"));
  expect(home).toBeLessThan(work);
  expect(name - work).toBeGreaterThan(0);
  expect(name - work).toBeLessThan(work - home);
  expect(await right(page.getByText("_work", { exact: true }).first())).toBe(
    await right(tool(page, "mail_work__search_threads")),
  );

  await button(page, "mail_work").click();
  await expect(page.getByRole("switch")).toHaveCount(0);
});

test("logins at one address with other tools have a list of their own", async ({ page }) => {
  const at = (id: number, name: string, tools: Login["tools"], server = "https://tools.example") => ({
    ...login("mail_home"),
    id,
    name,
    server,
    tools,
  });
  const { tools } = login("mail_home");
  const logins = [
    at(1, "mail", tools),
    at(2, "calendar", login("calendar_home").tools),
    at(
      3,
      "mail_less",
      tools.filter(({ name }) => name !== "reply"),
    ),
    at(
      4,
      "mail_bold",
      tools.map((tool) => (tool.name === "reply" ? { ...tool, effect: "delete" as const } : tool)),
    ),
    at(5, "mail_elsewhere", tools, "https://elsewhere.example"),
  ];
  await fake(page, {
    logins,
    profiles: [
      made(
        "general",
        logins.map(({ id }) => ({ login: id, tools_off: [] })),
      ),
    ],
  });
  await page.goto("/");
  await button(page, "calendar").click();
  await expect(page.getByRole("switch")).toHaveCount(12);
  await expect(page.getByText("reply", { exact: true })).toHaveCount(0);
  await button(page, "calendar").click();

  await button(page, "mail").click();
  await expect(page.getByRole("switch")).toHaveCount(89);
  await expect(tool(page, "mail_less__reply")).toHaveCount(0);
  await expect(group(page, "Change").getByRole("switch", { name: "mail__reply" })).toHaveCount(1);
  await expect(group(page, "Delete or overwrite").getByRole("switch", { name: "mail_bold__reply" })).toHaveCount(1);
});

test("a switch changes one tool of one login in one profile, once the backend has it", async ({ page }) => {
  const backend = await fake(page, SAMPLE);
  await page.goto("/profiles/id-of-work");
  await button(page, "calendar_work").click();
  const release = await holdAnswers(page, "**/tools");
  await expect(tool(page, "calendar_work__invite")).not.toBeChecked();
  await tool(page, "calendar_work__invite").click();
  await expect(tool(page, "calendar_work__invite")).toHaveAttribute("aria-disabled", "true");
  await expect(tool(page, "calendar_work__invite")).not.toBeChecked();
  release();
  await expect(tool(page, "calendar_work__invite")).toBeChecked();
  await expect(row(page, "calendar_work")).toContainText("2 of 4");
  await tool(page, "calendar_work__list_events").click();
  await expect(tool(page, "calendar_work__list_events")).not.toBeChecked();
  await expect(row(page, "calendar_work")).toContainText("0 of 5");

  const { id } = login("calendar_work");
  expect(sent(backend, "PUT")).toEqual([
    [`PUT /api/profiles/id-of-work/logins/${id}/tools`, { on: ["invite"], off: [] }],
    [`PUT /api/profiles/id-of-work/logins/${id}/tools`, { on: [], off: ["list_events"] }],
  ]);
  await tab(page, "general").click();
  await button(page, "calendar_work").click();
  await expect(tool(page, "calendar_work__list_events")).toBeChecked();
});

test("a tool that the server adds between the page's two requests is on", async ({ page }) => {
  const backend = await fake(page, oneMail());
  const release = await holdAnswers(page, "**/api/logins");
  const profiles = page.waitForResponse("**/api/profiles");
  await page.goto("/");
  await profiles;
  backend.logins[0]!.tools.push({ name: "archive", description: "", effect: "change" });
  release();
  await button(page, "mail_home").click();
  await expect(tool(page, "mail_home__archive")).toBeChecked();
});

test("a switch that the backend refuses says so, stays as it was and shows what is true now", async ({ page }) => {
  const sentence = "The server no longer has this tool.";
  const backend = await fake(page, {
    ...oneMail([]),
    refuse: { "PUT /api/profiles/{id}/logins/{login}/tools": [422, sentence] },
  });
  await page.goto("/");
  await button(page, "mail_home").click();
  await expect(tool(page, "mail_home__reply")).not.toBeChecked();
  backend.logins[0]!.tools = backend.logins[0]!.tools.filter(({ name }) => name !== "send_message");
  await tool(page, "mail_home__reply").click();
  await expect(page.getByRole("alert")).toHaveText(`mail_home__reply didn't change. ${sentence}`);
  await expect(tool(page, "mail_home__reply")).not.toBeChecked();
  await expect(tool(page, "mail_home__send_message")).toHaveCount(0);
  await nothingSticksOut(page);

  backend.refuse = {};
  await tool(page, "mail_home__reply").click();
  await expect(tool(page, "mail_home__reply")).toBeChecked();
  await expect(page.getByRole("alert")).toHaveCount(0);
});

test("a switch shows its new state before the page is loaded again, and no other switch moves", async ({ page }) => {
  await fake(page, SAMPLE);
  await page.goto("/");
  await button(page, "calendar_work").click();
  const release = await holdAnswers(page, "**/api/profiles");
  await tool(page, "calendar_work__list_events").click();
  await expect(tool(page, "calendar_work__list_events")).not.toBeChecked();
  await expect(tool(page, "calendar_home__list_events")).toBeChecked();
  await tab(page, "work").click();
  await button(page, "calendar_work").click();
  await expect(tool(page, "calendar_work__list_events")).toBeChecked();
  release();
});

test("two switches pressed right after each other both end up as the backend has them", async ({ page }) => {
  await fake(page, oneMail([]));
  await page.goto("/");
  await button(page, "mail_home").click();
  await tool(page, "mail_home__reply").click();
  await tool(page, "mail_home__forward").click();
  await expect(page.getByRole("switch", { checked: true })).toHaveCount(2);
  await expect(row(page, "mail_home")).toContainText("2 of 14");
});

test("a login's menu turns whole groups on and off", async ({ page }) => {
  const backend = await fake(page, {
    logins: [login("calendar_home")],
    profiles: [made("general", [inProfile("calendar_home", ["get_event", "delete_event"])])],
  });
  await page.goto("/");
  await button(page, "More for calendar_home").click();
  await expect(page.getByRole("menuitem")).toHaveText([
    "Turn on all Read tools",
    "Turn off all Read tools",
    "Turn on all Change tools",
    "Turn on all Delete or overwrite tools",
    "Turn off all Delete or overwrite tools",
    "Take out of this profile",
  ]);
  await item(page, "Turn on all Change tools").click();
  await expect(row(page, "calendar_home")).toContainText("4 of 4");
  await button(page, "More for calendar_home").click();
  await item(page, "Turn off all Delete or overwrite tools").click();
  await expect(row(page, "calendar_home")).toContainText("0 of 3");
  await expect(row(page, "calendar_home")).toContainText("1 of 5");
  expect(sent(backend, "PUT").map(([, body]) => body)).toEqual([
    { on: ["create_event", "invite", "respond", "update_event"], off: [] },
    { on: [], off: ["delete_event"] },
  ]);
});

test("a whole group that couldn't be turned off says so at its login", async ({ page }) => {
  await fake(page, {
    ...oneMail(),
    refuse: { "PUT /api/profiles/{id}/logins/{login}/tools": [503, "Something went wrong."] },
  });
  await page.goto("/");
  await button(page, "More for mail_home").click();
  await item(page, "Turn off all Change tools").click();
  await expect(row(page, "mail_home").getByRole("alert")).toHaveText("mail_home didn't change. Something went wrong.");
  await expect(row(page, "mail_home")).toContainText("14 of 14");
});

test("an empty profile offers the logins you have", async ({ page }) => {
  const backend = await fake(page, { logins: [login("mail_home")], profiles: [made("general")] });
  await page.goto("/");
  await button(page, "Add one").click();
  const dialog = page.getByRole("dialog", { name: "Add logins" });
  await expect(dialog).not.toContainText(OPEN_AGAIN);
  await box(page, "mail_home").check();
  await button(page, "Add 1 login").click();
  await expect(dialog).toBeHidden();
  await expect(row(page, "mail_home")).toBeVisible();
  expect(sent(backend, "PUT")).toEqual([
    ["PUT /api/profiles/id-of-general/logins", { logins: [login("mail_home").id] }],
  ]);
});

test("adding logins to a profile with apps comes with the hint to open them again", async ({ page }) => {
  await fake(page, { logins: [login("mail_home")], profiles: [made("general", [], [APP])] });
  await page.goto("/");
  await button(page, "Add logins").click();
  await expect(page.getByRole("dialog", { name: "Add logins" })).toContainText(OPEN_AGAIN);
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
    profiles: [made("general", [inProfile("mail_home"), { login: 99, tools_off: [] }])],
  });
  await page.goto("/");
  await expect(row(page, "mail_home")).toBeVisible();
  await expect(menus(page)).toHaveCount(1);
});

async function columnsOfTools(page: Page) {
  const places = await page.getByRole("switch").evaluateAll((all) => all.map((one) => one.getBoundingClientRect().x));
  return new Set(places.map(Math.round)).size;
}

for (const { width, columns } of [
  { width: 390, columns: 1 },
  { width: 768, columns: 3 },
  { width: 1440, columns: 5 },
  { width: 1700, columns: 7 },
]) {
  test(`tools fill ${columns} columns in a window ${width} pixels wide, and every name is whole`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 });
    await fake(page, oneMail());
    await page.goto("/");
    await button(page, "mail_home").click();
    await expect(page.getByRole("switch")).toHaveCount(30);
    expect(await columnsOfTools(page)).toBe(columns);
    await nothingSticksOut(page);

    await page.setViewportSize({ width: 1440, height: 900 });
    await expect.poll(() => columnsOfTools(page)).toBe(5);
    const tops = async (name: string) => (await page.getByText(name, { exact: true }).last().boundingBox())!.y;
    expect(await tops("Change")).toBe(await tops("Delete or overwrite"));
  });
}

test("the tools stay on the page at every width of the window", async ({ page }) => {
  await page.setViewportSize({ width: 640, height: 900 });
  await fake(page, oneMail());
  await page.goto("/");
  await button(page, "mail_home").click();
  await expect(page.getByRole("switch")).toHaveCount(30);
  for (let width = 642; width <= 720; width += 2) {
    await page.setViewportSize({ width, height: 900 });
    await page.evaluate(() => new Promise((drawn) => requestAnimationFrame(() => requestAnimationFrame(drawn))));
  }
  await expect(page.getByRole("switch")).toHaveCount(30);
});

test("seven columns are enough where nine fit, because more wouldn't make the list shorter", async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 900 });
  await fake(page, { logins: [login("calendar_home")], profiles: [made("general", [inProfile("calendar_home")])] });
  await page.goto("/");
  await button(page, "calendar_home").click();
  await expect(page.getByRole("switch")).toHaveCount(12);
  const lengths = async (name: string) =>
    group(page, name).evaluateAll((lists) => lists.map((list) => list.children.length));
  expect(await lengths("Read")).toEqual([2, 2, 1]);
  expect(await lengths("Change")).toEqual([2, 2]);
  expect(await lengths("Delete or overwrite")).toEqual([2, 1]);
});

test.describe("on a phone", () => {
  test.use({ hasTouch: true, isMobile: true, viewport: { width: 390, height: 844 } });

  test("the switches of three logins line up under whole names", async ({ page }) => {
    await fake(page, SAMPLE);
    await page.goto("/");
    await button(page, "mail_home").tap();
    for (const name of ["_club", "_work", "_home"]) {
      const places = await page
        .getByText(name, { exact: true })
        .evaluateAll((all) => all.map((one) => [one.getBoundingClientRect().x, one.getBoundingClientRect().height]));
      expect(places).toHaveLength(3);
      expect(new Set(places.map(String)).size, name).toBe(1);
      expect(places[0]![1], name).toBeLessThan(20);
    }
    await nothingSticksOut(page);
  });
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
  expect(Math.abs((await top("1 Read, 1 Change, 1 Delete")) - second)).toBeLessThan(4);
  expect(second - first).toBeGreaterThan(14);
  expect((await top("Needs sign-in")) - second).toBeGreaterThan(14);
  await expect(row(page, "mail_home")).toContainText("No tools on");
  await nothingSticksOut(page);
});

test("in a narrow window, a login with a long address takes two lines too", async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 844 });
  const long = { ...login("mail_work"), account: null, server: "http://a-server-at-home:8000" };
  const general = made("general", [inProfile("mail_work", ["get_draft", "reply", "trash_thread"])]);
  await fake(page, { logins: [long], profiles: [general] });
  await page.goto("/");
  const height = async (text: string) => (await row(page, "mail_work").getByText(text).last().boundingBox())!.height;
  expect(await height(long.server)).toBeLessThan(20);
  expect(await height("1 Read, 1 Change, 1 Delete")).toBeLessThan(22);
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(375);
});

for (const { names, width } of [
  { names: ["open", "second-open_16ch"], width: 1280 },
  { names: ["first-open-16-ch", "second"], width: 1280 },
  { names: ["mail_club", "mail_home", "mail_work"], width: 1280 },
  { names: ["mail_club", "mail_home", "mail_work"], width: 1920 },
]) {
  test(`at ${width} pixels, the switches of ${names.join(", ")} are closest to their own tool's name`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 900 });
    const logins = names.map((name, i) => ({ ...login("mail_home"), id: i + 1, name }));
    const all = logins.map(({ id }) => ({ login: id, tools_off: [] }));
    await fake(page, { logins, profiles: [made("general", all)] });
    await page.goto("/");
    await button(page, names[0]!).click();
    await expect(page.getByRole("switch")).toHaveCount(30 * names.length);
    const distances = await page.getByRole("switch").evaluateAll((switches) => {
      const tools = [...document.querySelectorAll("ul[aria-label] > li > :last-child")];
      const places = tools.map((name) => name.getBoundingClientRect());
      return switches.map((one) => {
        const { left, right, top, bottom } = one.getBoundingClientRect();
        const inLine = places.filter((name) => name.top < bottom && name.bottom > top);
        return {
          own: Math.min(...inLine.map((name) => name.left - right).filter((distance) => distance > 0)),
          other: Math.min(...inLine.map((name) => left - name.right).filter((distance) => distance > 0)),
        };
      });
    });
    expect(distances.some(({ other }) => other < Infinity)).toBe(true);
    expect(distances.filter(({ own, other }) => other < own * 1.25)).toEqual([]);

    const headings = await Promise.all(
      names.map((name) => page.getByText(name.replace("mail", ""), { exact: true }).last().boundingBox()),
    );
    for (const [i, heading] of headings.slice(1).entries()) {
      expect(heading!.x - headings[i]!.x - headings[i]!.width).toBeGreaterThan(5);
    }
  });
}
