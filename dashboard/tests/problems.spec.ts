import { AxeBuilder } from "@axe-core/playwright";
import { expect, type Page, test } from "@playwright/test";
import { fake } from "./fake";
import { nothingSticksOut } from "./layout";
import { inProfile, login, profile } from "./sample";

const pages = (page: Page) => page.getByRole("navigation", { name: "Pages" });
const tabs = (page: Page) => page.getByRole("navigation", { name: "Profiles" });
const row = (page: Page, name: string) => page.getByRole("region", { name, exact: true });
const badge = (page: Page, count: number) => pages(page).getByRole("link", { name: `Logins ${count} with a problem` });
const marked = (page: Page, name: string) => tabs(page).getByRole("link", { name: `${name} has a problem` });
const broken = { problem: "sign_in", reason: null } as const;

test.afterEach(async ({ page }) => {
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
});

test("every page shows how many logins have a problem, and each profile's tab whether one of its logins does", async ({
  page,
}) => {
  await fake(page, {
    logins: [login("mail_work"), login("mail_home"), login("desktop")],
    profiles: [
      profile("well", [inProfile("mail_home")]),
      profile("ill", [inProfile("mail_home"), inProfile("mail_work")]),
      profile("empty"),
    ],
  });
  await page.goto("/");
  await expect(badge(page, 2)).toHaveText(/^Logins2/);
  await expect(marked(page, "ill").locator("svg")).toBeVisible();
  for (const name of ["well", "empty"]) {
    const tab = tabs(page).getByRole("link", { name, exact: true });
    await expect(tab).toBeVisible();
    await expect(tab.locator("svg")).toHaveCount(0);
  }
  for (const path of ["/logins", "/new-login"]) {
    await page.goto(path);
    await expect(badge(page, 2)).toBeVisible();
  }
});

test("without a problem, nothing in the menu is marked", async ({ page }) => {
  await fake(page, { logins: [login("mail_home")], profiles: [profile("general", [inProfile("mail_home")])] });
  await page.goto("/logins");
  await expect(row(page, "mail_home")).toBeVisible();
  await expect(pages(page).getByRole("link", { name: "Logins", exact: true })).toBeVisible();
  await expect(pages(page).locator("svg")).toHaveCount(0);
});

test("on a phone, the marked menu fits beside the name", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 800 });
  const logins = Array.from({ length: 12 }, (_, id) => ({ ...login("mail_home"), ...broken, id, name: `mail_${id}` }));
  await fake(page, { logins, profiles: [profile("general")] });
  await page.goto("/");
  await expect(badge(page, 12)).toBeVisible();
  const heights = await pages(page)
    .getByRole("link")
    .evaluateAll((links) => links.map((link) => link.getBoundingClientRect().height));
  expect(new Set(heights).size).toBe(1);
  await nothingSticksOut(page);
});

test.describe("an open page", () => {
  test.beforeEach(({ page }) => page.clock.install({ time: "2027-01-01T20:00:00Z" }));
  const openWithAllAnswers = (page: Page, path: string) => page.goto(path, { waitUntil: "networkidle" });

  test("shows a new problem, a new login and a new app within ten seconds", async ({ page }) => {
    const backend = await fake(page, {
      logins: [login("mail_home")],
      profiles: [profile("general", [inProfile("mail_home")])],
    });
    await openWithAllAnswers(page, "/");
    await expect(page.getByText("mail_home")).toBeVisible();
    backend.logins = [{ ...login("mail_home"), ...broken }, login("calendar_home")];
    const app = { id: "a", name: "Codex", connected_at: "2027-01-01T20:00:00Z", last_used_at: null };
    backend.profiles = [profile("general", [inProfile("mail_home"), inProfile("calendar_home")], [app])];
    await page.clock.runFor(10_000);
    await expect(page.getByText("Needs sign-in")).toBeVisible();
    await expect(page.getByText("calendar_home")).toBeVisible();
    await expect(page.getByText("Codex")).toBeVisible();
    await expect(badge(page, 1)).toBeVisible();
    await expect(marked(page, "general")).toBeVisible();
  });

  test("asks for each thing once in ten seconds", async ({ page }) => {
    const backend = await fake(page, { logins: [login("mail_home")], profiles: [profile("general")] });
    const answerWith = (round: number) => {
      backend.logins = [{ ...login("mail_home"), name: `login_${round}` }];
      backend.profiles = [profile(`profile_${round}`, [inProfile("mail_home")])];
    };
    const answersShown = async (round: number) => {
      await expect(page.getByText(`login_${round}`)).toBeVisible();
      await expect(tabs(page).getByRole("link", { name: `profile_${round}` })).toBeVisible();
    };
    await openWithAllAnswers(page, "/logins");
    await expect(row(page, "mail_home")).toBeVisible();
    await page.clock.runFor(5_000);
    answerWith(0);
    await pages(page).getByRole("link", { name: "Profiles" }).click();
    await answersShown(0);
    const pauses = await page.evaluateHandle(() => {
      const pauses: { [url: string]: number[] } = {};
      const answered: { [url: string]: number } = {};
      const ask = window.fetch.bind(window);
      window.fetch = async (request, options) => {
        const { url } = new Request(request);
        if (url in answered) (pauses[url] ??= []).push(Date.now() - answered[url]!);
        const answer = await ask(request, options);
        answered[url] = Date.now();
        return answer;
      };
      return pauses;
    });
    for (const round of [1, 2, 3]) {
      answerWith(round);
      await page.clock.runFor(10_000);
      await answersShown(round);
    }
    const pausesOf = await pauses.jsonValue();
    expect(Object.keys(pausesOf).sort()).toEqual([
      "http://localhost:4173/api/calls/news",
      "http://localhost:4173/api/logins",
      "http://localhost:4173/api/profiles",
    ]);
    for (const pauses of Object.values(pausesOf)) {
      expect(pauses).toHaveLength(2);
      expect(Math.min(...pauses)).toBeGreaterThanOrEqual(10_000);
    }
  });

  test("keeps what you're typing when another login gets a problem", async ({ page }) => {
    const [first, second] = [
      { ...login("mail_home"), ...broken },
      { ...login("calendar_home"), name: "other" },
    ];
    const backend = await fake(page, { logins: [second, { ...first, name: "mine" }] });
    await openWithAllAnswers(page, "/logins");
    await row(page, "mine").getByRole("button", { name: "Change key" }).click();
    const dialog = page.getByRole("dialog");
    const field = dialog.getByLabel("New key");
    await field.fill("made-up-key");
    backend.logins = [
      { ...second, ...broken, name: "a_first_one" },
      { ...first, name: "mine" },
    ];
    await page.clock.runFor(10_000);
    await expect(badge(page, 2)).toBeAttached();
    await expect(field).toHaveValue("made-up-key");
    await expect(field).toBeFocused();
    expect(await dialog.evaluate((it) => it.matches(":modal"))).toBe(true);
  });

  test("still says that the proxy refused while it asks again", async ({ page }) => {
    const backend = await fake(page, { logins: [login("mail_home")], profiles: [profile("general")] });
    await openWithAllAnswers(page, "/logins");
    await expect(row(page, "mail_home")).toBeVisible();
    backend.refuse["GET /api/logins"] = [500, "The database is gone."];
    await page.clock.runFor(10_000);
    const problem = page.getByText("The logins couldn't be loaded. The database is gone.");
    await expect(problem).toBeVisible();
    await expect(row(page, "mail_home")).toBeVisible();
    const asked = page.waitForRequest("/api/logins");
    await page.route("/api/logins", () => {});
    await page.clock.runFor(10_000);
    await asked;
    await expect(problem).toBeVisible();
  });
});
