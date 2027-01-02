import { spawn } from "node:child_process";
import { once } from "node:events";
import { globSync, readFileSync, writeFileSync } from "node:fs";
import { createServer, type IncomingHttpHeaders, request as ask } from "node:http";
import type { AddressInfo } from "node:net";
import { pipeline, type Readable } from "node:stream";
import { text } from "node:stream/consumers";

const [proxy, key, label, version] = process.argv.slice(2);
const before = `${label}__`;

const failsBecause = {
  "The proxy passes on tools, but no prompt templates, resources, log messages or suggestions for arguments": [
    "completion-complete",
    "logging-set-level",
    "prompts-list",
    "prompts-get-simple",
    "prompts-get-with-args",
    "prompts-get-embedded-resource",
    "prompts-get-with-image",
    "resources-list",
    "resources-read-text",
    "resources-read-binary",
    "resources-subscribe",
    "resources-templates-read",
    "resources-unsubscribe",
    "sep-2164-resource-not-found",
    "tools-call-with-logging",
    "input-required-result-non-tool-request",
    "caching:sep-2549-prompts-list-caching-hints",
    "caching:sep-2549-resources-list-caching-hints",
    "caching:sep-2549-resources-templates-list-caching-hints",
  ],
  "The proxy passes on a server's question only if it's a form": [
    "tools-call-sampling",
    "input-required-result-basic-sampling",
    "input-required-result-basic-list-roots",
    "input-required-result-multiple-input-requests",
    "input-required-result-capability-check",
    "server-stateless:sep-2575-server-rejects-undeclared-capability",
    "server-stateless:sep-2575-missing-capability-http-400",
  ],
  "An answer counts only with the state that came with its question, and these leave it out": [
    "input-required-result-missing-input-response",
    "input-required-result-ignore-extra-params",
  ],
  "The proxy takes no calls from web pages, not even from one on this computer": [
    "dns-rebinding-protection:localhost-host-valid-accepted",
  ],
  "The proxy doesn't compare the headers made from a call's arguments yet (#467)": [
    "http-custom-header-server-validation:sep-2243-server-validate-param-match",
    "http-custom-header-server-validation:sep-2243-server-reject-param-mismatch",
    "http-custom-header-server-validation:sep-2243-server-reject-invalid-param-chars",
  ],
  "Progress doesn't reach the app yet (#442)": ["tools-call-with-progress"],
  "Questions of old servers don't reach the app yet (#445)":
    label === "old" ? ["tools-call-elicitation", "elicitation-sep1034-defaults", "elicitation-sep1330-enums"] : [],
};

const labeled = (tool: string) => (tool.startsWith(before) ? tool : before + tool);

async function* withoutLabel(answer: Readable) {
  yield (await text(answer)).replaceAll(`"name":"${before}`, '"name":"');
}
const closed = () => {};

const withLabelAndKey = createServer(async (request, response) => {
  const body = await text(request);
  const message = body.startsWith("{") ? JSON.parse(body) : undefined;
  const headers: IncomingHttpHeaders = { ...request.headers, authorization: `Bearer ${key}` };
  delete headers["content-length"];
  if (message?.method === "tools/call") {
    if (message.params?.name) message.params.name = labeled(message.params.name);
    if (headers["mcp-name"]) headers["mcp-name"] = labeled(String(headers["mcp-name"]));
  }
  const asked = ask(proxy, { method: request.method, headers, setHost: false }, (answer) => {
    response.writeHead(answer.statusCode!, answer.headers);
    if (message?.method === "tools/list") pipeline(answer, withoutLabel, response, closed);
    else pipeline(answer, response, closed);
  });
  asked.on("error", () => response.destroy());
  response.on("close", () => asked.destroy());
  asked.end(message ? JSON.stringify(message) : body);
});
withLabelAndKey.listen(0, "localhost");
await once(withLabelAndKey, "listening");
const { port } = withLabelAndKey.address() as AddressInfo;

const expected = "/tmp/expected-failures.yaml";
const results = "/tmp/results";
writeFileSync(expected, JSON.stringify({ server: Object.values(failsBecause).flat() }));
const url = `http://localhost:${port}/mcp`;
const suite = ["server", "--suite", "all", "--url", url, "--spec-version", version, "-o", results];
const run = spawn("conformance", [...suite, "--expected-failures", expected], { stdio: ["ignore", 2, 2] });
const [status] = await once(run, "close");
if (status !== 0) {
  for (const file of globSync(`${results}/**/checks.json`).sort()) {
    for (const { id, status, errorMessage } of JSON.parse(readFileSync(file, "utf8"))) {
      if (["FAILURE", "WARNING"].includes(status)) console.error(`${file.split("/").at(-2)} ${id}: ${errorMessage}`);
    }
  }
}
process.exit(status ?? 1);
