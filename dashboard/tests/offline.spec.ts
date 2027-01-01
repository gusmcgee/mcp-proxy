import { expect, type Page, test } from "@playwright/test";
import { fake } from "./fake";

const PAGE = "/approve?client_id=made-up";
const approval = {
  says: "Claude Code",
  name: "Claude Code",
  profile: "trip",
  returns_to: "http://127.0.0.1:5555/",
  logins: [],
  can_change: [],
};

const approve = (page: Page) => page.getByRole("button", { name: "Approve", exact: true });

test("a button pressed offline says that it didn't work, and nothing is sent later", async ({ context, page }) => {
  const backend = await fake(page, { approval });
  const asked = (request: string) => backend.requests.filter((sent) => sent.request === request).length;
  await page.goto(PAGE);
  await expect(approve(page)).toBeEnabled();

  await context.setOffline(true);
  await page.route("/api/approval", (route) => route.abort("internetdisconnected"));
  await approve(page).click();
  await expect(page.getByRole("alert")).toContainText("The proxy doesn't answer");

  await page.unroute("/api/approval");
  const before = asked("GET /api/state");
  await context.setOffline(false);
  await expect.poll(() => asked("GET /api/state"), "back online, the page asks for what's new").toBeGreaterThan(before);
  expect(asked("POST /api/approval")).toBe(0);
});

test("offline, the page still asks a proxy that it can reach, such as one on the same computer", async ({
  context,
  page,
}) => {
  const backend = await fake(page, { approval });
  await page.goto(PAGE);
  await expect(approve(page)).toBeEnabled();

  await context.setOffline(true);
  backend.state = "signed_out";
  await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange", { bubbles: true })));
  await expect(page.getByLabel("Password", { exact: true })).toBeVisible();
});
