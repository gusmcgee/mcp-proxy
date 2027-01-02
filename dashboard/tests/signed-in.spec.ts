import { AxeBuilder } from "@axe-core/playwright";
import { expect, type Page, test } from "@playwright/test";
import type * as Api from "../src/api.gen";
import { fake } from "./fake";
import { nothingSticksOut } from "./layout";
import { APP, LOGINS, login, OPEN_AGAIN, profile } from "./sample";

const QUERY = "code=made-up%2Bcode&state=12345678901234567890&iss=https%3A%2F%2Fmail.example&n=1e3";
const FINISHED: Api.Finished = {
  name: "mail_new",
  is_new: true,
  account: "kim@example.com",
  before: null,
  others: [],
  tools: login("mail_home").tools,
  profiles: ["id-of-work", "id-of-home"],
  keep: "kept/1",
};
const UNKNOWN = { ...FINISHED, account: null };

const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
const text = (page: Page) => page.getByRole("main").innerText();

async function comeBack(page: Page, given: Parameters<typeof fake>[1] = {}) {
  const backend = await fake(page, {
    logins: LOGINS,
    profiles: [profile("home"), profile("work"), profile("trip")],
    finished: FINISHED,
    ...given,
  });
  await page.goto(`/signed-in?${QUERY}`);
  return { backend, sent: () => backend.requests.filter(({ request }) => request.startsWith("POST")) };
}

test.afterEach(async ({ page }) => {
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
});

test("the account shows before the login is kept, and the answer leaves the address", async ({ page }) => {
  const { sent } = await comeBack(page);
  await expect(page.getByRole("heading", { name: "Keep mail_new?" })).toBeVisible();
  await expect(page.getByRole("main")).toContainText("kim@example.com");
  await expect(page.getByRole("main")).toContainText("30, switched on from the start");
  await expect(page).toHaveURL("/signed-in");
  expect(await page.evaluate(() => history.length), "going back leads past the answer").toBe(2);
  expect(sent(), "once, letter by letter").toMatchObject([
    { request: "POST /api/sign-ins/finish", body: { query: QUERY } },
  ]);

  await button(page, "Keep").click();
  await expect(page).toHaveURL("/logins");
  await expect(page.getByRole("region", { name: "mail_new" })).toContainText("kim@example.com");
  expect(sent().slice(1)).toMatchObject([{ request: "POST /api/sign-ins/kept%2F1/keep" }]);
});

test("Cancel keeps nothing", async ({ page }) => {
  const { sent } = await comeBack(page);
  await page.getByRole("link", { name: "Cancel" }).click();
  await expect(page).toHaveURL("/logins");
  await expect(page.getByRole("region", { name: "mail_home" })).toBeVisible();
  await expect(page.getByRole("region", { name: "mail_new" })).toHaveCount(0);
  expect(sent()).toHaveLength(1);
});

for (const [what, finished, says] of [
  [
    "a new login",
    UNKNOWN,
    [/Account not confirmed/, /The server doesn't say whose account this is/, /30, switched on/],
  ],
  [
    "a new login beside others",
    { ...UNKNOWN, others: ["office", "club", "shop"] },
    [/Account not confirmed/, /isn't the account of office, club or shop,/],
  ],
  [
    "a new login beside one whose account isn't known",
    { ...FINISHED, others: ["office"] },
    [/kim@example\.com/, /isn't the account of office,/],
  ],
  [
    "an old login",
    { ...UNKNOWN, is_new: false },
    [/Keep this sign-in for mail_new\?/, /The server doesn't say whose account/, /the one that mail_new is for/],
  ],
  [
    "an old login that gets an account now",
    { ...FINISHED, is_new: false },
    [/kim@example\.com/, /Until now it wasn't known whose account/, /the one that mail_new is for/],
  ],
  [
    "an old login whose server names its accounts differently now",
    { ...FINISHED, is_new: false, before: "kim@old.example", others: ["office"] },
    [
      /kim@example\.com/,
      /Until now mail_new was for kim@old\.example\. The server names its accounts differently now, so the proxy can't tell if this is the same one\. Keep it only if it is\./,
      /isn't the account of office,/,
    ],
  ],
  ["a server that didn't list its tools", { ...FINISHED, tools: null }, [/Not known yet/]],
] as const) {
  test(`it says what to make sure of: ${what}`, async ({ page }) => {
    await comeBack(page, { finished: structuredClone(finished) as Api.Finished });
    await expect(button(page, "Keep")).toBeVisible();
    for (const part of says) expect(await text(page)).toMatch(part);
  });
}

test("a known account with nothing to compare it to raises no doubt", async ({ page }) => {
  await comeBack(page);
  await expect(button(page, "Keep")).toBeVisible();
  expect(await text(page)).not.toMatch(/Make sure|whose|confirmed/);
});

test("the same account again is saved already, so it leads straight to the logins", async ({ page }) => {
  const logins = structuredClone(LOGINS);
  const { backend } = await comeBack(page, { logins, finished: { ...FINISHED, is_new: false, keep: null } });
  await expect(page).toHaveURL("/logins");
  await expect(page.getByRole("region", { name: "mail_work" })).toBeVisible();
  expect(backend.requests.map(({ request }) => request)).not.toContain("POST /api/sign-ins/kept%2F1/keep");
  await page.goBack();
  await expect(page, "and going back doesn't finish it twice").not.toHaveURL(/signed-in/);
  await page.goForward();
  await expect(page).toHaveURL("/logins");
});

test("before a login is kept, the page names its profiles", async ({ page }) => {
  await comeBack(page);
  await expect(page.getByRole("definition").filter({ hasText: "home" })).toHaveText("home, work");
  await expect(page.getByText("No app can use")).toHaveCount(0);
  await expect(page.getByText(OPEN_AGAIN)).toHaveCount(0);
});

test("before a login for a profile with apps is kept, the page says to open them again", async ({ page }) => {
  await comeBack(page, { profiles: [profile("home"), profile("work", [], [APP])] });
  await expect(page.getByText(OPEN_AGAIN)).toBeVisible();
});

test("before a login in no profile is kept, the page says that no app can use it", async ({ page }) => {
  await comeBack(page, { finished: { ...FINISHED, profiles: [] } });
  await expect(page.getByText("No app can use this login until it's in a profile.")).toBeVisible();
});

test("a sign-in for a login that you have says nothing about profiles", async ({ page }) => {
  await comeBack(page, { finished: { ...FINISHED, is_new: false, account: null, profiles: [] } });
  await expect(button(page, "Keep")).toBeVisible();
  await expect(page.getByRole("main")).not.toContainText(/profile/i);
});

test("a refusal shows why, and leads on", async ({ page }) => {
  const { sent } = await comeBack(page, {
    refuse: { "POST /api/sign-ins/finish": [422, "The server's page said no, so nothing was saved."] },
  });
  await expect(page.getByRole("alert")).toContainText("said no, so nothing was saved");
  await expect(page).toHaveURL("/signed-in");
  expect(sent()).toHaveLength(1);
  await page.getByRole("link", { name: "Go to the logins" }).click();
  await expect(page).toHaveURL("/logins");
});

test("a refusal stays when I look at another tab and come back", async ({ page }) => {
  const { backend, sent } = await comeBack(page, {
    refuse: { "POST /api/sign-ins/finish": [422, "Sign out on the server's page, then try again."] },
  });
  await expect(page.getByRole("alert")).toContainText("Sign out on the server's page");
  backend.refuse = { "POST /api/sign-ins/finish": [422, "This sign-in isn't known anymore."] };
  for (const state of ["hidden", "visible"])
    await page.evaluate((value) => {
      Object.defineProperty(document, "visibilityState", { value, configurable: true });
      document.dispatchEvent(new Event("visibilitychange", { bubbles: true }));
      window.dispatchEvent(new Event("online"));
    }, state);
  await page.waitForTimeout(300);
  await expect(page.getByRole("alert")).toContainText("Sign out on the server's page");
  expect(sent()).toHaveLength(1);
});

test("a login that can't be kept says why, and can be tried again", async ({ page }) => {
  const { backend } = await comeBack(page, {
    refuse: { "POST /api/sign-ins/{id}/keep": [422, "There's already a login with this name."] },
  });
  await button(page, "Keep").click();
  await expect(page.getByRole("alert")).toContainText("already a login with this name");
  backend.refuse = {};
  await button(page, "Keep").click();
  await expect(page).toHaveURL("/logins");
});

test("without an answer there is nothing to finish", async ({ page }) => {
  const backend = await fake(page, { logins: LOGINS });
  await page.goto("/signed-in");
  await expect(page.getByRole("main")).toContainText("no sign-in to finish");
  expect(backend.requests.filter(({ request }) => request.startsWith("POST"))).toEqual([]);
});

const long = (name: string) => `${name.repeat(40)}@example.com`;
for (const width of [1280, 360])
  for (const [what, more] of [
    ["a new login", {}],
    ["an old login", { is_new: false, before: long("lee") }],
  ] as const) {
    test(`long names stay in their place, ${what}, ${width} pixels wide`, async ({ page }) => {
      await page.setViewportSize({ width, height: 800 });
      const others = Array.from({ length: 12 }, (_, i) => `${i}`.padEnd(16, "w"));
      await comeBack(page, { finished: { ...FINISHED, account: long("kim"), others, ...more } });
      await expect(button(page, "Keep")).toBeVisible();
      await nothingSticksOut(page);
    });
  }
