import { AxeBuilder } from "@axe-core/playwright";
import { expect, type Page, test } from "@playwright/test";
import type { Login } from "../src/home/logins";
import { fake } from "./fake";
import { nothingSticksOut } from "./layout";
import { inProfile, LOGINS, login, profile as made, PROFILES } from "./sample";

const SAMPLE = { logins: LOGINS, profiles: PROFILES };

const link = (page: Page, name: string) => page.getByRole("link", { name, exact: true });
const row = (page: Page, name: string) => page.getByRole("region", { name, exact: true });
const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
const field = (page: Page, name: string) => page.getByLabel(name, { exact: true });
const sent = (backend: { requests: { request: string; body: unknown }[] }) =>
  backend.requests.filter(({ request }) => !request.startsWith("GET")).map(({ request, body }) => [request, body]);
const pages = (page: Page) => page.getByRole("navigation", { name: "Pages" });

test.afterEach(async ({ page }) => {
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
});

test("the header leads to the profiles and the logins, and marks where you are", async ({ page }) => {
  await fake(page, SAMPLE);
  await page.goto("/");
  const current = pages(page).locator("[aria-current]");
  await expect(current).toHaveText(["Profiles"]);
  await pages(page).getByRole("link", { name: "Logins" }).click();
  await expect(page.getByRole("heading", { name: "Logins" })).toBeVisible();
  await expect(current).toHaveText([/^Logins/]);
  await pages(page).getByRole("link", { name: "Profiles" }).click();
  await expect(page.getByRole("region", { name: "general" })).toBeVisible();
  await link(page, "work has a problem").click();
  await expect(page.getByRole("region", { name: "work" })).toBeVisible();
  await expect(current).toHaveText(["Profiles"]);
});

test("every login shows its server, account, problem and profiles, each column in one line", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 790 });
  await fake(page, { ...SAMPLE, profiles: [...PROFILES, made("trip", [inProfile("calendar_work")])] });
  await page.goto("/logins");
  await expect(row(page, "mail_home")).toHaveText(
    /^\s*mail_home\s*mail\.example\s*sam@home\.example\s*Family and bills\s*general\s*Change note/,
  );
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
    ["Profiles", "mail_home", "general"],
    ["Profiles", "mail_work", "general"],
  ] as const) {
    expect(Math.abs((await left(row(page, name), text)) - (await head(column))), column).toBeLessThan(1);
  }
});

const AN_OLD_LIST = "2027-01-01T12:03:00";
const YESTERDAY = "2026-12-31T12:03:00";
const ENDS_BY_ITSELF = "The login works again when its server does.";

for (const [what, broken, word, why] of [
  ["a refused key", { problem: "sign_in" }, "Needs sign-in", "The server refused its key."],
  ["refused access", { problem: "sign_in", kind: "sign_in" }, "Needs sign-in", "The server refused its access."],
  [
    "a refused address",
    { problem: "sign_in", kind: "address" },
    "Needs sign-in",
    "The server refused its address, which may hold its key.",
  ],
  [
    "a server that isn't open anymore",
    { problem: "sign_in", kind: "open" },
    "Needs sign-in",
    "The server needs a sign-in now.",
  ],
  [
    "a refused client ID",
    { problem: "client_id", kind: "sign_in" },
    "Client ID rejected",
    "The server refused its client ID or secret.",
  ],
  ["silence", { problem: "no_answer" }, "Can't reach", `Its server doesn't answer. ${ENDS_BY_ITSELF}`],
  [
    "an error of the server",
    { problem: "no_answer", reason: "server_error" },
    "Can't reach",
    `Its server answers with an error. ${ENDS_BY_ITSELF}`,
  ],
  [
    "nothing on localhost",
    { problem: "no_answer", reason: "nothing_on_localhost", server: "http://localhost:3000" },
    "Can't reach",
    "Nothing answers at localhost:3000. Check that the server is running, and that it listens on 127.0.0.1 and not only on [::1].",
  ],
  [
    "the proxy's own part for localhost that isn't running",
    { problem: "no_answer", reason: "forwarder_gone", server: "http://localhost:3000" },
    "Can't reach",
    "The proxy's part for localhost isn't running. docker compose ps --all shows it.",
  ],
  [
    "a silent sign-in server",
    { problem: "no_answer", reason: "sign_in_silent" },
    "Can't reach",
    "The server that gives out its access doesn't answer. The login works again when it does.",
  ],
  [
    "a refusal only of the list",
    { problem: "sign_in", reason: "refused_list", kind: "sign_in" },
    "Needs sign-in",
    "The server refused its access.",
  ],
  [
    "a bad certificate",
    { problem: "no_answer", reason: "invalid_certificate" },
    "Can't reach",
    "The certificate of its server isn't valid, so nothing is sent to it.",
  ],
  [
    "an address that no server should have",
    { problem: "no_answer", reason: "bad_address" },
    "Can't reach",
    "Its address can't be used here. Add the server again by another address, such as its localhost one.",
  ],
  [
    "answers that can't be used",
    { problem: "unusable", reason: "bad_answers" },
    "Doesn't work",
    "Its server gives answers that can't be used. Check that it works.",
  ],
  [
    "an address that leads to another one",
    { problem: "unusable", reason: "leads_elsewhere" },
    "Doesn't work",
    "Its address only leads to another one. Add that one instead.",
  ],
  [
    "a first list that's too long",
    { problem: "unusable", reason: "list_too_long", tools_from: null },
    "Doesn't work",
    "Its server's list of tools is too long.",
  ],
  [
    "a first list that needs more access",
    { problem: "unusable", reason: "list_needs_access", tools_from: null },
    "Doesn't work",
    "Its server's list of tools needs more access than this login has.",
  ],
  [
    "a new list that's too long",
    { problem: "old_list", reason: "list_too_long", tools_from: AN_OLD_LIST },
    "Old tool list",
    "Its server's list of tools is too long, so its tools are from 12:03 PM.",
  ],
  [
    "a new list that needs more access",
    { problem: "old_list", reason: "list_needs_access", tools_from: YESTERDAY },
    "Old tool list",
    "Its server's list of tools needs more access than this login has, so its tools are from Dec 31, 2026.",
  ],
] as const satisfies [string, Partial<Login>, string, string][]) {
  test(`${what} is explained below the login, here and on its profile's page`, async ({ page }) => {
    await page.clock.setFixedTime("2027-01-01T20:00:00");
    await fake(page, {
      logins: [{ ...login("mail_home"), ...broken }],
      profiles: [made("general", [inProfile("mail_home")])],
    });
    const text = async (name: string) => (await row(page, name).innerText()).replaceAll(/\s+/g, " ");
    await page.goto("/logins");
    await expect.poll(() => text("mail_home")).toContain(`${word} ${why}`);
    await link(page, "general").click();
    await expect.poll(() => text("general")).toContain(`${word} ${why}`);
  });
}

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
  await expect(row(page, "mail_home")).toContainText("No profiles");
  await expect(row(page, "mail_work")).not.toContainText("No profiles");
  await row(page, "mail_work").getByRole("link", { name: "work" }).click();
  await expect(page).toHaveURL("/profiles/id-of-work");
  await expect(page.getByRole("region", { name: "work" })).toContainText("calendar_work");
});

test("accounts and notes that no login has take no column", async ({ page }) => {
  await fake(page, { logins: [{ ...login("mail_home"), account: null, problem: null, note: "" }] });
  await page.goto("/logins");
  await expect(row(page, "mail_home")).toContainText("mail.example");
  const main = page.getByRole("main");
  await expect(main.getByText("Server", { exact: true })).toBeVisible();
  for (const column of ["Account", "Note to apps"])
    await expect(main.getByText(column, { exact: true })).toHaveCount(0);
});

test("without any login, it says so", async ({ page }) => {
  await fake(page, { profiles: [made("general")] });
  await page.goto("/logins");
  await expect(page.getByRole("main")).toContainText("No logins yet");
  await expect(page.getByText("Server", { exact: true })).toHaveCount(0);
});

async function pick(page: Page, name: string, what: string) {
  await button(page, `More for ${name}`).click();
  await page.getByRole("menuitem", { name: what, exact: true }).click();
  return page.getByRole("dialog");
}

test("a note is shown, and can be changed and taken away", async ({ page }) => {
  const backend = await fake(page, SAMPLE);
  await page.goto("/logins");
  await expect(row(page, "mail_home")).toContainText("Family and bills");
  const dialog = await pick(page, "mail_home", "Change note");
  await expect(dialog).toHaveAccessibleName("Change the note of mail_home");
  await expect(field(page, "Note to apps")).toBeFocused();
  await expect(field(page, "Note to apps")).toHaveValue("Family and bills");
  await expect(field(page, "Note to apps")).toHaveAccessibleDescription(/Apps read it when they start/);
  await field(page, "Note to apps").fill("Never send from here");
  await button(page, "Change note").click();
  await expect(dialog).toBeHidden();
  await expect(row(page, "mail_home")).toContainText("Never send from here");

  await pick(page, "mail_home", "Change note");
  await field(page, "Note to apps").fill("");
  await page.keyboard.press("Enter");
  await expect(dialog).toBeHidden();
  await expect(row(page, "mail_home")).not.toContainText("Never send from here");
  const request = `PATCH /api/logins/${login("mail_home").id}`;
  expect(sent(backend)).toEqual([
    [request, { note: "Never send from here" }],
    [request, { note: "" }],
  ]);
});

test("a note that was typed but not saved is gone the next time", async ({ page }) => {
  await fake(page, SAMPLE);
  await page.goto("/logins");
  await pick(page, "mail_home", "Change note");
  await field(page, "Note to apps").fill("Never mind");
  await page.keyboard.press("Escape");
  await pick(page, "mail_home", "Change note");
  await expect(field(page, "Note to apps")).toHaveValue("Family and bills");
});

test("a new key is sent once, and nothing of it stays on the page", async ({ page }) => {
  const backend = await fake(page, SAMPLE);
  await page.goto("/logins");
  const dialog = await pick(page, "mail_home", "Change key");
  await expect(dialog).toHaveAccessibleName("Change the key of mail_home");
  await expect(field(page, "New key")).toBeFocused();
  await expect(field(page, "New key")).toHaveAttribute("type", "password");
  await expect(field(page, "New key"), "or browsers fill in the dashboard's password").toHaveAttribute(
    "autocomplete",
    "new-password",
  );
  await dialog.getByRole("button", { name: "Change key" }).click();
  expect(sent(backend), "an empty key is no key").toEqual([]);
  await field(page, "New key").fill("made-up-key");
  await dialog.getByRole("button", { name: "Change key" }).dblclick();
  await expect(dialog).toBeHidden();
  expect(sent(backend)).toEqual([[`PATCH /api/logins/${login("mail_home").id}`, { key: "made-up-key" }]]);
  await pick(page, "mail_home", "Change key");
  await expect(field(page, "New key")).toHaveValue("");
});

test("a key that was refused says why, and can be corrected", async ({ page }) => {
  const sentence = "The server refused this key.";
  const backend = await fake(page, { ...SAMPLE, refuse: { "PATCH /api/logins/{id}": [422, sentence] } });
  await page.goto("/logins");
  const dialog = await pick(page, "mail_home", "Change key");
  await field(page, "New key").fill("made-up-key-wrong");
  await page.keyboard.press("Enter");
  await expect(dialog.getByRole("alert")).toHaveText(sentence);
  await expect(field(page, "New key")).toHaveValue("made-up-key-wrong");
  backend.refuse = {};
  await page.keyboard.press("Enter");
  await expect(dialog).toBeHidden();
});

for (const { kind, can, title, asks, hidden, typed, sends } of [
  {
    kind: "key",
    can: "Change key",
    title: "Change the key of mail_work",
    asks: "New key",
    hidden: 1,
    typed: "made-up-key",
    sends: { key: "made-up-key" },
  },
  {
    kind: "address",
    can: "Change address",
    title: "Change the address of mail_work",
    asks: "New address",
    hidden: 0,
    typed: "https://mail.example/mcp?key=made-up-key",
    sends: { url: "https://mail.example/mcp?key=made-up-key" },
  },
  {
    kind: "open",
    can: "Add key",
    title: "Add a key to mail_work",
    asks: "Key",
    hidden: 1,
    typed: "made-up-key",
    sends: { key: "made-up-key" },
  },
] as const) {
  test(`a login of the kind "${kind}" that needs sign-in has the button "${can}"`, async ({ page }) => {
    const needsSignIn = { ...login("mail_work"), kind, problem: "sign_in" as const };
    const backend = await fake(page, { ...SAMPLE, logins: [needsSignIn, login("mail_home"), login("desktop")] });
    await page.goto("/logins");
    for (const name of ["mail_home", "desktop"]) await expect(row(page, name).getByRole("button")).toHaveCount(1);
    await button(page, can).click();
    const dialog = page.getByRole("dialog");
    await expect(dialog).toHaveAccessibleName(title);
    await expect(field(page, asks)).toBeFocused();
    await expect(dialog.locator("[type=password]")).toHaveCount(hidden);
    await field(page, asks).fill(typed);
    await dialog.getByRole("button", { name: can }).click();
    await expect(dialog).toBeHidden();
    expect(sent(backend)).toEqual([[`PATCH /api/logins/${needsSignIn.id}`, sends]]);
  });
}

test("a key for a login that had none can go in another header, and a changed key keeps its header", async ({
  page,
}) => {
  const open = { ...login("mail_work"), kind: "open" as const, problem: "sign_in" as const };
  const backend = await fake(page, { logins: [open] });
  await page.goto("/logins");
  await button(page, "Add key").click();
  await field(page, "Key").fill("made-up-key");
  await expect(field(page, "Header")).toHaveAccessibleDescription(/Authorization/);
  await field(page, "Header").fill("X-API-Key");
  await page.keyboard.press("Enter");
  await expect(page.getByRole("dialog")).toBeHidden();
  expect(sent(backend)).toEqual([[`PATCH /api/logins/${open.id}`, { key: "made-up-key", key_header: "X-API-Key" }]]);
  await pick(page, "mail_work", "Change key");
  await expect(field(page, "New key")).toHaveValue("");
  await expect(field(page, "Header")).toHaveCount(0);
});

for (const [kind, can] of [
  ["key", "Change key"],
  ["sign_in", "Sign in again"],
] as const) {
  test(`a login of the kind "${kind}" that may not see its tools has the button "${can}"`, async ({ page }) => {
    const old = { ...login("mail_work"), kind, problem: "old_list" as const, reason: "list_needs_access" as const };
    await fake(page, { logins: [old] });
    await page.goto("/logins");
    await expect(button(page, can)).toBeVisible();
  });
}

for (const { kind, offers } of [
  { kind: "key" as const, offers: ["Change note", "Change key", "Delete"] },
  {
    kind: "address" as const,
    offers: ["Change note", "Sign in", "Sign in with a client ID", "Change address", "Delete"],
  },
  { kind: "open" as const, offers: ["Change note", "Sign in", "Sign in with a client ID", "Add key", "Delete"] },
  {
    kind: "sign_in" as const,
    offers: ["Change note", "Sign in again", "Change client ID", "Change permissions", "Delete"],
  },
]) {
  test(`the menu of a login of the kind "${kind}" has ${offers.join(", ")}`, async ({ page }) => {
    await fake(page, { logins: [{ ...login("mail_home"), kind }] });
    await page.goto("/logins");
    await button(page, "More for mail_home").click();
    await expect(page.getByRole("menuitem")).toHaveText(offers);
  });
}

test("deleting a login asks first, and names the profiles it leaves", async ({ page }) => {
  const backend = await fake(page, { ...SAMPLE, profiles: [...PROFILES, made("trip", [inProfile("calendar_work")])] });
  await page.goto("/logins");
  const dialog = await pick(page, "calendar_work", "Delete");
  await expect(dialog).toHaveAccessibleName("Delete calendar_work?");
  await expect(dialog).toContainText("It leaves the profiles general, work and trip. Its key is deleted too.");
  await expect(button(page, "Cancel")).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(dialog).toBeHidden();
  await expect(row(page, "calendar_work")).toBeVisible();
  expect(sent(backend)).toEqual([]);

  await pick(page, "calendar_work", "Delete");
  await button(page, "Delete login").dblclick();
  await expect(row(page, "calendar_work")).toHaveCount(0);
  await expect(row(page, "calendar_home")).toBeVisible();
  expect(sent(backend)).toEqual([[`DELETE /api/logins/${login("calendar_work").id}`, null]]);
  expect(backend.profiles.flatMap(({ logins }) => logins.map((one) => one.login))).not.toContain(
    login("calendar_work").id,
  );
  await expect(row(page, "calendar_home").getByRole("link")).toHaveText(["general"]);
});

for (const { name, profiles, says } of [
  { name: "mail_club", profiles: [], says: "No profile has it. Its key is deleted too." },
  { name: "mail_club", profiles: PROFILES, says: "It leaves the profile general. Its key is deleted too." },
  { name: "desktop", profiles: PROFILES, says: "It leaves the profile general." },
  { name: "desktop", profiles: [], says: "No profile has it." },
]) {
  test(`before ${name} is deleted from ${profiles.length} profiles, it says what goes`, async ({ page }) => {
    await fake(page, { logins: LOGINS, profiles });
    await page.goto("/logins");
    await expect((await pick(page, name, "Delete")).getByRole("paragraph")).toHaveText(says);
  });
}

test("a login that couldn't be deleted is still there, and the dialog says why", async ({ page }) => {
  await fake(page, { ...SAMPLE, refuse: { "DELETE /api/logins/{id}": [503, "That didn't work."] } });
  await page.goto("/logins");
  const dialog = await pick(page, "mail_home", "Delete");
  await button(page, "Delete login").click();
  await expect(dialog.getByRole("alert")).toHaveText("That didn't work.");
  await page.keyboard.press("Escape");
  await expect(row(page, "mail_home")).toBeVisible();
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

test("in a narrow window, a login takes two lines, and one each for a note and a problem", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await fake(page, SAMPLE);
  await page.goto("/logins");
  const top = async (name: string, text: string) =>
    (await row(page, name).getByText(text, { exact: true }).filter({ visible: true }).boundingBox())!.y;
  const first = await top("mail_work", "mail_work");
  const second = await top("mail_work", "sam@work.example");
  expect(Math.abs((await top("mail_work", "general")) - second)).toBeLessThan(4);
  expect(second - first).toBeGreaterThan(14);
  expect(Math.abs((await top("mail_work", "mail.example")) - second)).toBeLessThan(4);
  const note = await top("mail_work", "Never send from here");
  expect(note).toBeGreaterThan(second + 14);
  expect(await top("mail_work", "Needs sign-in")).toBeGreaterThan(note + 14);
  await expect(row(page, "calendar_work").getByText("Not known")).toBeVisible();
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
      kind: "sign_in" as const,
      own_client: false,
      permissions: [],
      note: "note".repeat(50),
      problem: "sign_in" as const,
      reason: null,
      tools_from: null,
    }));
    const inside = logins.map(({ id }) => ({ login: id, tools_off: [] }));
    const profiles = Array.from({ length: 12 }, (_, i) => made(`${i}`.padEnd(60, "W"), inside));
    await fake(page, { logins, profiles });
    await page.goto("/logins");
    await expect(page.getByRole("region")).toHaveCount(30);
    await nothingSticksOut(page);
  });
}
