import { AxeBuilder } from "@axe-core/playwright";
import { expect, type Page, type Route, test } from "@playwright/test";
import { fake, SECRET } from "./fake";

const APPROVE = "/approve?x=1";

const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
const field = (page: Page, name: string) => page.getByLabel(name, { exact: true });

test.afterEach(async ({ page }) => {
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
});

test("the first visit sets the password, and a double click sends the code only once", async ({ page }) => {
  const backend = await fake(page, { state: "first_visit" });
  await page.goto("/");
  await field(page, "One-time code").fill(" abc123 ");
  await field(page, "New password").fill("made up password");
  await expect(button(page, "Sign out")).toHaveCount(0);
  await expect(page.locator("main")).toContainText("docker compose logs backend");

  await button(page, "Set password").dblclick();
  await expect(button(page, "Sign out")).toBeVisible();
  await expect(field(page, "One-time code")).toHaveCount(0);
  expect(backend.requests.filter(({ request }) => request.startsWith("POST"))).toEqual([
    { request: "POST /api/password", query: "", body: { code: "abc123", password: "made up password" } },
  ]);
});

for (const { request, state, status, sentence, fields, name } of [
  {
    request: "POST /api/password",
    state: "first_visit",
    status: 403,
    sentence: "Use the newest one.",
    fields: ["One-time code", "New password"],
    name: "Set password",
  },
  {
    request: "POST /api/password",
    state: "first_visit",
    status: 422,
    sentence: "Use at least 8 characters.",
    fields: ["One-time code", "New password"],
    name: "Set password",
  },
  {
    request: "POST /api/session",
    state: "signed_out",
    status: 403,
    sentence: "That's not the password.",
    fields: ["Password"],
    name: "Sign in",
  },
  {
    request: "POST /api/session",
    state: "signed_out",
    status: 429,
    sentence: "Too many tries. Wait a minute.",
    fields: ["Password"],
    name: "Sign in",
  },
] as const) {
  test(`${name} says why it was refused with ${status}, and can be tried again`, async ({ page }) => {
    const backend = await fake(page, { state, refuse: { [request]: [status, sentence] } });
    await page.goto("/");
    for (const label of fields) await field(page, label).fill(`made up ${label}`);
    await button(page, name).click();

    await expect(page.getByRole("alert")).toHaveText(sentence);
    for (const label of fields) await expect(field(page, label)).toHaveValue(`made up ${label}`);
    expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);

    backend.refuse = {};
    await button(page, name).click();
    await expect(button(page, "Sign out")).toBeVisible();
    await expect(page.getByRole("alert")).toHaveCount(0);
  });
}

test("signing in shows the page that was asked for, at the same address", async ({ page, baseURL }) => {
  const backend = await fake(page, { state: "signed_out" });
  await page.goto(APPROVE);
  await field(page, "Password").fill("made up password");
  expect(page.url()).toBe(baseURL + APPROVE);
  expect(backend.requests.map(({ request }) => request)).toEqual(["GET /api/state"]);

  await page.keyboard.press("Enter");
  await expect(button(page, "Sign out")).toBeVisible();
  await expect(field(page, "Password")).toHaveCount(0);
  expect(page.url()).toBe(baseURL + APPROVE);
});

test("every other address asks for the password too", async ({ page }) => {
  await fake(page, { state: "signed_out" });
  await page.goto("/no/such/page");
  await expect(field(page, "Password")).toBeFocused();
  await expect(page.getByText("There's no page here")).toBeHidden();
});

test("the password is sent once, however often you press", async ({ page }) => {
  const backend = await fake(page, { state: "signed_out" });
  let answer = () => {};
  const waiting = new Promise<void>((resolve) => (answer = resolve));
  await page.route("/api/session", async (route) => {
    await waiting;
    await route.fallback();
  });
  await page.goto("/");
  await field(page, "Password").fill("made up password");
  await page.keyboard.press("Enter");
  await expect(button(page, "Sign in")).toBeDisabled();
  await page.keyboard.press("Enter");
  await button(page, "Sign in").click({ force: true });
  answer();
  await expect(button(page, "Sign out")).toBeVisible();
  expect(backend.requests.filter(({ request }) => request === "POST /api/session")).toHaveLength(1);
});

test("when the session has ended, the page waits behind the sign-in", async ({ page }) => {
  const backend = await fake(page, {});
  await page.goto("/no/such/page");
  const link = page.getByRole("link", { name: "Go to the start page" });
  await link.evaluate((element) => element.setAttribute("title", "still the same"));

  backend.state = "signed_out";
  backend.refuse = { "DELETE /api/session": [401, "Sign in first."] };
  await button(page, "Sign out").click();
  await expect(field(page, "Password")).toBeFocused();
  await expect(link).toBeHidden();
  await expect(page.getByRole("alert")).toHaveCount(0);

  await field(page, "Password").fill("made up password");
  await button(page, "Sign in").click();
  await expect(link).toHaveAttribute("title", "still the same");
  await expect(link).toBeVisible();
});

test("when the password was reset while the page was open, it asks for the new code", async ({ page }) => {
  const backend = await fake(page, { refuse: { "DELETE /api/session": [401, "Sign in first."] } });
  await page.goto("/");
  await expect(button(page, "Sign out")).toBeVisible();
  backend.state = "first_visit";
  await button(page, "Sign out").click();
  await expect(field(page, "One-time code")).toBeFocused();
});

test("signing out leaves nothing of the page behind", async ({ page }) => {
  const backend = await fake(page, {});
  await page.goto("/no/such/page");
  await expect(page.getByText("There's no page here")).toBeVisible();
  await button(page, "Sign out").click();
  await expect(field(page, "Password")).toBeVisible();
  await expect(page.getByText("There's no page here")).toHaveCount(0);
  expect(backend.state).toBe("signed_out");
  expect(await page.evaluate(() => localStorage.length)).toBe(0);
});

for (const { state, fields, name } of [
  { state: "first_visit", fields: ["One-time code", "New password"], name: "Set password" },
  { state: "signed_out", fields: ["Password"], name: "Sign in" },
] as const) {
  test(`after "${name}" you stay signed in, in new tabs too, and only one header says so`, async ({
    page,
    context,
    baseURL,
  }) => {
    await fake(page, { state });
    const sent: string[] = [];
    page.on("request", (request) => {
      const { authorization: _, ...others } = request.headers();
      sent.push(JSON.stringify([request.url(), others, request.postData()]));
    });
    await page.goto("/");
    for (const label of fields) await field(page, label).fill("made up password");
    await button(page, name).click();
    await expect(button(page, "Sign out")).toBeVisible();
    await page.reload();
    await expect(button(page, "Sign out")).toBeVisible();

    const { cookies, origins } = await context.storageState();
    expect(cookies).toEqual([]);
    expect(origins).toEqual([{ origin: baseURL, localStorage: [{ name: "session", value: SECRET }] }]);
    expect(page.url() + sent.join()).not.toContain(SECRET);
    expect(await page.content()).not.toContain(SECRET);
  });
}

test("a sign-out that fails says so", async ({ page }) => {
  await fake(page, { refuse: { "DELETE /api/session": [503, "Something went wrong."] } });
  await page.goto("/");
  await button(page, "Sign out").click();
  await expect(page.getByRole("alert")).toHaveText("Something went wrong.");
  await page.reload();
  await expect(button(page, "Sign out")).toBeVisible();
});

const SILENCE: [what: string, answer: (route: Route) => Promise<void>][] = [
  ["the web server finds no backend", (route) => route.fulfill({ status: 502 })],
  ["nothing answers", (route) => route.abort()],
  ["something else answers", (route) => route.fulfill({ body: "<p>Hello</p>" })],
];
for (const [what, answer] of SILENCE) {
  test(`when ${what} it says so, and works once the backend is there`, async ({ page }) => {
    await fake(page, { state: "signed_out" });
    let asked = 0;
    await page.route("/api/state", (route) => (asked++, answer(route)));
    await page.clock.install();
    await page.goto("/");
    await expect(page.getByRole("alert")).toHaveText("The proxy doesn't answer. Try again in a moment.");
    expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);

    await test.step("the page asks three more times by itself, and then no more", async () => {
      await expect(async () => {
        await page.clock.runFor(4000);
        expect(asked).toBe(4);
      }).toPass();
    });
    await page.unroute("/api/state");
    await button(page, "Try again").click();
    await expect(field(page, "Password")).toBeVisible();
    await expect(page.getByRole("alert")).toHaveCount(0);
  });
}

test.describe("on a phone", () => {
  test.use({ hasTouch: true, isMobile: true, viewport: { width: 390, height: 844 } });

  test("the text in a field is big enough that the page doesn't zoom in", async ({ page }) => {
    await fake(page, { state: "signed_out" });
    await page.goto("/");
    await expect(field(page, "Password")).toHaveCSS("font-size", "16px");
  });
});
