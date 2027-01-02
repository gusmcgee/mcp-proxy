import { AxeBuilder } from "@axe-core/playwright";
import { expect, type Locator, type Page, test } from "@playwright/test";
import type * as Api from "../src/api.gen";
import { fake } from "./fake";
import { nothingSticksOut } from "./layout";
import { LOGINS, login, profile as made } from "./sample";

const URL_TYPED = "https://maps.example/mcp";
const THERE = "http://127.0.0.1:5555/authorize?state=made-up";
const LOGIN = { url: URL_TYPED, name: "maps", note: "", profiles: ["id-of-work"] };
const SECRET = "made-up-key-secret";

const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
const field = (page: Page, name: string) => page.getByLabel(name, { exact: true });
const radio = (page: Page, name: string) => page.getByRole("radio", { name, exact: true });
const row = (page: Page, name: string) => page.getByRole("region", { name, exact: true });

async function start(page: Page, given: Parameters<typeof fake>[1]) {
  const backend = await fake(page, { profiles: [made("work")], go: THERE, ...given });
  await page.route(THERE, (route) =>
    route.fulfill({
      contentType: "text/html",
      body: '<html lang="en"><title>Maps</title><main><h1>The server\'s page</h1></main>',
    }),
  );
  return () =>
    backend.requests
      .filter(({ request }) => !request.startsWith("GET") && request !== "POST /api/logins/check")
      .map(({ request, body }) => [request, body]);
}

async function check(page: Page, url = URL_TYPED) {
  await field(page, "Server URL").fill(url);
  await button(page, "Check").click();
  await expect(field(page, "Name")).toBeVisible();
}

const leads = (page: Page) => expect(page.getByRole("heading", { name: "The server's page" })).toBeVisible();

test.afterEach(async ({ page }) => {
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
});

test("a server with a sign-in page opens it, and a name is all it needs", async ({ page }) => {
  const sent = await start(page, { found: { needs: "browser", tools: null } });
  await page.goto("/profiles/id-of-work/new-login");
  await check(page);
  await expect(radio(page, "On the server's page")).toBeChecked();
  await expect(field(page, "Name")).toBeFocused();
  await expect(field(page, "Client ID")).toHaveCount(0);
  await field(page, "Name").fill("maps");
  await button(page, "Sign in").click();
  await leads(page);
  expect(sent()).toEqual([["POST /api/sign-ins", LOGIN]]);
});

for (const [needs, ways] of [
  ["browser", ["On the server's page", "With your own client ID", "With a key", "Not needed"]],
  ["own_client", ["With your own client ID", "With a key", "Not needed"]],
  ["key", ["With a key", "Not needed"]],
  ["nothing", ["With a key", "Not needed"]],
] as const) {
  test(`a server that needs "${needs}" offers only the ways that it has`, async ({ page }) => {
    await start(page, { found: { needs } });
    await page.goto("/new-login");
    await check(page);
    const offered = page.getByRole("radiogroup", { name: "Sign in" }).getByRole("radio");
    await expect(offered).toHaveCount(ways.length);
    for (const way of ways) await expect(radio(page, way)).toBeVisible();
  });
}

test("a client ID of your own comes with what you need to make one, and with optional settings", async ({
  page,
  context,
}) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  const help = "https://maps.example/help";
  const sent = await start(page, { found: { needs: "own_client", help } });
  await page.goto("/profiles/id-of-work/new-login");
  await check(page);
  await expect(field(page, "Client ID")).toBeFocused();
  await button(page, "Copy").click();
  await expect(button(page, "Copied")).toBeVisible();
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe("http://localhost:4173/signed-in");
  const instructions = page.getByRole("link", { name: "Its instructions" });
  await expect(instructions).toHaveAttribute("href", help);
  await expect(instructions).toHaveAttribute("target", "_blank");
  await expect(field(page, "Client secret")).toHaveAttribute("type", "password");
  await expect(field(page, "Client secret")).toHaveAttribute("autocomplete", "new-password");

  await field(page, "Name").fill("maps");
  await button(page, "Sign in").click();
  expect(sent(), "an empty client ID is none").toEqual([]);
  await field(page, "Client ID").fill("mine");
  await field(page, "Client secret").fill(SECRET);
  await field(page, "Permissions").fill("read write");
  await expect(field(page, "Parameters")).toHaveAccessibleDescription(/with & between them/);
  await field(page, "Parameters").fill("access_type=offline");
  await button(page, "Sign in").click();
  await leads(page);
  const own = { own_client: { id: "mine", secret: SECRET }, scopes: "read write", extra: "access_type=offline" };
  expect(sent()).toEqual([["POST /api/sign-ins", { ...LOGIN, ...own }]]);
});

test("a client ID can come without a secret, and a server without instructions has no link to any", async ({
  page,
}) => {
  const sent = await start(page, { found: { needs: "own_client" } });
  await page.goto("/profiles/id-of-work/new-login");
  await check(page);
  await expect(page.getByRole("link", { name: "Its instructions" })).toHaveCount(0);
  await expect(page.getByRole("radiogroup", { name: "Client ID from" })).toHaveCount(0);
  await field(page, "Client ID").fill("mine");
  await field(page, "Name").fill("maps");
  await button(page, "Sign in").click();
  await leads(page);
  expect(sent()).toMatchObject([["POST /api/sign-ins", { own_client: { id: "mine" } }]]);
  expect(JSON.stringify(sent())).not.toContain("secret");
});

const REUSABLE: Api.Reusable[] = [
  { login: 7, name: "office" },
  { login: 9, name: "club" },
];

test("the client ID of another login is used unless you enter one", async ({ page }) => {
  const sent = await start(page, { found: { needs: "own_client", reusable: REUSABLE } });
  await page.goto("/profiles/id-of-work/new-login");
  await check(page);
  await expect(radio(page, "office")).toBeChecked();
  await expect(field(page, "Client ID")).toHaveCount(0);
  await expect(button(page, "Copy")).toHaveCount(0);
  await expect(field(page, "Name"), "nothing else is needed").toBeFocused();
  await radio(page, "Enter another").check();
  await field(page, "Client ID").fill("mine");
  await radio(page, "club").check();
  await field(page, "Name").fill("maps");
  await button(page, "Sign in").click();
  await leads(page);
  expect(sent()).toMatchObject([["POST /api/sign-ins", { own_client: { from_login: 9 } }]]);
});

test("what was typed for one server isn't kept for another", async ({ page }) => {
  await start(page, { found: { needs: "own_client" } });
  await page.goto("/new-login");
  await check(page);
  const typed = ["Client ID", "Client secret", "Permissions", "Parameters"];
  for (const name of typed) await field(page, name).fill("made-up");
  await field(page, "Name").fill("maps");
  await check(page, "https://elsewhere.example/mcp");
  for (const name of typed) await expect(field(page, name)).toHaveValue("");
  await expect(field(page, "Name")).toHaveValue("maps");
});

test("a client ID isn't sent for a sign-in on the server's page", async ({ page }) => {
  const sent = await start(page, { found: { needs: "browser", reusable: REUSABLE } });
  await page.goto("/profiles/id-of-work/new-login");
  await check(page);
  await radio(page, "With your own client ID").check();
  await field(page, "Permissions").fill("read");
  await radio(page, "On the server's page").check();
  await field(page, "Name").fill("maps");
  await button(page, "Sign in").click();
  await leads(page);
  expect(sent()).toEqual([["POST /api/sign-ins", LOGIN]]);
});

test("a sign-in page that can't be used says why, beside the key", async ({ page }) => {
  const why = "This server's sign-in leads to an address that it may not lead to.";
  await start(page, { found: { needs: "key", why_no_page: why, tools: null } });
  await page.goto("/new-login");
  await check(page);
  await expect(page.getByRole("alert")).toHaveText(why);
  await expect(field(page, "Key")).toBeVisible();
});

test("a sign-in that can't start says why, and keeps what was typed", async ({ page }) => {
  const why = "There's already a login with this name.";
  await start(page, { found: { needs: "browser" }, refuse: { "POST /api/sign-ins": [422, why] } });
  await page.goto("/new-login");
  await check(page);
  await field(page, "Name").fill("maps");
  await button(page, "Sign in").click();
  await expect(page.getByRole("alert")).toHaveText(why);
  await expect(field(page, "Name")).toHaveValue("maps");
});

const signsIn = (rest: Partial<Api.Login>): Api.Login => ({ ...login("mail_work"), kind: "sign_in", ...rest });
const again = `POST /api/logins/${login("mail_work").id}/sign-in`;

for (const [what, rest] of [
  ["whose sign-in ended", { problem: "sign_in" }],
  ["whose own client ID works but whose sign-in ended", { problem: "sign_in", own_client: true }],
  ["that the server forgot", { problem: "client_id" }],
] as const) {
  test(`a login ${what} has the button "Sign in again"`, async ({ page }) => {
    const sent = await start(page, { logins: [signsIn(rest), signsIn({ id: 50, name: "fine", problem: null })] });
    await page.goto("/logins");
    await expect(row(page, "fine").getByRole("button")).toHaveCount(1);
    await row(page, "mail_work").getByRole("button", { name: "Sign in again" }).click();
    await leads(page);
    expect(sent()).toEqual([[again, {}]]);
  });
}

test("a login without a problem can sign in again from its menu", async ({ page }) => {
  const sent = await start(page, { logins: [signsIn({ problem: null })] });
  await page.goto("/logins");
  await button(page, "More for mail_work").click();
  await page.getByRole("menuitem", { name: "Sign in again" }).click();
  await leads(page);
  expect(sent()).toEqual([[again, {}]]);
});

for (const [kind, other] of [
  ["open", "Add key"],
  ["address", "Change address"],
] as const) {
  test(`a login of the kind "${kind}" whose server wants a sign-in now can sign in there`, async ({ page }) => {
    const why = "This server has no sign-in page. It may want a key instead.";
    const sent = await start(page, {
      logins: [{ ...login("mail_work"), kind, problem: "sign_in" }],
      refuse: { "POST /api/logins/{id}/sign-in": [422, why] },
    });
    await page.goto("/logins");
    const buttons = row(page, "mail_work").getByRole("button");
    await expect(buttons).toHaveText(["", "Sign in", other]);
    const look = (one: Locator) => one.evaluate((element) => getComputedStyle(element).backgroundColor);
    expect(await look(button(page, other))).not.toBe(await look(button(page, "Sign in")));
    await button(page, "Sign in").click();
    await expect(row(page, "mail_work").getByRole("alert")).toHaveText(why);
    await expect(button(page, other)).toBeVisible();
    expect(sent()).toEqual([[again, {}]]);
  });
}

test("a login without a key can sign in with settings of its own", async ({ page }) => {
  const sent = await start(page, { logins: [{ ...login("mail_work"), kind: "open", problem: null }] });
  await page.goto("/logins");
  await button(page, "More for mail_work").click();
  await page.getByRole("menuitem", { name: "Sign in with settings" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toHaveAccessibleName("Sign in to mail_work with settings");
  await expect(dialog).toContainText(new URL("/signed-in", page.url()).href);
  await field(page, "Client ID").fill("mine");
  await field(page, "Client secret").fill(SECRET);
  await field(page, "Permissions").fill("read");
  await field(page, "Parameters").fill("tenant=a");
  await dialog.getByRole("button", { name: "Sign in" }).click();
  await leads(page);
  const own_client = { id: "mine", secret: SECRET };
  expect(sent()).toEqual([[again, { own_client, scopes: "read", extra: "tenant=a" }]]);
});

test("a first sign-in can ask for other permissions without a client ID", async ({ page }) => {
  const sent = await start(page, { logins: [{ ...login("mail_work"), kind: "open", problem: null }] });
  await page.goto("/logins");
  await button(page, "More for mail_work").click();
  await page.getByRole("menuitem", { name: "Sign in with settings" }).click();
  await field(page, "Permissions").fill("read");
  await page.keyboard.press("Enter");
  await leads(page);
  expect(sent()).toEqual([[again, { scopes: "read", extra: "" }]]);
});

test("a login without a key can sign in from its menu", async ({ page }) => {
  const sent = await start(page, { logins: [{ ...login("mail_work"), kind: "open", problem: null }] });
  await page.goto("/logins");
  await button(page, "More for mail_work").click();
  await page.getByRole("menuitem", { name: "Sign in", exact: true }).click();
  await leads(page);
  expect(sent()).toEqual([[again, {}]]);
});

test("a refused client ID can be corrected", async ({ page }) => {
  const sent = await start(page, { logins: [signsIn({ problem: "client_id", own_client: true })] });
  await page.goto("/logins");
  await button(page, "Change client ID").click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toHaveAccessibleName("Change the client ID of mail_work");
  await expect(dialog).toContainText(new URL("/signed-in", page.url()).href);
  await field(page, "Client ID").fill("mine");
  await field(page, "Client secret").fill(SECRET);
  await button(page, "Cancel").click();
  await button(page, "Change client ID").click();
  await expect(field(page, "Client secret")).toHaveValue("");
  await field(page, "Client ID").fill("mine");
  await field(page, "Client secret").fill(SECRET);
  await dialog.getByRole("button", { name: "Sign in" }).click();
  await leads(page);
  expect(sent()).toEqual([[again, { own_client: { id: "mine", secret: SECRET } }]]);
});

test("the permissions of a login can be changed", async ({ page }) => {
  const permissions = ["read", "write"];
  const sent = await start(page, { logins: [signsIn({ problem: null, permissions })] });
  await page.goto("/logins");
  const change = async () => {
    await button(page, "More for mail_work").click();
    await page.getByRole("menuitem", { name: "Change permissions" }).click();
  };
  await change();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toHaveAccessibleName("Change the permissions of mail_work");
  await expect(field(page, "Permissions")).toHaveValue("read write");
  await field(page, "Permissions").fill("something else");
  await button(page, "Cancel").click();
  await change();
  await expect(field(page, "Permissions")).toHaveValue("read write");
  await field(page, "Permissions").fill("read");
  await dialog.getByRole("button", { name: "Sign in" }).click();
  await leads(page);
  expect(sent()).toEqual([[again, { scopes: "read" }]]);
});

test("a login can go back to the server's usual permissions", async ({ page }) => {
  const sent = await start(page, { logins: [signsIn({ problem: null, permissions: ["read"] })] });
  await page.goto("/logins");
  await button(page, "More for mail_work").click();
  await page.getByRole("menuitem", { name: "Change permissions" }).click();
  await field(page, "Permissions").fill("");
  await page.getByRole("dialog").getByRole("button", { name: "Sign in" }).click();
  await leads(page);
  expect(sent()).toEqual([[again, { scopes: "" }]]);
});

test("a sign-in that can't start again says why, beside its login", async ({ page }) => {
  const why = "This server's sign-in doesn't answer. Try again in a moment.";
  await start(page, {
    logins: [signsIn({ problem: "sign_in" }), signsIn({ id: 50, name: "fine", problem: null })],
    refuse: { "POST /api/logins/{id}/sign-in": [422, why] },
  });
  await page.goto("/logins");
  await button(page, "Sign in again").click();
  await expect(row(page, "mail_work").getByRole("alert")).toHaveText(why);
  await expect(row(page, "fine").getByRole("alert")).toHaveCount(0);
});

for (const width of [1280, 390]) {
  test(`long names fit beside your own client ID, ${width} pixels wide`, async ({ page }) => {
    await page.setViewportSize({ width, height: 800 });
    const reusable = Array.from({ length: 12 }, (_, i) => ({ login: i, name: `${i}`.padEnd(16, "w") }));
    const callback = `https://${"dashboard.".repeat(12)}example/signed-in`;
    await start(page, { logins: LOGINS, found: { needs: "own_client", reusable, callback } });
    await page.goto("/new-login");
    await check(page);
    await nothingSticksOut(page);
    await radio(page, "Enter another").check();
    await expect(page.getByText(callback)).toBeVisible();
    await nothingSticksOut(page);
  });
}
