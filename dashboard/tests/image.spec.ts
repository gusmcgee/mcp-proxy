import { execFileSync } from "node:child_process";
import { once } from "node:events";
import { createServer, type IncomingMessage, request as send } from "node:http";
import { text } from "node:stream/consumers";
import { expect, test } from "@playwright/test";
import { api, queryClient, Refused } from "../src/api";

const DASHBOARD = "http://localhost:4173";

/** Stands in for the backend while `use` runs. Every request gets this answer. Returns the requests. */
async function withBackend(status: number, answer: object | null, use: () => Promise<unknown>) {
  const requests: (Pick<IncomingMessage, "method" | "url" | "headers"> & { body: string })[] = [];
  const server = createServer(async (request, response) => {
    const { method, url, headers } = request;
    requests.push({ method, url, headers, body: await text(request) });
    response.writeHead(status, { "content-type": "application/json", "cache-control": "no-store" });
    response.end(answer && JSON.stringify(answer));
  });
  server.listen(4174);
  await once(server, "listening");
  try {
    await use();
  } finally {
    server.close();
    server.closeAllConnections();
  }
  return requests;
}

test("the backend's answers and refusals reach the page as they are", async ({ request }) => {
  for (const [status, answer] of [[200, { state: "signed_out" }], [403, { error: "That's not the password." }]] as const) {
    const requests = await withBackend(status, answer, async () => {
      const response = await request.get("/api/state?a=%2B&a=2");
      expect(response.status()).toBe(status);
      expect(await response.json()).toEqual(answer);
      expect(response.headers()["cache-control"]).toBe("no-store");
    });
    expect(requests).toMatchObject([{ method: "GET", url: "/api/state?a=%2B&a=2" }]);
  }
});

test("an answer comes with its type", async () => {
  await withBackend(200, { state: "signed_out" }, async () => {
    const { data } = await api.GET("/api/state", { baseUrl: DASHBOARD });
    expect(data).toEqual({ state: "signed_out" });
  });
});

test("a refusal is thrown with the backend's sentence", async () => {
  await withBackend(403, { error: "That's not the password." }, async () => {
    const refused = await api.POST("/api/session", { baseUrl: DASHBOARD, body: { password: "wrong" } }).catch((error: unknown) => error);
    expect(refused).toBeInstanceOf(Refused);
    expect(refused).toMatchObject({ message: "That's not the password.", status: 403 });
  });
});

test("without a backend, or without a dashboard, it says so", async () => {
  for (const baseUrl of [DASHBOARD, "http://localhost:4175"]) {
    const failed = await api.GET("/api/state", { baseUrl }).catch((error: unknown) => error);
    expect(failed).toBeInstanceOf(Error);
    expect(failed).not.toBeInstanceOf(Refused);
    expect(failed).toMatchObject({ message: "The proxy doesn't answer. Try again in a moment." });
  }
});

test("a page asks again when nothing answered, but not when it was refused", async () => {
  const tries = async (error: Error) => {
    let count = 0;
    const queryFn = () => (count++, Promise.reject(error));
    await queryClient.fetchQuery({ queryKey: [error.message], queryFn, retryDelay: 1 }).catch(() => null);
    return count;
  };
  expect(await tries(new Error("no answer"))).toBe(4);
  expect(await tries(new Refused("Sign in first.", 401))).toBe(1);
});

test("a change says which page it comes from", async ({ page }) => {
  await page.goto("/");
  const requests = await withBackend(204, null, () =>
    page.evaluate(() => fetch("/api/session", { method: "POST", body: '{"password":"made up"}' })),
  );
  // The page may ask for something itself.
  const changes = requests.filter(({ method }) => method === "POST");
  expect(changes).toMatchObject([{ body: '{"password":"made up"}', headers: { origin: DASHBOARD } }]);
  expect(changes[0]?.headers).not.toHaveProperty("referer");
});

test("every address is a page that nothing foreign can use", async ({ request }) => {
  for (const address of ["/", "/approve?client_id=x"]) {
    const page = await request.get(address, { headers: { host: "machine.example" } });
    expect(page.status()).toBe(200);
    expect(await page.text()).toContain("<title>mcp-proxy</title>");
    const headers = page.headers();
    expect(headers).toMatchObject({ "referrer-policy": "no-referrer", "x-content-type-options": "nosniff", "cache-control": "no-cache" });
    const policy = headers["content-security-policy"]?.split("; ");
    expect(policy).toEqual(expect.arrayContaining(["default-src 'none'", "script-src 'self'", "frame-ancestors 'none'"]));
    expect(policy?.join()).not.toMatch(/unsafe|https?:|data:|\*/);
  }
});

test("only files that exist are kept for good", async ({ request }) => {
  const script = /\/assets\/[^"]+\.js/.exec(await (await request.get("/")).text())![0];
  const found = await request.get(script);
  expect(found.headers()["cache-control"]).toBe("max-age=31536000, immutable");
  // An old page asks for these after an update.
  const gone = await request.get("/assets/gone.js");
  expect(gone.status()).toBe(404);
  expect(gone.headers()).not.toHaveProperty("cache-control");
});

test("the secret in an approval link stays out of the log", async () => {
  const secret = `secret-${Math.random()}`;
  const answer = await new Promise<IncomingMessage>((resolve, reject) => {
    const headers = { cookie: `__Host-session=${secret}`, referer: `${DASHBOARD}/approve?state=${secret}` };
    send(`${DASHBOARD}/api/approval?state=${secret}`, { headers }, resolve).on("error", reject).end();
  });
  answer.resume();
  expect(answer.statusCode).toBe(502);
  const log = execFileSync("docker", ["logs", "mcp-proxy-dashboard-test"], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] })
    + execFileSync("sh", ["-c", "docker logs mcp-proxy-dashboard-test 2>&1 >/dev/null"], { encoding: "utf8" });
  expect(log).toContain('"status":502');
  expect(log).not.toContain(secret);
});
