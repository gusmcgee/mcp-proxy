import { AxeBuilder } from "@axe-core/playwright";
import { expect, type Page, test } from "@playwright/test";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { build, preview, type PreviewServer } from "vite";

let folder: string;
let server: PreviewServer;

test.beforeAll(async ({ request }) => {
  folder = await mkdtemp(join(tmpdir(), "parts-"));
  const policyOfTheApp = (await request.get("/")).headers()["content-security-policy"]!;
  await build({
    logLevel: "error",
    build: { outDir: folder, emptyOutDir: true, rolldownOptions: { input: "tests/parts/index.html" } },
  });
  server = await preview({
    build: { outDir: folder },
    preview: { port: 0, headers: { "content-security-policy": policyOfTheApp } },
  });
});

test.afterAll(async () => {
  await server.close();
  await rm(folder, { recursive: true });
});

async function open(page: Page) {
  const backend = { asked: [] as string[], refuse: "", wait: Promise.resolve() };
  const complaints: string[] = [];
  page.on("console", (message) => complaints.push(message.text()));
  await page.route("**/ask/**", async (route) => {
    backend.asked.push(decodeURIComponent(new URL(route.request().url()).pathname.slice(5)));
    await backend.wait;
    await route.fulfill(backend.refuse ? { status: 500, body: backend.refuse } : { status: 204 });
  });
  await page.goto(`${server.resolvedUrls!.local[0]}tests/parts/index.html`);
  await expect(page.getByRole("heading", { name: "Parts" })).toBeVisible();
  expect(complaints).toEqual([]);
  return backend;
}

function holdAnswers(backend: { wait: Promise<void> }) {
  let release = () => {};
  backend.wait = new Promise((resolve) => (release = resolve));
  return release;
}

const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
const more = (page: Page) => button(page, "More for mail_home");
const item = (page: Page, name: string) => page.getByRole("menuitem", { name, exact: true });
const tool = (page: Page, name: string) => page.getByRole("switch", { name, exact: true });

test.afterEach(async ({ page }) => {
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
});

test("a click on a checkbox's name ticks it, and so does Space", async ({ page }) => {
  await open(page);
  const box = page.getByRole("checkbox", { name: "mail_work", exact: true });
  await page.getByText("mail_work", { exact: true }).click();
  await expect(box).toBeChecked();
  await box.press("Space");
  await expect(box).not.toBeChecked();
});

test("a switch shows the new state only once the backend has it", async ({ page }) => {
  const backend = await open(page);
  const release = holdAnswers(backend);
  const read = tool(page, "read_message for mail_home");
  await expect(read).not.toBeChecked();
  await read.press("Space");
  await expect(read).toBeDisabled();
  await expect(read).not.toBeChecked();
  await read.press("Space");
  await read.click({ force: true });
  release();
  await expect(read).toBeChecked();
  await expect(read).toBeEnabled();
  await expect(read).toBeFocused();
  expect(backend.asked).toEqual(["mail_home read_message"]);

  await read.click();
  await expect(read).not.toBeChecked();
});

test("a switch that couldn't be changed says so under its row, and stays as it was", async ({ page }) => {
  const backend = await open(page);
  backend.refuse = "The proxy doesn't answer. Try again in a moment.";
  const search = tool(page, "search_messages for mail_home");
  await search.click();
  const row = page.getByRole("listitem").filter({ has: search });
  await expect(row.getByRole("alert")).toHaveText(`search_messages for mail_home didn't change. ${backend.refuse}`);
  await expect(search).toBeChecked();
  const name = (await row.getByText("search_messages", { exact: true }).boundingBox())!;
  const reason = (await row.getByRole("alert").boundingBox())!;
  expect(reason.y).toBeGreaterThanOrEqual(name.y + name.height);

  backend.refuse = "";
  await search.click();
  await expect(search).not.toBeChecked();
  await expect(page.getByRole("alert")).toHaveCount(0);
});

test("a menu works by keyboard", async ({ page }) => {
  await open(page);
  await expect(page.getByRole("menu")).toHaveCount(0);
  await more(page).press("Enter");
  await expect(page.getByRole("menu", { name: "More for mail_home" })).toBeVisible();
  await expect(item(page, "Turn on Read")).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(item(page, "Rename")).toBeFocused();
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("ArrowUp");
  await expect(item(page, "Delete")).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(item(page, "Turn on Read")).toBeFocused();
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);

  await page.keyboard.press("Escape");
  await expect(page.getByRole("menu")).toHaveCount(0);
  await expect(more(page)).toBeFocused();

  await page.keyboard.press("Enter");
  await expect(item(page, "Turn on Read")).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.getByText("Last done: Turn on Read")).toBeVisible();
  await expect(page.getByRole("menu")).toHaveCount(0);
  await expect(more(page)).toBeFocused();
});

test("a menu has the focus at the very moment it opens", async ({ page }) => {
  await open(page);
  const focused = await more(page).evaluate((opener: HTMLElement) => {
    opener.click();
    return document.activeElement?.textContent;
  });
  expect(focused).toBe("Turn on Read");
});

test("Tab leaves a menu and closes it", async ({ page }) => {
  await open(page);
  await more(page).press("Enter");
  await expect(item(page, "Turn on Read")).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(page.getByRole("menu")).toHaveCount(0);
  await expect(tool(page, "search_messages for mail_home")).toBeFocused();
});

test("a menu opens beside its button and closes with a click elsewhere", async ({ page }) => {
  await open(page);
  await more(page).click();
  const from = (await more(page).boundingBox())!;
  const menu = (await page.getByRole("menu").boundingBox())!;
  expect(menu.y).toBeGreaterThanOrEqual(from.y + from.height);
  expect(menu.y).toBeLessThan(from.y + from.height + 10);
  expect(Math.abs(menu.x + menu.width - from.x - from.width)).toBeLessThan(2);
  await page.getByRole("heading", { name: "Parts" }).click();
  await expect(page.getByRole("menu")).toHaveCount(0);
});

test("a menu near the bottom of the window opens upwards", async ({ page }) => {
  await open(page);
  await page.setViewportSize({ width: 800, height: 400 });
  const { y, height } = (await more(page).boundingBox())!;
  await page.evaluate((gap) => (document.querySelector("main")!.style.marginTop = `${gap}px`), 390 - y - height);
  await more(page).click();
  await expect(item(page, "Turn on Read")).toBeInViewport({ ratio: 1 });
  await expect(item(page, "Delete")).toBeInViewport({ ratio: 1 });
});

test("a dialog that only asks starts on Cancel, and Escape goes back to where you were", async ({ page }) => {
  const backend = await open(page);
  await more(page).press("Enter");
  await item(page, "Delete").press("Enter");
  const dialog = page.getByRole("dialog", { name: "Delete mail_home?" });
  await expect(dialog).toContainText("general and work");
  await expect(dialog.getByRole("button", { name: "Cancel" })).toBeFocused();
  await expect(page.locator("dialog:modal")).toHaveCount(1);
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  await expect(more(page)).toBeFocused();

  await more(page).press("Enter");
  await item(page, "Delete").press("Enter");
  await page.keyboard.press("Enter");
  await expect(dialog).toHaveCount(0);
  expect(backend.asked).toEqual([]);
});

test("a dialog that was left while it was busy doesn't close the next one", async ({ page }) => {
  const backend = await open(page);
  const release = holdAnswers(backend);
  await more(page).click();
  await item(page, "Delete").click();
  await page.getByRole("dialog").getByRole("button", { name: "Delete", exact: true }).click();
  await page.keyboard.press("Escape");
  await more(page).click();
  await item(page, "Rename").click();
  const answered = page.waitForResponse("**/ask/delete");
  release();
  await answered;
  await page.waitForFunction(() => new Promise(requestAnimationFrame));
  await expect(page.getByRole("dialog", { name: "Rename mail_home" })).toBeVisible();
});

test("a dialog with a field starts there, and Enter sends it", async ({ page }) => {
  const backend = await open(page);
  await more(page).click();
  await item(page, "Rename").click();
  const dialog = page.getByRole("dialog", { name: "Rename mail_home" });
  await expect(dialog.getByLabel("New name")).toBeFocused();
  await page.keyboard.type("mail_private");
  await page.keyboard.press("Enter");
  await expect(dialog).toHaveCount(0);
  expect(backend.asked).toEqual(["rename"]);
});

test("a dialog stays open until the backend is done, and says why it refused", async ({ page }) => {
  const backend = await open(page);
  await more(page).click();
  await item(page, "Delete").click();
  const dialog = page.getByRole("dialog", { name: "Delete mail_home?" });
  const press = dialog.getByRole("button", { name: "Delete", exact: true });
  const release = holdAnswers(backend);
  backend.refuse = "An app is using it.";
  await press.click();
  await expect(press).toBeDisabled();
  await press.click({ force: true });
  release();
  await expect(dialog.getByRole("alert")).toHaveText("An app is using it.");
  expect(backend.asked).toEqual(["delete"]);
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);

  await page.keyboard.press("Escape");
  await more(page).click();
  await item(page, "Delete").click();
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole("alert")).toHaveCount(0);
  backend.refuse = "";
  await press.click();
  await expect(dialog).toHaveCount(0);
});

test("a dialog makes way for the sign-in, and is back with what was typed", async ({ page }) => {
  const backend = await open(page);
  await more(page).click();
  await item(page, "Rename").click();
  const dialog = page.getByRole("dialog", { name: "Rename mail_home" });
  await dialog.getByLabel("New name").fill("too late");
  backend.refuse = "Sign in first.";
  await page.keyboard.press("Enter");
  await expect(dialog).toBeHidden();
  await button(page, "Sign in").click();
  await expect(dialog.getByLabel("New name")).toHaveValue("too late");
  await expect(page.locator("dialog:modal")).toHaveCount(1);
});

test.describe("on a phone", () => {
  test.use({ hasTouch: true, isMobile: true, viewport: { width: 390, height: 844 } });

  test("everything you press is big enough for a finger", async ({ page }) => {
    await open(page);
    for (const name of ["Save", "Sign in again", "More for mail_home"]) {
      const { width, height } = (await button(page, name).boundingBox())!;
      expect(Math.min(width, height), name).toBeGreaterThanOrEqual(36);
    }
    const { width, height } = (await tool(page, "read_message for mail_home").boundingBox())!;
    expect(Math.min(width, height), "switch").toBeGreaterThanOrEqual(36);
    for (const box of await page.getByRole("textbox").all()) await expect(box).toHaveCSS("font-size", "16px");
    await more(page).tap();
    expect((await item(page, "Rename").boundingBox())!.height).toBeGreaterThanOrEqual(36);
  });
});
