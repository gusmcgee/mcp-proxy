// An MCP server with made-up accounts. It keeps its own record of every request, and tests judge the proxy by that.
import { createServer } from "node:http";
import { toNodeHandler } from "@modelcontextprotocol/node";
import { acceptedContent, createMcpHandler, inputRequired, McpServer } from "@modelcontextprotocol/server";
import { z } from "zod";

/** The account behind each key. The empty key is the one of whoever sends none. */
const accounts: Record<string, string> = JSON.parse(process.env.ACCOUNTS!);

/** `account` is null if the key was wrong or missing. */
const record: { account: string | null; method?: string; tool?: string; text?: string }[] = [];

/** What was deleted, after a yes. */
const deleted: string[] = [];

const mcp = toNodeHandler(createMcpHandler(({ authInfo }) => {
  const account = authInfo!.clientId;
  const server = new McpServer({ name: "test-server", version: "1.0.0" });
  const text = z.string();
  const reply = (text: string) => ({ content: [{ type: "text" as const, text }] });
  server.registerTool("send", { description: "Send a message", inputSchema: z.object({ text }) },
    ({ text }) => reply(`${account} sent ${text}`));
  server.registerTool("search", { description: "Search the messages", inputSchema: z.object({ text }), annotations: { readOnlyHint: true } },
    ({ text }) => reply(`${account} found ${text}`));
  if (process.env.ASKS) {
    const sure = z.object({ sure: z.boolean() });
    server.registerTool("delete", { description: "Delete a message, after asking", inputSchema: z.object({ text }) }, ({ text }, { mcpReq }) => {
      if (!mcpReq.inputResponses) return inputRequired({ inputRequests: { sure: inputRequired.elicit({ message: `Delete ${text}?`, requestedSchema: sure }) } });
      if (!acceptedContent(mcpReq.inputResponses, "sure", sure)?.sure) return { ...reply(`${account} kept ${text}`), isError: true };
      deleted.push(text);
      return reply(`${account} deleted ${text}`);
    });
  }
  return server;
}));

createServer(async (request, response) => {
  if (request.url === "/record") return response.end(JSON.stringify(record));
  if (request.url === "/deleted") return response.end(JSON.stringify(deleted));
  const body = Buffer.concat(await request.toArray()).toString();
  const message = body ? JSON.parse(body) : {};
  const key = request.headers.authorization?.replace(/^Bearer /, "") ?? "";
  const account = accounts[key] ?? null;
  record.push({ account, method: message.method, tool: message.params?.name, text: message.params?.arguments?.text });
  if (!account) return response.writeHead(401).end();
  await mcp(Object.assign(request, { auth: { token: key, clientId: account, scopes: [] } }), response, message);
}).listen(8000);
