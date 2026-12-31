import { expect, test } from "@playwright/test";
import { fake, SECRET } from "./fake";

test("the stand-in for the backend behaves as the plan says", async ({ page }) => {
  const app = { id: "a/1", name: "Claude Code", connected_at: "2026-12-28T06:00:00Z", last_used_at: null };
  const backend = await fake(page, { state: "signed_out", refuse: { "POST /api/session": [429, "Wait a minute."] } });
  await page.goto("/");
  let secret = "";
  const ask = (method: string, path: string, body?: object) =>
    page.evaluate(
      async ({ method, path, body, secret }) => {
        const headers = { "content-type": "application/json", ...(secret && { authorization: `Bearer ${secret}` }) };
        const response = await fetch(path, { method, headers, body: body && JSON.stringify(body) });
        const text = await response.text();
        return [response.status, text && JSON.parse(text)];
      },
      { method, path, body, secret },
    );

  expect(await ask("GET", "/api/state")).toEqual([200, { state: "signed_out" }]);
  expect(await ask("GET", "/api/profiles")).toEqual([401, { error: "Sign in first." }]);
  expect(await ask("POST", "/api/session", { password: "made up" })).toEqual([429, { error: "Wait a minute." }]);
  backend.refuse = {};
  expect(await ask("POST", "/api/session", { password: "made up" })).toEqual([200, { secret: SECRET }]);
  expect(await ask("GET", "/api/state")).toEqual([200, { state: "signed_out" }]);
  expect(await ask("GET", "/api/profiles")).toEqual([401, { error: "Sign in first." }]);
  secret = SECRET;
  expect(await ask("GET", "/api/state")).toEqual([200, { state: "signed_in" }]);

  const [status, made] = await ask("POST", "/api/profiles", { name: "trip" });
  expect(status).toBe(201);
  const server = { name: "maps", url: "https://maps.example/mcp" };
  expect(await ask("POST", "/api/servers", { ...server, profile: made.id })).toEqual([201, ""]);
  backend.profiles[0]!.apps.push(app);
  expect(await ask("GET", "/api/profiles")).toEqual([200, [{ ...made, name: "trip", servers: [server], apps: [app] }]]);
  expect(await ask("DELETE", "/api/apps/a%2F1")).toEqual([204, ""]);
  expect(backend.profiles[0]!.apps).toEqual([]);

  expect((await ask("GET", "/api/approval?state=x"))[0]).toBe(422);
  backend.approval = {
    says: "Codex",
    name: "Codex",
    profile: "trip",
    logins: [{ name: "maps" }],
    returns_to: "http://localhost:1/",
  };
  expect(await ask("GET", "/api/approval?state=x")).toEqual([200, backend.approval]);
  expect(await ask("POST", "/api/approval", { query: "?state=x", approve: true })).toEqual([200, { go: backend.go }]);
  expect(backend.requests.at(-1)).toEqual({
    request: "POST /api/approval",
    query: "",
    body: { query: "?state=x", approve: true },
  });

  expect(await ask("DELETE", "/api/session")).toEqual([204, ""]);
  expect(backend.state).toBe("signed_out");
});
