import { expect, test } from "@playwright/test";
import type * as Api from "../src/api.gen";
import { fake, SECRET } from "./fake";
import { login, LOGINS } from "./sample";

test("the stand-in behaves like the backend", async ({ page }) => {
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

  const [status, made] = await ask("POST", "/api/profiles", { name: "trip", logins: [] });
  expect(status).toBe(201);
  const url = "https://maps.example/mcp";
  const tools = [{ name: "find", description: "", effect: "read" as const }];
  backend.found = { needs: "key", tools };
  expect(await ask("POST", "/api/logins/check", { url })).toEqual([
    200,
    {
      url,
      needs: "key",
      tools,
      why_no_page: null,
      callback: "http://localhost:4173/signed-in",
      help: null,
      reusable: [],
    },
  ]);
  const maps = {
    id: 1,
    name: "maps",
    server: "https://maps.example",
    kind: "open",
    account: null,
    own_client: false,
    permissions: [],
    note: "",
    problem: null,
    reason: null,
    tools_from: null,
    tools,
  };
  const sent = { url, name: "maps", note: "", profiles: [made.id] };
  expect(await ask("POST", "/api/logins", sent)).toEqual([201, maps]);
  backend.profiles[0]!.apps.push(app);
  const logins = [{ login: 1, tools_off: [] }];
  expect(await ask("GET", "/api/profiles")).toEqual([200, [{ ...made, name: "trip", logins, apps: [app] }]]);
  expect(await ask("GET", "/api/logins")).toEqual([200, [maps]]);
  const noted = { ...maps, note: "Trips" };
  expect(await ask("PATCH", "/api/logins/1", { note: "Trips" })).toEqual([200, noted]);
  expect(await ask("PATCH", "/api/logins/1", { key: "made-up-key" })).toEqual([200, { ...noted, kind: "key" }]);
  expect(await ask("DELETE", "/api/logins/1")).toEqual([204, ""]);
  expect(backend).toMatchObject({ logins: [], profiles: [{ logins: [] }] });
  expect(await ask("DELETE", "/api/apps/a%2F1")).toEqual([204, ""]);
  expect(backend.profiles[0]!.apps).toEqual([]);

  backend.logins = structuredClone(LOGINS.slice(3));
  const [calendar_home, calendar_work] = [login("calendar_home").id, login("calendar_work").id];
  const all = login("calendar_home").tools.map(({ name }) => name);
  expect(await ask("PUT", "/api/profiles/trip/logins", { logins: [calendar_home] })).toEqual([
    200,
    { ...made, logins: [{ login: calendar_home, tools_off: [] }] },
  ]);
  const switchTools = (switches: Api.Switches) =>
    ask("PUT", `/api/profiles/trip/logins/${calendar_home}/tools`, switches);
  expect(await switchTools({ on: [], off: all.slice(1) })).toEqual([204, ""]);
  expect(await switchTools({ on: ["invite"], off: [] })).toEqual([204, ""]);
  await ask("PUT", "/api/profiles/trip/logins", { logins: [calendar_work, calendar_home] });
  expect(backend.profiles[0]!.logins).toEqual([
    { login: calendar_work, tools_off: [] },
    { login: calendar_home, tools_off: all.filter((name) => name !== "find_free_time" && name !== "invite").sort() },
  ]);

  expect((await ask("GET", "/api/approval?state=x"))[0]).toBe(422);
  backend.approval = {
    says: "Codex",
    name: "Codex",
    profile: "trip",
    logins: [{ name: "maps", account: null, problem: null }],
    can_change: [],
    returns_to: "http://localhost:1/",
  };
  expect(await ask("GET", "/api/approval?state=x")).toEqual([200, backend.approval]);
  expect(await ask("POST", "/api/approval", { query: "state=x", approve: true })).toEqual([200, { go: backend.go }]);
  expect(backend.requests.at(-1)).toEqual({
    request: "POST /api/approval",
    query: "",
    body: { query: "state=x", approve: true },
  });

  expect(await ask("DELETE", "/api/session")).toEqual([204, ""]);
  expect(backend.state).toBe("signed_out");
});
