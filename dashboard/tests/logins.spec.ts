import { AxeBuilder } from "@axe-core/playwright";
import { expect, type Page, test } from "@playwright/test";
import { fake } from "./fake";
import { nothingSticksOut } from "./layout";
import { inProfile, LOGINS, login, profile as made, PROFILES } from "./sample";

const SAMPLE = { logins: LOGINS, profiles: PROFILES };

const link = (page: Page, name: string) => page.getByRole("link", { name, exact: true });
const row = (page: Page, name: string) => page.getByRole("region", { name, exact: true });
const pages = (page: Page) => page.getByRole("navigation", { name: "Pages" });

test.afterEach(async ({ page }) => {
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
});

test("the header leads to the profiles and the logins, and marks where you are", async ({ page }) => {
  await fake(page, SAMPLE);
  await page.goto("/");
  const current = pages(page).locator("[aria-current]");
  await expect(current).toHaveText(["Profiles"]);
  await link(page, "Logins").click();
  await expect(page.getByRole("heading", { name: "Logins" })).toBeVisible();
  await expect(current).toHaveText(["Logins"]);
  await pages(page).getByRole("link", { name: "Profiles" }).click();
  await expect(page.getByRole("region", { name: "general" })).toBeVisible();
  await link(page, "work").click();
  await expect(page.getByRole("region", { name: "work" })).toBeVisible();
  await expect(current).toHaveText(["Profiles"]);
});

test("every login shows its server, account, problem and profiles, each column in one line", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 790 });
  await fake(page, { ...SAMPLE, profiles: [...PROFILES, made("trip", [inProfile("calendar_work")])] });
  await page.goto("/logins");
  await expect(row(page, "mail_home")).toHaveText(/^\s*mail_home\s*mail\.example\s*sam@home\.example\s*general\s*$/);
  await expect(row(page, "calendar_work")).toContainText("general, work, trip");
  await expect(row(page, "calendar_work")).toContainText("Not known");
  await expect(row(page, "desktop")).toContainText("http://localhost:8931");
  await expect(row(page, "desktop")).toContainText("Can't reach");
  await expect(row(page, "mail_work")).toContainText("Needs sign-in");
  await expect(row(page, "mail_club")).toContainText("Client ID rejected");

  const left = async (place: Page | ReturnType<typeof row>, text: string) =>
    (await place.getByText(text, { exact: true }).filter({ visible: true }).first().boundingBox())!.x;
  const main = page.getByRole("main");
  const head = async (text: string) =>
    (await main.getByText(text, { exact: true }).filter({ visible: true }).last().boundingBox())!.x;
  for (const [column, name, text] of [
    ["Server", "mail_home", "mail.example"],
    ["Server", "calendar_work", "calendar.example"],
    ["Account", "mail_home", "sam@home.example"],
    ["Account", "calendar_work", "Not known"],
    ["Problem", "mail_work", "Needs sign-in"],
    ["Profiles", "mail_home", "general"],
    ["Profiles", "mail_work", "general"],
  ] as const) {
    const sign = column === "Problem" ? 21 : 0;
    expect(Math.abs((await left(row(page, name), text)) - sign - (await head(column))), column).toBeLessThan(1);
  }
});

test("logins are in the same order as on a profile's page: those with a problem first, then by name", async ({
  page,
}) => {
  await fake(page, { ...SAMPLE, logins: LOGINS.toReversed() });
  await page.goto("/logins");
  await expect(row(page, "mail_home")).toBeVisible();
  const order = await page.getByRole("region").evaluateAll((all) => all.map((one) => one.getAttribute("aria-label")));
  expect(order).toEqual([
    "desktop",
    "mail_club",
    "mail_work",
    "mail_home",
    "calendar_home",
    "calendar_work",
    "desktop_old",
  ]);
});

test("a profile's name leads to that profile, and a login that no profile has says so", async ({ page }) => {
  await fake(page, { logins: LOGINS, profiles: [PROFILES[1]!] });
  await page.goto("/logins");
  await expect(row(page, "mail_home")).toContainText("None");
  await expect(row(page, "mail_work")).not.toContainText("None");
  await row(page, "mail_work").getByRole("link", { name: "work" }).click();
  await expect(page).toHaveURL("/profiles/id-of-work");
  await expect(page.getByRole("region", { name: "work" })).toContainText("calendar_work");
});

test("accounts and problems that no login has take no column", async ({ page }) => {
  await fake(page, { logins: [{ ...login("mail_home"), account: undefined, problem: undefined }] });
  await page.goto("/logins");
  await expect(row(page, "mail_home")).toContainText("mail.example");
  const main = page.getByRole("main");
  await expect(main.getByText("Server", { exact: true })).toBeVisible();
  for (const column of ["Account", "Problem"]) await expect(main.getByText(column, { exact: true })).toHaveCount(0);
});

test("without any login, it says so", async ({ page }) => {
  await fake(page, { profiles: [made("general")] });
  await page.goto("/logins");
  await expect(page.getByRole("main")).toContainText("No logins yet");
  await expect(page.getByText("Server", { exact: true })).toHaveCount(0);
});

for (const [request, what] of [
  ["GET /api/logins", "The logins"],
  ["GET /api/profiles", "The profiles"],
] as const) {
  test(`if ${request} fails, the page says so, and it can be asked for again`, async ({ page }) => {
    const backend = await fake(page, { ...SAMPLE, refuse: { [request]: [503, "Something went wrong."] } });
    await page.goto("/logins");
    await expect(page.getByRole("alert")).toHaveText(`${what} couldn't be loaded. Something went wrong.`);
    await expect(page.getByText("No logins yet")).toHaveCount(0);
    backend.refuse = {};
    await page.getByRole("button", { name: "Try again" }).click();
    await expect(row(page, "mail_home")).toBeVisible();
  });
}

test("in a narrow window, a login takes two lines: its name and problem, then its account and profiles", async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await fake(page, SAMPLE);
  await page.goto("/logins");
  const top = async (name: string, text: string) =>
    (await row(page, name).getByText(text, { exact: true }).filter({ visible: true }).boundingBox())!.y;
  const first = await top("mail_work", "mail_work");
  const second = await top("mail_work", "sam@work.example");
  expect(Math.abs((await top("mail_work", "Needs sign-in")) - first)).toBeLessThan(4);
  expect(Math.abs((await top("mail_work", "general")) - second)).toBeLessThan(4);
  expect(second - first).toBeGreaterThan(14);
  await expect(row(page, "desktop").getByText("http://localhost:8931")).toBeVisible();
  await nothingSticksOut(page);
});

for (const width of [1280, 1024, 390]) {
  test(`long names and many profiles fit on a page ${width} pixels wide`, async ({ page }) => {
    await page.setViewportSize({ width, height: 800 });
    const logins = Array.from({ length: 30 }, (_, id) => ({
      id,
      name: `${id}`.padEnd(60, "m"),
      server: `https://${"maps".repeat(15)}${id}.example`,
      tools: [],
      account: `${"sam".repeat(30)}@maps.example`,
      kind: "key" as const,
      note: "",
      problem: "client_id" as const,
    }));
    const inside = logins.map(({ id }) => ({ login: id, tools_on: [] }));
    const profiles = Array.from({ length: 12 }, (_, i) => made(`${i}`.padEnd(60, "W"), inside));
    await fake(page, { logins, profiles });
    await page.goto("/logins");
    await expect(page.getByRole("region")).toHaveCount(30);
    await nothingSticksOut(page);
  });
}
