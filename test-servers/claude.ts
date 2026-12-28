// Runs the real Claude Code without a real model: a stand-in answers with one round of tool calls, then with "Done.".
// Usage: claude.ts '[{"name": "work__send", "input": {…}}, …]' [URL KEY]. Prints what Claude Code reports, one JSON object a line.
// Without a URL and a key, it uses the server called "proxy" that Claude Code already knows and is signed in to.
import { spawn } from "node:child_process";
import { createServer, type ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";

const [calls, url, key] = process.argv.slice(2);
const uses = JSON.parse(calls).map((call: { name: string; input: object }, at: number) =>
  ({ type: "tool_use", id: `toolu_${at}`, name: `mcp__proxy__${call.name}`, input: call.input }));

function answer(response: ServerResponse, model: string, blocks: any[], stop_reason: string) {
  const send = (type: string, data: object) => response.write(`event: ${type}\ndata: ${JSON.stringify({ type, ...data })}\n\n`);
  response.writeHead(200, { "content-type": "text/event-stream" });
  send("message_start", { message: { id: "msg_1", type: "message", role: "assistant", model, content: [], stop_reason: null, stop_sequence: null, usage: { input_tokens: 1, output_tokens: 1 } } });
  blocks.forEach((block, index) => {
    const isText = block.type === "text";
    send("content_block_start", { index, content_block: isText ? { ...block, text: "" } : { ...block, input: {} } });
    send("content_block_delta", { index, delta: isText ? { type: "text_delta", text: block.text } : { type: "input_json_delta", partial_json: JSON.stringify(block.input) } });
    send("content_block_stop", { index });
  });
  send("message_delta", { delta: { stop_reason, stop_sequence: null }, usage: { output_tokens: 1 } });
  send("message_stop", {});
  response.end();
}

const model = createServer(async (request, response) => {
  if (!request.url!.startsWith("/v1/messages?") && request.url !== "/v1/messages") return response.writeHead(404).end();
  const { messages, tools, model } = JSON.parse(Buffer.concat(await request.toArray()).toString());
  const asked = messages.some((message: { role: string }) => message.role === "assistant");
  if (tools?.length && !asked) answer(response, model, uses, "tool_use");
  else answer(response, model, [{ type: "text", text: "Done." }], "end_turn");
}).listen(0, "127.0.0.1", () => {
  const servers = { mcpServers: { proxy: { type: "http", url, headers: { Authorization: `Bearer ${key}` } } } };
  const settings = { hooks: { Elicitation: [{ hooks: [{ type: "command", command: "node /test-servers/answer.ts", timeout: 600 }] }] } };
  const claude = spawn("node_modules/.bin/claude", [
    "-p", "Go", ...(url ? ["--strict-mcp-config", "--mcp-config", JSON.stringify(servers)] : []),
    "--settings", JSON.stringify(settings), "--allowedTools", "mcp__proxy",
    "--output-format", "stream-json", "--verbose",
  ], {
    stdio: ["ignore", "inherit", "inherit"],
    env: {
      ...process.env,
      ANTHROPIC_BASE_URL: `http://127.0.0.1:${(model.address() as AddressInfo).port}`,
      ANTHROPIC_API_KEY: "made-up",
      CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: "1",
    },
  });
  claude.on("exit", (code) => process.exit(code ?? 1));
});
