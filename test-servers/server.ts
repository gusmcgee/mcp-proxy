// An MCP server with made-up accounts. It keeps its own record of every request, and tests judge the proxy by that.
import { createServer } from "node:http";
import { pipeline } from "node:stream/promises";
import { acceptedContent, createMcpHandler, inputRequired, McpServer } from "@modelcontextprotocol/server";
import { z } from "zod";

/** The account behind each key. The empty key is the one of whoever sends none. */
const accounts: Record<string, string> = JSON.parse(process.env.ACCOUNTS!);

/** `account` is null if the key was wrong or missing. */
const record: { account: string | null; method?: string; tool?: string; text?: string }[] = [];

/** What was deleted, after a yes. */
const deleted: string[] = [];

const mcp = createMcpHandler(({ authInfo }) => {
  const account = authInfo!.clientId;
  const server = new McpServer({ name: "test-server", version: "1.0.0" });
  const text = z.string();
  const reply = (text: string) => ({ content: [{ type: "text" as const, text }] });
  server.registerTool("send", { description: "Send a message", inputSchema: z.object({ text }) },
    ({ text }) => reply(`${account} sent ${text}`));
  server.registerTool("search", { description: "Search the messages", inputSchema: z.object({ text }), annotations: { readOnlyHint: true } },
    ({ text }) => reply(`${account} found ${text}`));
  if (process.env.ROUTES) {
    // The library refuses a call of this one if a header doesn't repeat the region.
    const region = z.string().meta({ "x-mcp-header": "Region" });
    server.registerTool("route", { description: "Send a message to a region", inputSchema: z.object({ text, region }) },
      ({ text, region }) => reply(`${account} sent ${text} to ${region}`));
  }
  if (process.env.ASKS) {
    const sure = z.object({ sure: z.boolean() });
    const ask = (message: string, requestState?: string) =>
      inputRequired({ inputRequests: { sure: inputRequired.elicit({ message, requestedSchema: sure }) }, requestState });
    const accepted = (answers: Parameters<typeof acceptedContent>[0]) => acceptedContent(answers, "sure", sure)?.sure;
    const kept = (text: string) => ({ ...reply(`${account} kept ${text}`), isError: true });
    server.registerTool("delete", { description: "Delete a message, after asking", inputSchema: z.object({ text }) }, ({ text }, { mcpReq }) => {
      if (!mcpReq.inputResponses) return ask(`Delete ${text}?`);
      if (!accepted(mcpReq.inputResponses)) return kept(text);
      deleted.push(text);
      return reply(`${account} deleted ${text}`);
    });
    server.registerTool("delete_all", { description: "Delete a folder, after asking twice", inputSchema: z.object({ text }) }, ({ text }, { mcpReq }) => {
      if (!mcpReq.inputResponses) return ask(`Delete all of ${text}?`, "first");
      if (!accepted(mcpReq.inputResponses)) return kept(text);
      if (mcpReq.requestState() === "first") return ask(`Really delete all of ${text}?`, "second");
      deleted.push(text);
      return reply(`${account} deleted all of ${text}`);
    });
    server.registerTool("visit", { description: "Ask to open a page", inputSchema: z.object({ text }) }, ({ text }) =>
      inputRequired({ inputRequests: { page: inputRequired.elicitUrl({ message: `Open ${text}?`, url: "https://example.com" }) } }));
  }
  return server;
});

createServer(async (request, response) => {
  if (request.url === "/record") return response.end(JSON.stringify(record));
  if (request.url === "/deleted") return response.end(JSON.stringify(deleted));
  const body = Buffer.concat(await request.toArray()).toString();
  const message = body ? JSON.parse(body) : {};
  const key = request.headers.authorization?.replace(/^Bearer /, "") ?? "";
  const account = accounts[key] ?? null;
  record.push({ account, method: message.method, tool: message.params?.name, text: message.params?.arguments?.text });
  if (!account) return response.writeHead(401).end();
  // The library takes and gives what `fetch` does.
  const { method, headers } = request as { method: string; headers: Record<string, string> };
  const asked = new Request(`http://${headers.host}${request.url}`, { method, headers, body: body || undefined });
  const answer = await mcp.fetch(asked, { authInfo: { token: key, clientId: account, scopes: [] }, parsedBody: message });
  response.writeHead(answer.status, Object.fromEntries(answer.headers));
  // An app may leave in the middle of an answer.
  await pipeline(answer.body ?? [], response).catch(() => {});
}).listen(8000);
