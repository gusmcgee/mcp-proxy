import { once } from "node:events";
import type { Server } from "node:http";
import { createInterface } from "node:readline";
import { testServer, type Settings } from "./server.ts";
import { signInPages, type Setting } from "./sign-in.ts";

type Start = {
  address: string;
  port: number;
  accounts: Record<string, string>;
  settings: Settings;
  signIn?: { port: number; setting: Setting };
};
type Listener = { server: Server; port: number; address: string };

const started = new Map<number, Listener[]>();

async function start({ address, port, accounts, settings, signIn }: Start) {
  const pages = signIn && signInPages(signIn.setting);
  const listeners = [{ server: testServer(accounts, settings, pages), port, address }];
  if (pages) listeners.push({ server: pages.server, port: signIn.port, address });
  started.set(port, listeners);
  await resume(port);
}

async function resume(port: number) {
  for (const { server, port: at, address } of started.get(port)!) {
    server.listen(at, address);
    await once(server, "listening");
  }
}

async function stop(port: number) {
  for (const { server } of started.get(port)!) {
    if (!server.listening) continue;
    server.close();
    server.closeAllConnections();
    await once(server, "close");
  }
}

async function forget(port: number) {
  await stop(port);
  started.delete(port);
}

type Instruction = { start: Start } | { stop: number } | { resume: number } | { forget: number };

for await (const line of createInterface(process.stdin)) {
  const instruction: Instruction = JSON.parse(line);
  if ("start" in instruction) await start(instruction.start);
  else if ("stop" in instruction) await stop(instruction.stop);
  else if ("resume" in instruction) await resume(instruction.resume);
  else await forget(instruction.forget);
  console.log("{}");
}
process.exit();
