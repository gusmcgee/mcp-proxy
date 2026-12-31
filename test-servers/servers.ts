import { once } from "node:events";
import type { Server } from "node:http";
import type { AddressInfo } from "node:net";
import { createInterface } from "node:readline";
import { testServer, type Settings } from "./server.ts";

type Start = { address: string; accounts: Record<string, string>; settings: Settings };

const running = new Map<number, Server>();

async function start({ address, accounts, settings }: Start) {
  const server = testServer(accounts, settings).listen(0, address);
  await once(server, "listening");
  const { port } = server.address() as AddressInfo;
  running.set(port, server);
  return { port };
}

async function stop(port: number) {
  const server = running.get(port)!;
  running.delete(port);
  server.close();
  server.closeAllConnections();
  await once(server, "close");
  return {};
}

for await (const line of createInterface(process.stdin)) {
  const instruction: { start: Start } | { stop: number } = JSON.parse(line);
  const done = "start" in instruction ? await start(instruction.start) : await stop(instruction.stop);
  console.log(JSON.stringify(done));
}
process.exit();
