// One person's browser. Takes one instruction a line, as JSON, and answers each with {"done": …} or {"failed": …}.
// It finds things as a person would, by what they're called on the page.
import { createInterface } from "node:readline";
import { chromium, type Locator, type Page } from "playwright-core";

type Instruction = { do: string; name?: string; value?: string; section?: string; item?: string };

const browser = await chromium.launch({ channel: "chromium" });
const page = await browser.newPage();
page.setDefaultTimeout(10_000);

function within(page: Page, { section, item }: Instruction): Page | Locator {
  if (!section) return page;
  const region = page.getByRole("region", { name: section, exact: true });
  return item ? region.getByRole("listitem").filter({ hasText: item }) : region;
}

async function choose(list: Locator, option: string) {
  if (await list.evaluate((element) => element.tagName === "SELECT")) return void await list.selectOption({ label: option });
  await list.click();
  await page.getByRole("option", { name: option, exact: true }).click();
}

const actions: Record<string, (instruction: Instruction) => Promise<unknown>> = {
  open: ({ value }) => page.goto(value!).then(() => null),
  fill: ({ name, value }) => page.getByLabel(name!, { exact: true }).fill(value!),
  choose: ({ name, value }) => choose(page.getByRole("combobox", { name, exact: true }), value!),
  press: (instruction) => within(page, instruction).getByRole("button", { name: instruction.name, exact: true }).click(),
  follow: ({ name }) => page.getByRole("link", { name, exact: true }).click(),
  pick: async (instruction) => {
    await within(page, instruction).getByRole("button", { name: /^More for / }).click();
    await page.getByRole("menuitem", { name: instruction.name, exact: true }).click();
  },
  see: (instruction) => within(page, instruction).getByText(instruction.value!).first().waitFor(),
  gone: (instruction) => within(page, instruction).getByText(instruction.value!).first().waitFor({ state: "detached" }),
  /** The page's error, once it shows one. */
  error: async () => {
    const alert = page.getByRole("alert").filter({ hasText: /./ }).first();
    await alert.waitFor();
    return alert.innerText();
  },
  text: async (instruction) => {
    const place = within(page, instruction);
    return "goto" in place ? place.locator("body").innerText() : place.innerText();
  },
  /** Where the browser is, once it has left `value`. */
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
    const text = await page.locator("body").innerText().catch(() => "");
    console.log(JSON.stringify({ failed: `${error}\nThe page at ${page.url()} says:\n${text}` }));
  }
}
await browser.close();
