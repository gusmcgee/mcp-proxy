// Has the real Codex make one tool call, without a model: its app server takes the call directly.
// Usage: codex.ts TOOL TEXT [stay]. Uses the server called "proxy" that Codex already knows and is signed in to.
// Prints the result as one JSON object. With "stay", Codex then stays open and connected.
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { answer } from "./answer.ts";

const [tool, text, stay] = process.argv.slice(2);
const codex = spawn("node_modules/.bin/codex", ["app-server"], { stdio: ["pipe", "pipe", "inherit"] });
const send = (message: object) => codex.stdin.write(JSON.stringify(message) + "\n");

const waiting = new Map<number, (message: any) => void>();
const ask = (method: string, params: object) => new Promise<any>((resolve) => {
  const id = waiting.size + 1;
  waiting.set(id, resolve);
  send({ id, method, params });
});

createInterface(codex.stdout).on("line", async (line) => {
  const message = JSON.parse(line);
  if (message.method === "mcpServer/elicitation/request") {
    const action = await answer(message.params.message);
    // Closing the conversation is what someone does who never answers. It ends the call too.
    if (action === "leave") return void ask("thread/archive", { threadId: result.thread.id });
    send({ id: message.id, result: { action, content: action === "accept" ? { sure: true } : null } });
  } else if (!message.method) waiting.get(message.id)!(message);
});

await ask("initialize", { clientInfo: { name: "test", version: "1.0.0" }, capabilities: { experimentalApi: true } });
send({ method: "initialized" });
const { result } = await ask("thread/start", {});
console.log(JSON.stringify(await ask("mcpServer/tool/call", { threadId: result.thread.id, server: "proxy", tool, arguments: { text } })));
if (!stay) codex.kill();
