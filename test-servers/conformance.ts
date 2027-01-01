import { spawnSync } from "node:child_process";
import { writeFileSync } from "node:fs";

const [clientAnswersAt, server] = process.argv.slice(2);

const failsBecause = {
  "The backend registers itself and has no public page about it, as the design says": ["auth/basic-cimd"],
};

async function askTheClient() {
  const { MCP_CONFORMANCE_SCENARIO: scenario, MCP_CONFORMANCE_CONTEXT: context } = process.env;
  const body = JSON.stringify({ scenario, server, context: context && JSON.parse(context) });
  const answer = await fetch(clientAnswersAt, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body,
  });
  console.error(await answer.text());
  return answer.ok ? 0 : 1;
}

function runTheSuite() {
  const list = "/tmp/expected-failures.yaml";
  writeFileSync(list, JSON.stringify({ client: Object.values(failsBecause).flat() }));
  const command = `node conformance.ts ${clientAnswersAt}`;
  const suite = ["client", "--suite", "auth", "--command", command, "--expected-failures", list];
  const done = spawnSync("conformance", suite, { stdio: ["ignore", 2, 2] });
  return done.status ?? 1;
}

process.exit(server ? await askTheClient() : runTheSuite());
