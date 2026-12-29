// Sets the dashboard's password with CODE, the one-time code, then signs in with it, as a reviewer will.
// ADDRESS is the app's. Exit 0: it works. 2: nobody can sign in. 1: the browser itself doesn't work.
const { chromium } = require("/app/node_modules/playwright");

const { ADDRESS, PASSWORD, CODE } = process.env;

async function signIn(page) {
  const fill = (name, text) => page.getByLabel(name, { exact: true }).fill(text);
  const press = (name) => page.getByRole("button", { name, exact: true }).click();
  const signedIn = () => page.getByRole("button", { name: "Sign out", exact: true }).waitFor();
  await page.goto(ADDRESS);
  await fill("One-time code", CODE);
  await fill("New password", PASSWORD);
  await press("Set password");
  await signedIn();
  await page.context().clearCookies();
  await page.goto(ADDRESS);
  await fill("Password", PASSWORD);
  await press("Sign in");
  await signedIn();
}

(async () => {
  const browser = await chromium.launch({ channel: "chromium", args: ["--no-sandbox"] });
  const page = await browser.newPage();
  page.setDefaultTimeout(5000);
  try {
    await signIn(page);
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
