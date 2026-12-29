// Sets the dashboard's password with CODE, the one-time code, then signs in with it, as a reviewer will.
// ADDRESS is the app's. Exit 0: it works. 2: nobody can sign in. 1: the browser itself doesn't work.
const { chromium } = require("/app/node_modules/playwright");

const { ADDRESS, PASSWORD, CODE } = process.env;

async function enter(page, fields, button) {
  const fill = (name, text) => page.getByLabel(name, { exact: true }).fill(text);
  const press = (name) => page.getByRole("button", { name, exact: true }).click();
  page.setDefaultTimeout(5000);
  await page.goto(ADDRESS);
  for (const [name, text] of Object.entries(fields)) await fill(name, text);
  await press(button);
  await page.getByRole("button", { name: "Sign out", exact: true }).waitFor();
}

(async () => {
  const browser = await chromium.launch({ channel: "chromium", args: ["--no-sandbox"] });
  // Each has a page of its own that remembers nothing of the other, however the app keeps someone signed in.
  let page = await browser.newPage();
  try {
    await enter(page, { "One-time code": CODE, "New password": PASSWORD }, "Set password");
    page = await browser.newPage();
    await enter(page, { Password: PASSWORD }, "Sign in");
  } catch (error) {
    const text = await page.innerText("body").catch(() => "");
    console.log(`The browser can't sign in: ${error}\n\nThe page says:\n${text}`);
    process.exit(2);
  }
  process.exit(0);
})().catch((error) => {
  console.log(`${error}`);
  process.exit(1);
});
