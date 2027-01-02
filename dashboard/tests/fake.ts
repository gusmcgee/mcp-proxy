import type { Page } from "@playwright/test";
import type * as Api from "../src/api.gen";
import type { Login } from "../src/home/logins";

export const SECRET = "made-up-secret";

const WITH_A_PATH = [
  "PATCH /api/logins/{id}",
  "DELETE /api/logins/{id}",
  "DELETE /api/apps/{id}",
  "POST /api/logins/{id}/sign-in",
  "POST /api/sign-ins/{id}/keep",
  "PUT /api/profiles/{id}/logins",
  "PUT /api/profiles/{id}/logins/{login}/tools",
] as const;

function understand(request: string): { name: keyof Api.Requests; path: string[] } {
  for (const name of WITH_A_PATH) {
    const found = new RegExp(`^${name.replaceAll(/{\w+}/g, "([^/]+)")}$`).exec(request);
    if (found) return { name, path: found.slice(1).map(decodeURIComponent) };
  }
  return { name: request as keyof Api.Requests, path: [] };
}

type Backend = {
  state: Api.State["state"];
  profiles: Api.Profile[];
  logins: Login[];
  calls: Api.SavedCall[];
  missing: number;
  found: Partial<Api.Checked>;
  approval?: Api.Approval;
  finished?: Api.Finished;
  go: string;
  refuse: { [request in keyof Api.Requests]?: [status: number, sentence: string] };
};

const endOf = ({ began_at, took_ms }: Api.SavedCall) => new Date(Date.parse(began_at) + (took_ms ?? 0)).toISOString();

export async function fake(page: Page, given: Partial<Backend>) {
  const backend: Backend = {
    state: "signed_in",
    profiles: [],
    logins: [],
    calls: [],
    missing: 0,
    found: {},
    go: "http://localhost:4173/",
    refuse: {},
    ...structuredClone(given),
  };
  const found = (): Omit<Api.Checked, "url"> => ({
    needs: "nothing",
    why_no_page: null,
    callback: "http://localhost:4173/signed-in",
    help: null,
    reusable: [],
    tools: [],
    ...backend.found,
  });
  const requests: { request: string; query: string; body: unknown }[] = [];
  if (backend.state === "signed_in") {
    const localStorage = [{ name: "session", value: SECRET }];
    await page.context().setStorageState({ cookies: [], origins: [{ origin: "http://localhost:4173", localStorage }] });
  }

  const start = (id: number): Api.LoginInProfile => ({ login: id, tools_off: [] });

  const isProblem = ({ outcome }: Api.SavedCall) => outcome === "not_done" || outcome === "not_known";
  const newestEnd = () => backend.calls.map(endOf).sort().at(-1) ?? null;

  function answer(
    request: string,
    query: URLSearchParams,
    body: any,
    authorization?: string,
  ): [status: number, answer?: unknown] {
    const {
      name: known,
      path: [id, login],
    } = understand(request);
    const refused = backend.refuse[known];
    if (refused) return [refused[0], { error: refused[1] } satisfies Api.Refusal];
    const signedIn = backend.state === "signed_in" && authorization === `Bearer ${SECRET}`;
    if (known === "GET /api/state") {
      const state = backend.state === "signed_in" && !signedIn ? "signed_out" : backend.state;
      return [200, { state } satisfies Api.State];
    }
    if (known === "POST /api/password" || known === "POST /api/session") {
      backend.state = "signed_in";
      return [200, { secret: SECRET } satisfies Api.Session];
    }
    if (!signedIn) return [401, { error: "Sign in first." }];
    const profile = backend.profiles.find((profile) => profile.id === id);
    switch (known) {
      case "DELETE /api/apps/{id}":
        for (const profile of backend.profiles) profile.apps = profile.apps.filter((app) => app.id !== id);
        return [204];
      case "DELETE /api/session":
        backend.state = "signed_out";
        return [204];
      case "GET /api/profiles":
        return [200, backend.profiles];
      case "GET /api/calls": {
        const before = Number(query.get("before") ?? Infinity);
        const wanted = backend.calls.filter(
          (call) => call.id < before && (query.get("only_problems") === "false" || isProblem(call)),
        );
        const calls = wanted.toSorted((a, b) => b.id - a.id).slice(0, 100);
        const { missing } = backend;
        const has_older = wanted.length > calls.length;
        return [200, { calls, has_older, missing, newest_end: newestEnd() } satisfies Api.Calls];
      }
      case "GET /api/calls/news": {
        const since = query.get("since") ?? "";
        const problems = backend.calls.filter((call) => isProblem(call) && endOf(call) > since).length;
        return [200, { newest_end: newestEnd(), problems } satisfies Api.News];
      }
      case "GET /api/logins":
        return [200, backend.logins];
      case "PATCH /api/logins/{id}": {
        const { note, key, url } = body as Api.ChangedLogin;
        const changed = backend.logins.find((login) => login.id === Number(id))!;
        if (typeof note === "string") changed.note = note;
        if (key) changed.kind = "key";
        if (key || url) changed.problem = changed.reason = null;
        return [200, changed];
      }
      case "DELETE /api/logins/{id}":
        backend.logins = backend.logins.filter((login) => login.id !== Number(id));
        for (const one of backend.profiles) one.logins = one.logins.filter(({ login }) => login !== Number(id));
        return [204];
      case "PUT /api/profiles/{id}/logins": {
        const { logins } = body as Api.LoginsOfProfile;
        const before = profile!.logins;
        profile!.logins = logins.map((id) => before.find(({ login }) => login === id) ?? start(id));
        return [200, profile];
      }
      case "PUT /api/profiles/{id}/logins/{login}/tools": {
        const { on, off } = body as Api.Switches;
        const changed = profile!.logins.find((one) => one.login === Number(login))!;
        changed.tools_off = [...new Set([...changed.tools_off, ...off])].filter((tool) => !on.includes(tool)).sort();
        return [204];
      }
      case "POST /api/profiles": {
        const { name, logins } = body as Api.NewProfile;
        const made: Api.Profile = {
          id: name,
          name,
          url: `https://machine.example/p/${encodeURIComponent(name)}/mcp`,
          logins: logins.map(start),
          apps: [],
        };
        backend.profiles.push(made);
        return [201, made];
      }
      case "POST /api/logins/check":
        return [200, { ...found(), url: new URL((body as Api.Address).url).href } satisfies Api.Checked];
      case "POST /api/logins": {
        const { name, url, note, key, profiles } = body as Api.NewLogin;
        const made: Login = {
          id: Math.max(0, ...backend.logins.map(({ id }) => id)) + 1,
          name,
          server: new URL(url).origin,
          tools: found().tools ?? [],
          kind: key === undefined ? "open" : "key",
          note,
          account: null,
          own_client: false,
          permissions: [],
          problem: null,
          reason: null,
          tools_from: null,
        };
        backend.logins.push(made);
        for (const profile of backend.profiles) if (profiles.includes(profile.id)) profile.logins.push(start(made.id));
        return [201, made];
      }
      case "POST /api/sign-ins":
      case "POST /api/logins/{id}/sign-in":
        return [200, { go: backend.go } satisfies Api.SignInPage];
      case "POST /api/sign-ins/finish":
        return backend.finished
          ? [200, backend.finished]
          : [422, { error: "This sign-in isn't known anymore. Start it again." }];
      case "POST /api/sign-ins/{id}/keep": {
        const { name, account, tools } = backend.finished!;
        const kept: Api.Login = {
          id: Math.max(0, ...backend.logins.map(({ id }) => id)) + 1,
          name,
          server: "https://mail.example",
          kind: "sign_in",
          account,
          own_client: false,
          permissions: [],
          note: "",
          problem: null,
          reason: null,
          tools_from: null,
          tools: tools ?? [],
        };
        backend.logins.push(kept);
        return [201, kept];
      }
      case "GET /api/approval":
        return backend.approval
          ? [200, backend.approval]
          : [422, { error: "This isn't a request that an app can make." }];
      case "POST /api/approval":
        return [200, { go: backend.go } satisfies Api.Next];
    }
    throw new Error(`the stand-in doesn't know ${request}`);
  }

  await page.route("/api/**", async (route) => {
    const { pathname, search } = new URL(route.request().url());
    const request = `${route.request().method()} ${pathname}`;
    const body: unknown = route.request().postDataJSON();
    const headers = route.request().headers();
    if (body && headers["content-type"] !== "application/json") return route.fulfill({ status: 415 });
    requests.push({ request, query: search, body });
    const [status, json] = answer(request, new URLSearchParams(search), body, headers.authorization);
    await route.fulfill(json === undefined ? { status } : { status, json });
  });
  return Object.assign(backend, { requests });
}
