import { createInterface } from "node:readline";
import { chromium, type Locator, type Page } from "playwright-core";

type Instruction = { do: string; name?: string; value?: string; or?: string; section?: string; item?: string };

const browser = await chromium.launch({ channel: "chromium" });
const page = await browser.newPage();
page.setDefaultTimeout(10_000);

const received: Promise<string>[] = [];
page.on("response", (response) => received.push(response.text().catch(() => "")));

const failed: string[] = [];
page.on("requestfailed", (request) =>
  failed.push(`${request.method()} ${request.url()}: ${request.failure()?.errorText}`),
);

const alert = () => page.getByRole("alert").filter({ hasText: /./ }).first();

function within(page: Page, { section, item }: Instruction): Page | Locator {
  if (!section) return page;
  const region = page.getByRole("region", { name: section, exact: true });
  return item ? region.getByRole("listitem").filter({ hasText: item }) : region;
}

const actions: Record<string, (instruction: Instruction) => Promise<unknown>> = {
  open: ({ value }) => page.goto(value!).then(() => null),
  fill: ({ name, value }) => page.getByLabel(name!, { exact: true }).fill(value!),
  press: (instruction) =>
    within(page, instruction).getByRole("button", { name: instruction.name, exact: true }).click(),
  follow: ({ name }) =>
    page
      .getByRole("link", { name, exact: true })
      .or(page.getByRole("link", { name: `${name} has a problem`, exact: true }))
      .click(),
  pick: async (instruction) => {
    await within(page, instruction)
      .getByRole("button", { name: /^More for / })
      .click();
    await page.getByRole("menuitem", { name: instruction.name, exact: true }).click();
  },
  tick: ({ name }) => page.getByRole("checkbox", { name, exact: true }).check(),
  switch: async (instruction) => {
    const found = within(page, instruction).getByRole("switch", { name: instruction.name, exact: true });
    const wanted = instruction.value === "on";
    if ((await found.isChecked()) !== wanted) await found.click();
    await within(page, instruction)
      .getByRole("switch", { name: instruction.name, exact: true, checked: wanted })
      .waitFor();
  },
  switches: async (instruction) => {
    const switches = within(page, instruction).locator(`[role="switch"][aria-label^="${instruction.name}__"]`);
    await switches.first().waitFor();
    const found = await switches.all();
    return Promise.all(found.map(async (one) => [await one.getAttribute("aria-label"), await one.isChecked()]));
  },
  see: (instruction) => {
    const place = within(page, instruction);
    const { value, or = value } = instruction;
    return place.getByText(value!).or(place.getByText(or!)).first().waitFor();
  },
  gone: (instruction) => within(page, instruction).getByText(instruction.value!).first().waitFor({ state: "detached" }),
  error: async () => {
    await alert().waitFor();
    return alert().innerText();
  },
  offers: async ({ name }) => {
    const offer = page.getByLabel(name!, { exact: true }).or(page.getByRole("button", { name, exact: true }));
    await offer.or(alert()).first().waitFor();
    return (await alert().isVisible()) ? alert().innerText() : null;
  },
  leave: async (instruction) => {
    await within(page, instruction).getByRole("button", { name: instruction.name, exact: true }).waitFor();
    const before = page.url();
    await actions.press(instruction);
    await Promise.any([alert().waitFor(), page.waitForURL((url) => url.href !== before)]);
    return page.url() === before ? alert().innerText() : null;
  },
  menu: ({ name }) =>
    page
      .getByRole("navigation", { name: "Pages" })
      .getByRole("link", { name: new RegExp(`^${name}`) })
      .innerText(),
  calls: () =>
    page
      .getByRole("row")
      .filter({ has: page.getByRole("cell") })
      .allInnerTexts(),
  loaded: () => page.waitForLoadState("networkidle"),
  ask: ({ value }) =>
    page.evaluate(async (seconds) => {
      const end = Date.now() + seconds * 1000;
      const ask = () => fetch("/", { method: "PUT" }).catch(() => null);
      while (Date.now() < end) await Promise.all(Array.from({ length: 40 }, ask));
    }, Number(value)),
  failed: async () => failed,
  received: async () => (await Promise.all(received)).join("\n") + (await page.content()),
  text: async (instruction) => {
    const place = within(page, instruction);
    return "goto" in place ? place.locator("body").innerText() : place.innerText();
  },
  left: async ({ value }) => {
    await page.waitForURL((url) => !url.href.startsWith(value!));
    return page.url();
  },
};

for await (const line of createInterface(process.stdin)) {
  const instruction: Instruction = JSON.parse(line);
  try {
    console.log(JSON.stringify({ done: (await actions[instruction.do](instruction)) ?? null }));
  } catch (error) {
    const text = await page
      .locator("body")
      .innerText()
      .catch(() => "");
    const requests = failed.join("\n") || "none";
    const problem = `${error}\nRequests that failed: ${requests}\nThe page at ${page.url()} says:\n${text}`;
    console.log(JSON.stringify({ failed: problem }));
  }
}
await browser.close();
