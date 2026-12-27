// Runs one finding's script against the app. Reads the script from standard input.
// Exit 3: an expectation was false, so the problem is real. 0: all held. 1: the script itself broke.
const { chromium } = require("/app/node_modules/playwright");

class Broken extends Error {}
const expect = (condition, message) => {
  if (typeof condition !== "boolean") throw new Error(`expect needs true or false, not ${condition}. Is an await missing?`);
  if (!condition) throw new Broken(message);
};

(async () => {
  let script = "";
  for await (const part of process.stdin) script += part;
  const browser = await chromium.launch({ channel: "chromium", args: ["--no-sandbox"] });
  const page = await browser.newPage();
  page.setDefaultTimeout(5000);
  await page.goto("http://the-app:8080/");
  const AsyncFunction = (async () => {}).constructor;
  await new AsyncFunction("page", "expect", script)(page, expect);
  console.log("every expectation held");
  process.exit(0);
})().catch((error) => {
  console.log(error instanceof Broken ? `expectation was false: ${error.message}` : `script broke: ${error}`);
  process.exit(error instanceof Broken ? 3 : 1);
});
