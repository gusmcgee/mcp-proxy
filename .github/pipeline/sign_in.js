const { chromium } = require("/app/node_modules/playwright");

const { ADDRESS, PASSWORD, CODE: ONE_TIME_CODE } = process.env;

const BROWSER_IS_BROKEN = 1;
const NOBODY_CAN_SIGN_IN = 2;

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
  const openAsSomeoneNew = () => browser.newPage();
  let page = await openAsSomeoneNew();
  try {
    await enter(page, { "One-time code": ONE_TIME_CODE, "New password": PASSWORD }, "Set password");
    page = await openAsSomeoneNew();
    await enter(page, { Password: PASSWORD }, "Sign in");
  } catch (error) {
    const text = await page.innerText("body").catch(() => "");
    console.log(`The browser can't sign in: ${error}\n\nThe page says:\n${text}`);
    process.exit(NOBODY_CAN_SIGN_IN);
  }
  process.exit(0);
})().catch((error) => {
  console.log(`${error}`);
  process.exit(BROWSER_IS_BROKEN);
});
