import { spawnSync } from "node:child_process";
import { writeFileSync } from "node:fs";

const [clientAnswersAt, server] = process.argv.slice(2);

const failsBecause = {
  "The backend can't sign in to servers yet": [
    "auth/metadata-default",
    "auth/metadata-var1",
    "auth/metadata-var2",
    "auth/metadata-var3",
    "auth/basic-cimd",
    "auth/scope-from-www-authenticate",
    "auth/scope-from-scopes-supported",
    "auth/scope-omitted-when-undefined",
    "auth/scope-step-up",
    "auth/scope-retry-limit",
    "auth/token-endpoint-auth-basic",
    "auth/token-endpoint-auth-post",
    "auth/token-endpoint-auth-none",
    "auth/pre-registration",
    "auth/resource-mismatch",
    "auth/offline-access-scope",
    "auth/offline-access-not-supported",
    "auth/authorization-server-migration",
    "auth/iss-supported",
    "auth/iss-not-advertised",
    "auth/iss-supported-missing",
    "auth/iss-wrong-issuer",
    "auth/iss-unexpected",
    "auth/iss-normalized",
    "auth/metadata-issuer-mismatch",
  ],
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
