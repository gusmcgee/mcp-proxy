// Signs in to the app, and runs one finding's script there. Reads the script from standard input.
// ADDRESS is the app's, and PASSWORD the dashboard's. With CODE, the one-time code, it sets that password first.
// Exit 3: an expectation was false, so the problem is real. 0: all held. 1: the script itself broke. 2: it can't sign in.
const { chromium } = require("/app/node_modules/playwright");

const { ADDRESS, PASSWORD, CODE } = process.env;

class Broken extends Error {}
const expect = (condition, message) => {
  if (typeof condition !== "boolean") throw new Error(`expect needs true or false, not ${condition}. Is an await missing?`);
  if (!condition) throw new Broken(message);
};

async function signIn(page) {
  const fill = (name, text) => page.getByLabel(name, { exact: true }).fill(text);
  const press = (name) => page.getByRole("button", { name, exact: true }).click();
  const signedIn = () => page.getByRole("button", { name: "Sign out", exact: true }).waitFor();
  await page.goto(ADDRESS);
  if (CODE) {
    await fill("One-time code", CODE);
    await fill("New password", PASSWORD);
    await press("Set password");
    await signedIn();
    await page.context().clearCookies();
    await page.goto(ADDRESS);
  }
  await fill("Password", PASSWORD);
  await press("Sign in");
  await signedIn();
}

(async () => {
  let script = "";
  for await (const part of process.stdin) script += part;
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
  const AsyncFunction = (async () => {}).constructor;
  await new AsyncFunction("page", "expect", script)(page, expect);
  console.log("every expectation held");
  process.exit(0);
})().catch((error) => {
  console.log(error instanceof Broken ? `expectation was false: ${error.message}` : `script broke: ${error}`);
  process.exit(error instanceof Broken ? 3 : 1);
});
