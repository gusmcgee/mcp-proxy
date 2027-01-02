import { AxeBuilder } from "@axe-core/playwright";
import { expect, type Page, test } from "@playwright/test";
import type * as Api from "../src/api.gen";
import { fake } from "./fake";
import { nothingSticksOut } from "./layout";
import { LOGINS, login, profile } from "./sample";

const NOW = Date.parse("2027-01-02T12:00:00Z");
const MINUTE = 60_000;

const call = (id: number, rest: Partial<Api.SavedCall> = {}): Api.SavedCall => ({
  id,
  began_at: new Date(NOW + (id - 1000) * MINUTE).toISOString(),
  took_ms: 400,
  login_id: login("mail_home").id,
  login: "mail_home",
  profile: "general",
  app: "Codex",
  tool: `tool_${id}`,
  outcome: "worked",
  reason: null,
  ...rest,
});
const silent = { outcome: "not_known", reason: "silent" } as const;

const pages = (page: Page) => page.getByRole("navigation", { name: "Pages" });
const activity = (page: Page, name: string) => pages(page).getByRole("link", { name, exact: true });
const allCalls = (page: Page) => page.getByRole("button", { name: "All calls", exact: true });
const rows = (page: Page) => page.getByRole("row").filter({ has: page.getByRole("cell") });
const row = (page: Page, text: string) => rows(page).filter({ hasText: text });
const tools = (page: Page) => rows(page).locator("td:nth-child(3)");

test.use({ timezoneId: "UTC", locale: "en-US" });
test.beforeEach(({ page }) => page.clock.install({ time: NOW }));
test.afterEach(async ({ page }) => {
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
});

test("the page starts with the calls that had a problem, and shows every call with a button", async ({ page }) => {
  const long = { began_at: "2027-01-01T09:05:00Z", took_ms: 754_000, profile: "work", app: "Laptop" };
  const calls = [
    call(1, { ...silent, ...long }),
    call(2, { outcome: "tool_error" }),
    call(3, { outcome: "stopped", took_ms: 8_460 }),
    call(4, { outcome: "asked" }),
    call(5),
    call(6, { outcome: "not_done", reason: "own_problem", took_ms: null }),
  ];
  await fake(page, { calls, logins: LOGINS });
  await page.goto("/activity");
  await expect(tools(page)).toHaveText(["tool_6", "tool_1"]);
  await expect(row(page, "tool_1").getByRole("cell")).toHaveText([
    "Jan 1, 9:05 AM",
    "mail_home",
    "tool_1",
    "work",
    "Laptop",
    "12 min 34 s",
    "Not known The server said nothing for four minutes.",
  ]);
  await expect(rows(page).locator("svg")).toHaveCount(2);
  await allCalls(page).click();
  await expect(tools(page)).toHaveText(["tool_6", "tool_5", "tool_4", "tool_3", "tool_2", "tool_1"]);
  await expect(rows(page).locator("td:nth-child(7)")).toHaveText([
    /^Not done/,
    "Worked",
    "Asked you",
    "Stopped",
    "Error from the tool",
    /^Not known/,
  ]);
  await expect(rows(page).locator("td:nth-child(6)")).toHaveText(["", "400 ms", "400 ms", "8.5 s", "400 ms", /./]);
  await expect(rows(page).locator("svg")).toHaveCount(2);
  await allCalls(page).click();
  await expect(tools(page)).toHaveText(["tool_6", "tool_1"]);
});

const SENTENCES: [Api.CallReason, Api.OutcomeWord, sentence: string, leadsToTheLogin?: true][] = [
  ["silent", "not_known", "The server said nothing for four minutes."],
  ["cut_off", "not_known", "The connection to the server broke off before its answer came."],
  ["server_error", "not_known", "The server answered with an error instead of a result."],
  ["unusable", "not_known", "The server's answer couldn't be used."],
  ["too_large", "not_known", "The server's answer was larger than 16 MB. Ask for less at once."],
  ["app_ended", "not_known", "The proxy ended without warning before the answer came."],
  ["unreachable", "not_done", "The server couldn't be reached.", true],
  ["refused", "not_done", "The server refused this login.", true],
  ["refused", "not_known", "The server refused this login.", true],
  ["unusable", "not_done", "The server couldn't be used.", true],
  [
    "more_access",
    "not_done",
    "The login doesn't have enough access for this tool. Sign in again to ask for more.",
    true,
  ],
  ["cant_show", "not_done", "The tool asked a question, and this app can't show any."],
  ["not_supported", "not_done", "The tool needs something that the proxy can't pass on."],
  ["nobody_answered", "not_done", "Nobody answered the tool's question."],
  ["not_allowed_anymore", "not_done", "It was switched off, removed or changed before the call was sent."],
  ["own_problem", "not_done", "The proxy had a problem of its own. Its log says more."],
];

test("a problem says whether the call happened and why, and leads to the login if that solves it", async ({ page }) => {
  const calls = SENTENCES.map(([reason, outcome], i) => call(100 + i, { reason, outcome }));
  await fake(page, { calls: [...calls, call(200, { outcome: "not_known" })], logins: LOGINS });
  await page.goto("/activity");
  await expect(row(page, "tool_200").getByRole("cell").last()).toHaveText("Not known");
  for (const [i, [, outcome, sentence, leadsToTheLogin]] of SENTENCES.entries()) {
    const word = outcome === "not_done" ? "Not done" : "Not known";
    const problem = row(page, `tool_${100 + i}`);
    await expect(problem.getByRole("cell").last()).toHaveText(`${word} ${sentence}`);
    await expect(problem.getByRole("link")).toHaveCount(leadsToTheLogin ? 1 : 0);
  }
});

test("the link of a call shows its login, and a deleted login has none", async ({ page }) => {
  const logins = Array.from({ length: 60 }, (_, id) => ({ ...login("mail_home"), id, name: `mail_${id + 10}` }));
  const refused = { outcome: "not_done", reason: "refused" } as const;
  const calls = [
    call(1, { ...refused, login_id: 55, login: "mail_65" }),
    call(2, { ...refused, login_id: null, login: "gone" }),
  ];
  await fake(page, { calls, logins });
  await page.goto("/activity");
  await expect(row(page, "gone")).toBeVisible();
  await expect(row(page, "gone").getByRole("link")).toHaveCount(0);
  await row(page, "mail_65").getByRole("link", { name: "mail_65" }).click();
  const linkedTo = page.getByRole("region", { name: "mail_65", exact: true });
  await expect(linkedTo).toBeInViewport();
  const background = (name: string) =>
    page.getByRole("region", { name, exact: true }).evaluate((login) => getComputedStyle(login).backgroundColor);
  expect(await background("mail_65")).not.toBe(await background("mail_64"));
});

test("older calls come with a button, a hundred at a time", async ({ page }) => {
  await fake(page, { calls: Array.from({ length: 250 }, (_, i) => call(i + 1, silent)) });
  await page.goto("/activity");
  const older = page.getByRole("button", { name: "Show older calls" });
  for (const shown of [100, 200]) {
    await expect(rows(page)).toHaveCount(shown);
    await older.click();
  }
  await expect(rows(page)).toHaveCount(250);
  await expect(tools(page).last()).toHaveText("tool_1");
  await expect(older).toHaveCount(0);
});

for (const [missing, sentence] of [
  [1, "1 call is missing here since the proxy last started, because it couldn't be saved."],
  [3, "3 calls are missing here since the proxy last started, because they couldn't be saved."],
] as const) {
  test(`the page says that ${missing} can't be shown`, async ({ page }) => {
    await fake(page, { missing });
    await page.goto("/activity");
    await expect(page.getByText(sentence)).toBeVisible();
  });
}

test("without a call the page stays empty", async ({ page }) => {
  await fake(page, { calls: [call(1)] });
  await page.goto("/activity");
  await expect(page.getByRole("main")).toHaveText("ActivityCalls with a problem in the last 7 daysAll calls");
  await allCalls(page).click();
  await expect(rows(page)).toHaveCount(1);
});

test("the page says why the calls can't be loaded", async ({ page }) => {
  const backend = await fake(page, { calls: [call(1, silent)], refuse: { "GET /api/calls": [500, "No space left."] } });
  await page.goto("/activity");
  await expect(page.getByRole("alert")).toHaveText("The calls couldn't be loaded. No space left.");
  backend.refuse = {};
  await page.getByRole("button", { name: "Try again" }).click();
  await expect(rows(page)).toHaveCount(1);
});

test("the menu counts the problems since you last looked, also those of calls that began before", async ({ page }) => {
  const slow = call(1, { ...silent, took_ms: 999 * MINUTE });
  const backend = await fake(page, { calls: [call(2, silent), call(3, silent), call(4)], logins: [] });
  await page.goto("/logins");
  await expect(activity(page, "Activity 2 with a problem")).toBeVisible();
  await activity(page, "Activity 2 with a problem").click();
  await expect(activity(page, "Activity")).toBeVisible();
  await expect(tools(page)).toHaveText(["tool_3", "tool_2"]);
  await page.goto("/logins");
  await expect(activity(page, "Activity")).toBeVisible();
  backend.calls.push(slow, call(5));
  await page.clock.runFor(10_000);
  await expect(activity(page, "Activity 1 with a problem")).toBeVisible();
});

test("an open page shows a new call within ten seconds and counts it as seen", async ({ page }) => {
  const backend = await fake(page, { calls: [call(1, silent)] });
  await page.goto("/activity", { waitUntil: "networkidle" });
  await expect(rows(page)).toHaveCount(1);
  backend.calls.push(call(2, silent));
  await page.clock.runFor(10_000);
  await expect(tools(page)).toHaveText(["tool_2", "tool_1"]);
  await expect(activity(page, "Activity")).toBeVisible();
});

for (const width of [1280, 1024, 390, 360]) {
  test(`long names and both marks in the menu fit in a window ${width} pixels wide`, async ({ page }) => {
    await page.setViewportSize({ width, height: 800 });
    const long = {
      login: "a_login_with_a_very_long_label_for_mail",
      tool: "create_or_update_the_very_long_named_resource_in_batch",
      profile: "Everything at home and at work",
      app: "Claude Code on the old laptop in the kitchen",
      outcome: "not_done",
      reason: "more_access",
      took_ms: 754_000,
    } as const;
    const logins = Array.from({ length: 12 }, (_, id) => ({ ...login("mail_work"), id, name: `mail_${id}` }));
    const calls = Array.from({ length: 12 }, (_, i) => call(i + 1, long));
    await fake(page, { calls, logins, profiles: [profile("general")] });
    await page.goto("/");
    await expect(activity(page, "Activity 12 with a problem")).toBeVisible();
    await nothingSticksOut(page);
    await activity(page, "Activity 12 with a problem").click();
    await expect(rows(page)).toHaveCount(12);
    await nothingSticksOut(page);
    const cells = await rows(page).first().getByRole("cell").all();
    const boxes = await Promise.all(cells.map((cell) => cell.boundingBox()));
    for (const [i, a] of boxes.entries())
      for (const b of boxes.slice(i + 1)) {
        const overlap =
          a!.x < b!.x + b!.width && b!.x < a!.x + a!.width && a!.y < b!.y + b!.height && b!.y < a!.y + a!.height;
        expect(overlap, `${JSON.stringify(a)} ${JSON.stringify(b)}`).toBe(false);
      }
  });
}
