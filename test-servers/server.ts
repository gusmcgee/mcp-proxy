import { createServer, type Server } from "node:http";
import { pipeline } from "node:stream/promises";
import { acceptedContent, createMcpHandler, inputRequired, McpServer } from "@modelcontextprotocol/server";
import { z } from "zod";

const theAppLeft = () => {};

export type Settings = { asks?: boolean; routes?: boolean };

export function testServer(accountsByKey: Record<string, string>, settings: Settings): Server {
  const record: { account: string | null; method?: string; tool?: string; text?: string }[] = [];

  const deletedAfterAYes: string[] = [];

  const mcp = createMcpHandler(({ authInfo }) => {
    const account = authInfo!.clientId;
    const server = new McpServer({ name: "test-server", version: "1.0.0" });
    const text = z.string();
    const reply = (text: string) => ({ content: [{ type: "text" as const, text }] });
    server.registerTool("send", { description: "Send a message", inputSchema: z.object({ text }) }, ({ text }) =>
      reply(`${account} sent ${text}`),
    );
    server.registerTool(
      "search",
      { description: "Search the messages", inputSchema: z.object({ text }), annotations: { readOnlyHint: true } },
      ({ text }) => reply(`${account} found ${text}`),
    );
    if (settings.routes) {
      const region = z.string().meta({ "x-mcp-header": "Region" });
      server.registerTool(
        "route",
        { description: "Send a message to a region", inputSchema: z.object({ text, region }) },
        ({ text, region }) => reply(`${account} sent ${text} to ${region}`),
      );
    }
    if (settings.asks) {
      const sure = z.object({ sure: z.boolean() });
      const ask = (message: string, requestState?: string) =>
        inputRequired({
          inputRequests: { sure: inputRequired.elicit({ message, requestedSchema: sure }) },
          requestState,
        });
      const accepted = (answers: Parameters<typeof acceptedContent>[0]) => acceptedContent(answers, "sure", sure)?.sure;
      const kept = (text: string) => ({ ...reply(`${account} kept ${text}`), isError: true });
      server.registerTool(
        "delete",
        { description: "Delete a message, after asking", inputSchema: z.object({ text }) },
        ({ text }, { mcpReq }) => {
          if (!mcpReq.inputResponses) return ask(`Delete ${text}?`);
          if (!accepted(mcpReq.inputResponses)) return kept(text);
          deletedAfterAYes.push(text);
          return reply(`${account} deleted ${text}`);
        },
      );
      server.registerTool(
        "delete_all",
        { description: "Delete a folder, after asking twice", inputSchema: z.object({ text }) },
        ({ text }, { mcpReq }) => {
          if (!mcpReq.inputResponses) return ask(`Delete all of ${text}?`, "first");
          if (!accepted(mcpReq.inputResponses)) return kept(text);
          if (mcpReq.requestState() === "first") return ask(`Really delete all of ${text}?`, "second");
          deletedAfterAYes.push(text);
          return reply(`${account} deleted all of ${text}`);
        },
      );
      server.registerTool("visit", { description: "Ask to open a page", inputSchema: z.object({ text }) }, ({ text }) =>
        inputRequired({
          inputRequests: { page: inputRequired.elicitUrl({ message: `Open ${text}?`, url: "https://example.com" }) },
        }),
      );
    }
    return server;
  });

  return createServer(async (request, response) => {
    if (request.url === "/record") return response.end(JSON.stringify(record));
    if (request.url === "/deleted") return response.end(JSON.stringify(deletedAfterAYes));
    const body = Buffer.concat(await request.toArray()).toString();
    const message = body ? JSON.parse(body) : {};
    const key = request.headers.authorization?.replace(/^Bearer /, "") ?? "";
    const account = accountsByKey[key] ?? null;
    record.push({ account, method: message.method, tool: message.params?.name, text: message.params?.arguments?.text });
    if (!account) return response.writeHead(401).end();
    const { method, headers } = request as { method: string; headers: Record<string, string> };
    const asked = new Request(`http://${headers.host}${request.url}`, { method, headers, body: body || undefined });
    const answer = await mcp.fetch(asked, {
      authInfo: { token: key, clientId: account, scopes: [] },
      parsedBody: message,
    });
    response.writeHead(answer.status, Object.fromEntries(answer.headers));
    await pipeline(answer.body ?? [], response).catch(theAppLeft);
  });
}

if (import.meta.main) {
  const { ACCOUNTS, ASKS, ROUTES } = process.env;
  testServer(JSON.parse(ACCOUNTS!), { asks: !!ASKS, routes: !!ROUTES }).listen(8000);
}
