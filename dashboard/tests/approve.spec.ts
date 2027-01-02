import { AxeBuilder } from "@axe-core/playwright";
import { expect, type Page, test } from "@playwright/test";
import { fake } from "./fake";

const QUERY = "client_id=https%3A%2F%2Fapp.example%2Fid&state=12345678901234567890&scope=a+b%20c&n=1e3&n=%221%22&empty";
const ADDRESS_THAT_OPENS_A_PROGRAM = "some-app://callback";
const APP = "http://127.0.0.1:5555/callback?code=made-up&state=12345678901234567890";
const NO_BACKEND = { status: 502 };
const approval = {
  says: "Claude Code",
  name: "Claude Code 2",
  profile: "Garden",
  returns_to: "http://127.0.0.1:5555/callback",
  logins: [
    { name: "notes", account: "sam@notes.example", problem: "no_answer" as const },
    { name: "maps", account: null, problem: null },
  ],
  can_change: ["maps__rename", "notes__send"],
};

async function openAsAnApp(page: Page, start: Parameters<typeof fake>[1] = {}) {
  const backend = await fake(page, { approval, go: APP, ...start });
  await page.route(APP, (route) => route.fulfill({ contentType: "text/html", body: "Back at the app" }));
  await page.goto(`/approve?${QUERY}`);
  return {
    backend,
    answers: () => backend.requests.filter(({ request }) => request === "POST /api/approval").map(({ body }) => body),
  };
}

const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
const buttons = (page: Page) => page.getByRole("main").getByRole("button");

async function expectAccessible(page: Page) {
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
}

test("it shows what is asked for, and where the browser goes", async ({ page }) => {
  const complaints: string[] = [];
  page.on("console", (message) => complaints.push(message.text()));
  page.on("pageerror", (error) => complaints.push(error.message));
  const { backend } = await openAsAnApp(page);

  const main = page.getByRole("main");
  await expect(main.getByRole("heading", { name: "Claude Code" })).toBeVisible();
  await expect(main.getByLabel("Name", { exact: true })).toHaveValue("Claude Code 2");
  const logins = main.getByRole("definition").filter({ hasText: "notes" }).first().getByRole("listitem");
  await expect(logins).toHaveText([/^notes\s*sam@notes\.example\s*Can't reach$/, /^maps$/]);
  for (const text of ["Garden", "on this computer"]) await expect(main).toContainText(text);
  await expect(main.getByRole("definition").filter({ hasText: "__" }).getByRole("listitem")).toHaveText([
    "maps__rename",
    "notes__send",
  ]);
  await expect(main.getByRole("paragraph"), "nothing more than the design lists").toHaveText([
    /^The app chose this name itself/,
    /^Shown in the dashboard/,
  ]);
  await expect(buttons(page)).toHaveText(["Decline", "Approve"]);
  await expectAccessible(page);

  expect(
    backend.requests.filter(({ request }) => request === "GET /api/approval"),
    "letter by letter, as apps compare `state`",
  ).toMatchObject([{ query: `?${QUERY}` }]);
  expect(complaints).toEqual([]);
});

for (const width of [1280, 360]) {
  test(`a hostile name stays plain text and in its place, ${width} pixels wide`, async ({ page }) => {
    await page.setViewportSize({ width, height: 800 });
    const says = "<b>Dashboard</b>".padEnd(200, "x");
    const host = `${"long-".repeat(12)}a.`.repeat(3) + "example";
    await openAsAnApp(page, {
      approval: {
        says,
        name: "N".repeat(60),
        profile: "P".repeat(60),
        logins: [{ name: "s".repeat(16), account: `${"a".repeat(80)}@example.com`, problem: "client_id" }],
        can_change: [],
        returns_to: `https://${host}/`,
      },
    });

    await expect(page.getByRole("heading", { name: says })).toBeVisible();
    await expect(page.getByRole("main")).toContainText(host);
    const edges = await page
      .getByRole("main")
      .evaluate((main) => [...main.querySelectorAll("*")].map((element) => element.getBoundingClientRect().right));
    expect(Math.max(...edges)).toBeLessThanOrEqual(width);
    for (const name of ["Approve", "Decline"]) await expect(button(page, name)).toBeInViewport({ ratio: 1 });
    await expectAccessible(page);
  });
}

test("a name can't turn around the words next to it", async ({ page }) => {
  await openAsAnApp(page, { approval: { ...approval, says: "\u202Eevil" } });
  const [name, mark] = await page.getByRole("heading", { name: "evil" }).evaluate((heading) => {
    const texts = document.createTreeWalker(heading, NodeFilter.SHOW_TEXT);
    const at = new Map<string, number>();
    while (texts.nextNode()) {
      const range = document.createRange();
      range.selectNodeContents(texts.currentNode);
      at.set(texts.currentNode.textContent!, range.getBoundingClientRect().left);
    }
    return [at.get("\u202Eevil")!, at.get("?")!];
  });
  expect(mark, "the question mark is on the right of the name").toBeGreaterThan(name);
});

test("a name can't paint over the rest of the page", async ({ page }) => {
  const { backend } = await openAsAnApp(page, { approval: { ...approval, says: "Z" } });
  const rest = page.locator("dl");
  const clean = await rest.screenshot();
  const marksAboveAndBelow = "\u0301\u0323";
  backend.approval = { ...approval, says: `Z${marksAboveAndBelow.repeat(99)}` };
  await page.reload();
  expect((await rest.screenshot()).equals(clean)).toBe(true);
});

for (const [returns_to, shown] of [
  ["http://localhost:5555/callback", "An app on this computer (localhost:5555)"],
  ["http://127.8.9.1/", "An app on this computer (127.8.9.1)"],
  ["http://[::1]:5555/", "An app on this computer ([::1]:5555)"],
  ["http://127.1:5555/", "An app on this computer (127.0.0.1:5555)"],
  ["http://0x7f000001/", "An app on this computer (127.0.0.1)"],
  ["http://[0:0:0:0:0:0:0:1]/", "An app on this computer ([::1])"],
  ["https://localhost.example/callback", "localhost.example"],
  ["https://127.0.0.1.example:8443/callback", "127.0.0.1.example:8443"],
  ["https://localhost@app.example/", "app.example"],
  ["some-app://callback/done", "some-app://callback/done"],
] as const) {
  test(`${returns_to} shows as ${shown}`, async ({ page }) => {
    await openAsAnApp(page, { approval: { ...approval, returns_to } });
    await expect(page.getByRole("definition").last()).toHaveText(shown);
  });
}

test("tools that can change something are only mentioned if there are any", async ({ page }) => {
  const { backend } = await openAsAnApp(page);
  const terms = page.getByRole("term");
  await expect(terms).toHaveText(["Profile", "Logins", "Can change or delete", "Returns to"]);
  backend.approval = { ...approval, can_change: [] };
  await page.reload();
  await expect(terms).toHaveText(["Profile", "Logins", "Returns to"]);
});

test("many tools with long names fit on a phone", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 800 });
  const can_change = Array.from({ length: 30 }, (_, number) => `${number}__${"tool".repeat(4 * number)}`);
  await openAsAnApp(page, { approval: { ...approval, can_change } });
  await page.getByText("30 tools").click();
  const shown = page.getByRole("definition").getByText("__");
  await expect(shown).toHaveText(can_change);
  for (const box of await Promise.all((await shown.all()).map((tool) => tool.boundingBox()))) {
    expect(box!.x + box!.width).toBeLessThanOrEqual(360);
  }
  await expectAccessible(page);
});

test("more than ten tools are only counted until you open their list, so the buttons stay in sight", async ({
  page,
}) => {
  await page.setViewportSize({ width: 360, height: 800 });
  const can_change = Array.from({ length: 200 }, (_, number) => `notes__change_${number}`);
  const { backend } = await openAsAnApp(page, { approval: { ...approval, can_change } });
  const names = page.getByText("notes__change_");
  await expect(names.first()).toBeHidden();
  await expect(button(page, "Approve")).toBeInViewport({ ratio: 1 });
  await page.getByText("200 tools").click();
  await expect(names.last()).toBeVisible();

  backend.approval = { ...approval, can_change: can_change.slice(0, 10) };
  await page.reload();
  await expect(names.last()).toBeVisible();
});

test("an open page shows within ten seconds what the app would get now, and keeps what you did", async ({ page }) => {
  await page.clock.install();
  const can_change = Array.from({ length: 11 }, (_, number) => `notes__change_${number}`);
  const { backend } = await openAsAnApp(page, { approval: { ...approval, can_change } });
  const name = page.getByLabel("Name", { exact: true });
  await name.fill("Claude Code (laptop)");
  await page.getByText("11 tools").click();

  const added = { name: "mail", account: null, problem: null };
  backend.approval = { ...approval, logins: [...approval.logins, added], can_change: [...can_change, "mail__send"] };
  await page.clock.runFor(10_000);
  await expect(page.getByText("mail", { exact: true })).toBeVisible();
  await expect(page.getByText("mail__send")).toBeVisible();
  await expect(name).toHaveValue("Claude Code (laptop)");

  backend.approval = { ...approval, logins: [added], can_change: [] };
  backend.refuse = { "POST /api/approval": [409, "This profile already has an app with this name."] };
  await button(page, "Approve").click();
  await expect(page.getByRole("alert")).toHaveText("This profile already has an app with this name.");
  await expect(page.getByText("maps", { exact: true })).toHaveCount(0);

  backend.refuse = { "GET /api/approval": [422, "This profile is gone."] };
  await page.clock.runFor(10_000);
  await expect(page.getByRole("alert")).toHaveText("This profile is gone.");
  await expect(buttons(page)).toHaveCount(0);
});

test("a question that was still open when you approved doesn't make the page say that you can't", async ({ page }) => {
  await page.clock.install();
  const { backend } = await openAsAnApp(page, { go: ADDRESS_THAT_OPENS_A_PROGRAM });
  await expect(button(page, "Approve")).toBeEnabled();
  let answer = () => {};
  const held = new Promise<void>((resolve) => (answer = resolve));
  await page.route("/api/approval?*", async (route) => {
    await held;
    await route.fallback();
  });
  const asked = page.waitForRequest("/api/approval?*");
  await page.clock.runFor(10_000);
  await asked;
  await button(page, "Approve").click();
  await expect(page.getByRole("status")).toContainText("Approved");

  backend.refuse = { "GET /api/approval": [422, "This request was approved already."] };
  const answered = page.waitForResponse("/api/approval?*");
  answer();
  await answered;
  await page.clock.runFor(20_000);
  await expect(page.getByRole("status")).toContainText("Approved");
  await expect(page.getByRole("alert")).toHaveCount(0);
  expect(backend.requests.filter(({ request }) => request === "GET /api/approval")).toHaveLength(2);
});

test("a profile without servers says so", async ({ page }) => {
  await openAsAnApp(page, { approval: { ...approval, logins: [] } });
  await expect(page.getByRole("main")).toContainText("the app won't have any tools yet");
  await expect(button(page, "Approve")).toBeEnabled();
});

for (const [name, approve] of [
  ["Approve", true],
  ["Decline", false],
] as const) {
  test(`${name} is sent once, and the browser goes back to the app`, async ({ page }) => {
    const { answers } = await openAsAnApp(page);
    await button(page, name).dblclick();
    await page.waitForURL(APP);
    await expect(page.locator("body")).toHaveText("Back at the app");
    expect(answers()).toEqual([approve ? { query: QUERY, approve, name: "Claude Code 2" } : { query: QUERY, approve }]);
  });

  test(`after ${name} no button can be pressed again`, async ({ page }) => {
    const { backend, answers } = await openAsAnApp(page, { go: ADDRESS_THAT_OPENS_A_PROGRAM });
    let send = () => {};
    const held = new Promise<void>((resolve) => (send = resolve));
    await page.route("/api/approval", async (route) => {
      await held;
      await route.fallback();
    });

    await button(page, name).click();
    for (const either of ["Approve", "Decline"]) await expect(button(page, either)).toBeDisabled();
    send();
    await expect(page.getByRole("status")).toContainText(approve ? "Approved" : "Declined");
    await expect(buttons(page)).toHaveCount(0);

    await test.step("coming back to the page doesn't ask about the request again, which is used up", async () => {
      backend.approval = undefined;
      await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange", { bubbles: true })));
      await page.waitForTimeout(300);
      await expect(page.getByRole("alert")).toHaveCount(0);
    });
    expect(answers()).toHaveLength(1);
    await expectAccessible(page);
  });
}

test("the app gets the name that I give it", async ({ page }) => {
  const { answers } = await openAsAnApp(page);
  await expect(button(page, "Approve")).toBeEnabled();
  await page.getByLabel("Name", { exact: true }).fill("Claude Code (laptop)");
  await page.keyboard.press("Enter");
  await page.waitForURL(APP);
  expect(answers()).toEqual([{ query: QUERY, approve: true, name: "Claude Code (laptop)" }]);
});

test("a name that's taken can be changed", async ({ page }) => {
  const { backend, answers } = await openAsAnApp(page);
  backend.refuse = { "POST /api/approval": [409, "This profile already has an app with this name."] };
  await page.getByLabel("Name", { exact: true }).fill("Codex");
  await button(page, "Approve").click();
  await expect(page.getByRole("alert")).toHaveText("This profile already has an app with this name.");
  await expect(page.getByRole("main")).not.toContainText("Start again");
  await expect(page.getByLabel("Name", { exact: true })).toHaveValue("Codex");
  await expectAccessible(page);

  backend.refuse = {};
  await page.getByLabel("Name", { exact: true }).fill("Codex (desk)");
  await button(page, "Approve").click();
  await page.waitForURL(APP);
  expect(answers()).toMatchObject([{ name: "Codex" }, { name: "Codex (desk)" }]);
});

test("the second click of a double click on another page can't approve, because Approve waits for a moment", async ({
  page,
}) => {
  await page.addInitScript(() => {
    const seen = ((window as any).seen = {} as Record<string, number>);
    const look = () => {
      const approve = [...document.querySelectorAll("button")].find((button) => button.textContent === "Approve");
      if (approve) seen[approve.matches(":disabled, [aria-disabled=true]") ? "waits" : "works"] ??= performance.now();
      requestAnimationFrame(look);
    };
    look();
  });
  await openAsAnApp(page);
  await expect(button(page, "Approve")).toBeEnabled();
  const { waits, works } = await page.evaluate(() => (window as any).seen);
  expect(works - waits).toBeGreaterThan(900);
});

for (const [name, away, back] of [
  [
    "another window has the focus",
    () => {
      document.hasFocus = () => false;
      window.dispatchEvent(new Event("blur"));
    },
    () => {
      document.hasFocus = () => true;
      window.dispatchEvent(new Event("focus"));
    },
  ],
  [
    "another tab is shown",
    () => {
      Object.defineProperty(document, "visibilityState", { value: "hidden", configurable: true });
      document.dispatchEvent(new Event("visibilitychange", { bubbles: true }));
    },
    () => {
      Object.defineProperty(document, "visibilityState", { value: "visible", configurable: true });
      document.dispatchEvent(new Event("visibilitychange", { bubbles: true }));
    },
  ],
] as const) {
  test(`Approve doesn't work while ${name}, and for a moment after`, async ({ page }) => {
    const { answers } = await openAsAnApp(page);
    await expect(button(page, "Approve")).toBeEnabled();
    await page.evaluate(away);
    await expect(button(page, "Approve")).toBeDisabled();
    await page.waitForTimeout(1500);
    await expect(button(page, "Approve")).toBeDisabled();
    await page.getByLabel("Name", { exact: true }).press("Enter");
    expect(answers()).toEqual([]);

    const start = Date.now();
    await page.evaluate(back);
    await expect(button(page, "Approve")).toBeEnabled();
    expect(Date.now() - start).toBeGreaterThan(900);
    await button(page, "Approve").click();
    await page.waitForURL(APP);
  });
}

test("coming to the front starts the wait again, even if nothing said that the page was covered", async ({ page }) => {
  await openAsAnApp(page);
  await expect(button(page, "Approve")).toBeEnabled();
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await expect(button(page, "Approve")).toBeDisabled();
  await expect(button(page, "Approve")).toBeEnabled();
});

test("Decline doesn't wait", async ({ page }) => {
  await page.addInitScript(() => void (document.hasFocus = () => false));
  await openAsAnApp(page);
  await expect(button(page, "Approve")).toBeDisabled();
  await button(page, "Decline").click();
  await page.waitForURL(APP);
});

test("an invalid request says what's wrong and what to do", async ({ page }) => {
  await openAsAnApp(page, { refuse: { "GET /api/approval": [422, "This profile is gone."] } });
  await expect(page.getByRole("alert")).toContainText("This profile is gone.");
  await expect(page.getByRole("main")).toContainText("Start again in the app");
  await expect(buttons(page)).toHaveCount(0);
  await expectAccessible(page);
});

test("a request that became invalid can't be answered any more", async ({ page }) => {
  const { backend } = await openAsAnApp(page);
  backend.refuse = { "POST /api/approval": [422, "This profile is gone."] };
  await button(page, "Approve").click();
  await expect(page.getByRole("alert")).toContainText("This profile is gone.");
  await expect(page.getByRole("main")).toContainText("Start again in the app");
  await expect(buttons(page)).toHaveCount(0);
});

test("while the proxy doesn't answer, it says so, and then goes on by itself", async ({ page }) => {
  await fake(page, { approval });
  let up = false;
  await page.route("/api/approval?*", (route) => (up ? route.fallback() : route.fulfill(NO_BACKEND)));
  await page.goto(`/approve?${QUERY}`);
  await expect(page.getByRole("alert")).toContainText("The proxy doesn't answer");
  await expect(page.getByRole("main")).not.toContainText("Start again");
  up = true;
  await expect(button(page, "Approve")).toBeVisible();
  await expect(page.getByRole("alert")).toHaveCount(0);
});

test("an answer that didn't arrive can be sent again", async ({ page }) => {
  const { answers } = await openAsAnApp(page);
  await page.route("/api/approval", (route) => route.fulfill(NO_BACKEND), { times: 1 });
  await button(page, "Approve").click();
  await expect(page.getByRole("alert")).toContainText("The proxy doesn't answer");
  await expect(page.getByRole("main")).not.toContainText("Start again");
  expect(answers()).toEqual([]);
  await button(page, "Approve").click();
  await page.waitForURL(APP);
  expect(answers()).toHaveLength(1);
});

test("a session that has ended doesn't lose the request", async ({ page }) => {
  const { backend, answers } = await openAsAnApp(page);
  await expect(button(page, "Approve")).toBeVisible();
  backend.state = "signed_out";
  await button(page, "Approve").click();
  await page.getByLabel("Password", { exact: true }).fill("made up password");
  await button(page, "Sign in").click();

  await expect(page.getByRole("alert")).toHaveCount(0);
  await button(page, "Approve").click();
  await page.waitForURL(APP);
  expect(answers()).toEqual([
    { query: QUERY, approve: true, name: "Claude Code 2" },
    { query: QUERY, approve: true, name: "Claude Code 2" },
  ]);
});

test("opening it again asks for the same", async ({ page }) => {
  const { backend } = await openAsAnApp(page);
  await expect(button(page, "Approve")).toBeVisible();
  await page.reload();
  await expect(button(page, "Approve")).toBeVisible();
  const queries = backend.requests.filter(({ request }) => request === "GET /api/approval").map(({ query }) => query);
  expect(queries).toEqual([`?${QUERY}`, `?${QUERY}`]);
});
