import { randomUUID } from "node:crypto";
import { createServer, type Server } from "node:http";
import { pipeline } from "node:stream/promises";
import { setTimeout } from "node:timers/promises";
import {
  acceptedContent,
  createMcpHandler,
  inputRequired,
  McpServer,
  type McpServerFactory,
  type ToolAnnotations,
  WebStandardStreamableHTTPServerTransport,
} from "@modelcontextprotocol/server";
import { z } from "zod";
import { addOfficialTools, signedState } from "./official-tools.ts";
import { type Setting, signInPages, type SignInPages } from "./sign-in.ts";

const theAppLeft = () => {};

export type Settings = {
  asks?: boolean;
  works?: boolean;
  official?: boolean;
  routes?: boolean;
  onlyLocalhost?: boolean;
  keyHeader?: string;
  old?: "refuses" | "says nothing" | "answers empty";
};
type Work = { report: (step: number, token?: number) => Promise<void>; end: (worked: boolean) => void };

type Handler = Pick<ReturnType<typeof createMcpHandler>, "fetch"> & { forgetSessions?: () => void };

function onlyTheOldVersion(newServer: McpServerFactory): Handler {
  const sessions = new Map<string, WebStandardStreamableHTTPServerTransport>();
  return {
    forgetSessions: () => sessions.clear(),
    async fetch(request, options) {
      const known = sessions.get(request.headers.get("mcp-session-id") ?? "");
      if (known) return known.handleRequest(request, options);
      const session = new WebStandardStreamableHTTPServerTransport({
        sessionIdGenerator: randomUUID,
        onsessioninitialized: (id) => void sessions.set(id, session),
      });
      const server = await newServer({ era: "legacy", authInfo: options?.authInfo });
      await server.connect(session);
      return session.handleRequest(request, options);
    },
  };
}

export function testServer(accountsByKey: Record<string, string>, settings: Settings, signIn?: SignInPages): Server {
  const record: { account: string | null; method?: string; tool?: string; text?: string }[] = [];

  const deletedAfterAYes: string[] = [];
  const did: string[] = [];
  const working = new Map<string, Work>();
  const toldToStop: string[] = [];

  const says: Record<string, ToolAnnotations | null> = { search: { readOnlyHint: true } };
  const added = new Set<string>();

  let silent = false;
  let answersAfter = 0;
  let refuses: string[] = [];
  let answersCallsWith: string | null = null;

  const newServer: McpServerFactory = ({ authInfo }) => {
    const account = authInfo!.clientId;
    const options = settings.official ? { requestState: signedState } : {};
    const server = new McpServer({ name: "test-server", version: "1.0.0" }, options);
    const text = z.string();
    const reply = (text: string) => ({ content: [{ type: "text" as const, text }] });
    const replyAfterDoing = (text: string, reported: string) => {
      did.push(text);
      return reply(reported);
    };
    server.registerTool("send", { description: "Send a message", inputSchema: z.object({ text }) }, ({ text }) =>
      replyAfterDoing(text, `${account} sent ${text}`),
    );
    if (says.search) {
      server.registerTool(
        "search",
        { description: "Search the messages", inputSchema: z.object({ text }), annotations: says.search },
        ({ text }) => replyAfterDoing(text, `${account} found ${text}`),
      );
    }
    for (const name of added) {
      if (!says[name]) continue;
      server.registerTool(
        name,
        { description: "Came later", inputSchema: z.object({ text }), annotations: says[name] },
        ({ text }) => reply(`${account} used ${name} for ${text}`),
      );
    }
    if (settings.routes) {
      const region = z.string().meta({ "x-mcp-header": "Region" });
      server.registerTool(
        "route",
        { description: "Send a message to a region", inputSchema: z.object({ text, region }) },
        ({ text, region }) => reply(`${account} sent ${text} to ${region}`),
      );
    }
    if (settings.works) {
      server.registerTool(
        "work",
        { description: "Work until the test ends it", inputSchema: z.object({ text }) },
        ({ text }, { mcpReq }) => {
          did.push(text);
          const { promise, resolve } = Promise.withResolvers<ReturnType<typeof reply> & { isError: boolean }>();
          mcpReq.signal.addEventListener("abort", () => {
            if (working.delete(text)) toldToStop.push(text);
          });
          const progressToken = mcpReq._meta?.progressToken as number | undefined;
          working.set(text, {
            report: async (step, token = progressToken) => {
              if (token === undefined) return;
              const params = { progressToken: token, progress: step };
              await mcpReq.notify({ method: "notifications/progress", params });
            },
            end: (worked) => {
              working.delete(text);
              resolve({ ...reply(`${account} ${worked ? "finished" : "failed at"} ${text}`), isError: !worked });
            },
          });
          return promise;
        },
      );
    }
    if (settings.works) {
      server.registerTool(
        "large",
        { description: "Answer with as many bytes as the text says", inputSchema: z.object({ text }) },
        ({ text }) => replyAfterDoing(text, "x".repeat(Number(text))),
      );
    }
    if (settings.old && settings.works) {
      server.registerTool(
        "remove",
        { description: "Remove a message, after asking without naming the call", inputSchema: z.object({ text }) },
        async ({ text }) => {
          const answer = await server.server.elicitInput(
            {
              message: `Remove ${text}?`,
              requestedSchema: { type: "object", properties: { sure: { type: "boolean" } }, required: ["sure"] },
            },
            { timeout: 600_000 },
          );
          if (answer.action !== "accept" || !answer.content?.sure)
            return { ...reply(`${account} kept ${text}`), isError: true };
          deletedAfterAYes.push(text);
          return reply(`${account} removed ${text}`);
        },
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
    if (settings.official) addOfficialTools(server, !!settings.old);
    return server;
  };
  const mcp: Handler = settings.old ? onlyTheOldVersion(newServer) : createMcpHandler(newServer);

  const ownServer = createServer(async (request, response) => {
    if (request.url === "/connections") {
      return ownServer.getConnections((_, open) => response.end(JSON.stringify(open)));
    }
    if (request.url === "/record") return response.end(JSON.stringify(record));
    if (request.url === "/deleted") return response.end(JSON.stringify(deletedAfterAYes));
    if (request.url === "/did") return response.end(JSON.stringify(did));
    if (request.url === "/working") return response.end(JSON.stringify([...working.keys()]));
    if (request.url === "/told-to-stop") return response.end(JSON.stringify(toldToStop));
    if (settings.onlyLocalhost && request.url === "/mcp" && !request.headers.host!.startsWith("localhost:")) {
      return response.writeHead(403).end();
    }
    if (request.url === "/visits") return response.end(JSON.stringify(signIn!.visits()));
    if (signIn && request.url === "/.well-known/oauth-protected-resource/mcp") {
      return response.setHeader("content-type", "application/json").end(JSON.stringify(signIn.metadata()));
    }
    const body = Buffer.concat(await request.toArray()).toString();
    const message = body ? JSON.parse(body) : {};
    if (request.url === "/says") {
      for (const name of Object.keys(message)) if (!(name in says)) added.add(name);
      Object.assign(says, message);
      return response.end();
    }
    if (request.url === "/silent") {
      silent = message;
      return response.end();
    }
    if (request.url === "/answer-after") {
      answersAfter = message;
      return response.end();
    }
    if (request.url === "/refuse-methods") {
      refuses = message;
      return response.end();
    }
    if (request.url === "/answer-calls-with") {
      answersCallsWith = message;
      return response.end();
    }
    if (request.url === "/report" || request.url === "/end-work") {
      const work = working.get(message.text);
      if (!work) return response.writeHead(404).end();
      if (request.url === "/report") await work.report(message.step, message.token);
      else work.end(message.worked);
      return response.end();
    }
    const change = signIn?.changes[request.url!];
    if (change) {
      change(message);
      return response.end();
    }
    const query = new URL(request.url!, "http://localhost").searchParams;
    const key = settings.keyHeader
      ? String(request.headers[settings.keyHeader] ?? "")
      : (request.headers.authorization?.replace(/^Bearer /, "") ?? query.get("key") ?? "");
    const found = signIn?.signInOf(key);
    const account = (signIn ? found?.account : accountsByKey[key]) ?? null;
    const tool = message.params?.name;
    record.push({ account, method: message.method, tool, text: message.params?.arguments?.text });
    if (silent) return;
    if (answersAfter) await setTimeout(answersAfter);
    if (message.method === "server/discover") {
      if (settings.old === "says nothing") return;
      if (settings.old === "answers empty") return response.writeHead(202).end();
    }
    if (refuses.includes(message.method)) return response.writeHead(401).end();
    if (answersCallsWith && message.method === "tools/call") {
      return response.setHeader("content-type", "text/html").end(answersCallsWith);
    }
    const status = signIn?.status();
    if (status) return response.writeHead(status, signIn!.challenge("more")).end();
    const openToAnyone = signIn?.anyoneListsTools && message.method !== "tools/call";
    if (!account && !openToAnyone) return response.writeHead(401, signIn?.challenge()).end();
    const missing = found && signIn!.missing(found, tool);
    if (missing) return response.writeHead(403, signIn!.challenge(missing)).end();
    const { method, headers } = request as { method: string; headers: Record<string, string> };
    const gone = new AbortController();
    response.on("close", () => gone.abort());
    const asked = new Request(`http://${headers.host}${request.url}`, {
      method,
      headers,
      body: body || undefined,
      signal: gone.signal,
    });
    const answer = await mcp.fetch(asked, {
      authInfo: { token: key, clientId: account ?? "anyone", scopes: [] },
      parsedBody: message,
    });
    response.writeHead(answer.status, Object.fromEntries(answer.headers)).flushHeaders();
    await pipeline(answer.body ?? [], response).catch(theAppLeft);
  });
  ownServer.on("close", () => mcp.forgetSessions?.());
  return ownServer;
}

if (import.meta.main) {
  const { ACCOUNTS = "{}", ASKS, ROUTES, SIGN_IN } = process.env;
  const setting: Setting | undefined = SIGN_IN && JSON.parse(SIGN_IN);
  const signIn = setting && signInPages(setting);
  const port = (address: string) => Number(new URL(address).port);
  const server = testServer(JSON.parse(ACCOUNTS), { asks: !!ASKS, routes: !!ROUTES }, signIn);
  server.listen(setting ? port(setting.mcp) : 8000);
  if (setting) signIn!.server.listen(port(setting.pages));
}
