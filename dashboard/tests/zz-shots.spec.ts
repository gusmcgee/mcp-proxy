import { test } from "@playwright/test";
import { fake } from "./fake";
import { login, LOGINS, profile } from "./sample";
const OUT = "/mnt/project-files/dashboard-problems/shots";
test.use({ locale: "en-US", timezoneId: "America/New_York" });
const sick = [
  { ...login("mail_work"), note: "Never send from here", problem: "sign_in" as const },
  { ...login("mail_club"), kind: "sign_in" as const, own_client: true, problem: "client_id" as const },
  { ...login("calendar_home"), problem: "unusable" as const, reason: "bad_answers" as const },
  {
    ...login("calendar_work"),
    problem: "old_list" as const,
    reason: "list_too_long" as const,
    tools_from: "2027-01-01T17:03:00Z",
  },
  { ...login("desktop"), problem: "no_answer" as const, reason: "nothing_on_localhost" as const },
];
const logins = LOGINS.map((one) => sick.find(({ id }) => id === one.id) ?? one);
const at = (name: string, on?: string[]) => ({
  login: login(name).id,
  tools_on: on ?? login(name).tools.map(({ name }) => name),
});
const profiles = [
  profile(
    "general",
    LOGINS.map(({ name }) => at(name)),
  ),
  profile("work", [at("mail_work"), at("calendar_work")]),
  profile("trip", [at("mail_home")]),
];
for (const [size, width, height, deviceScaleFactor] of [
  ["wide", 1280, 640, 2],
  ["phone", 390, 844, 3],
] as const)
  test.describe(() => {
    test.use({ viewport: { width, height }, deviceScaleFactor });
    for (const [page_, path] of [
      ["logins", "/logins"],
      ["profile", "/"],
      ["healthy-tab", "/?profile=trip"],
    ] as const)
      test(`${size} ${page_}`, async ({ page }, { project }) => {
        await page.clock.setFixedTime("2027-01-01T22:00:00Z");
        await fake(page, { logins, profiles });
        await page.goto(path);
        if (page_ === "healthy-tab") await page.getByRole("link", { name: "trip", exact: true }).first().click();
        await page.waitForTimeout(500);
        await page.screenshot({ path: `${OUT}/${size}-${page_}-${project.name}.png`, fullPage: true });
      });
  });
