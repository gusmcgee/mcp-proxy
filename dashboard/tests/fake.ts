import type { Page } from "@playwright/test";
import type * as Api from "../src/api.gen";

/** What signing in returns. Without it, a request counts as signed out. */
export const SECRET = "made-up-secret";

type Backend = {
  state: Api.State["state"];
  profiles: Api.Profile[];
  /** What the approval page's address asks for. Without it, the address isn't a valid request. */
  approval?: Api.Approval;
  /** Where the browser goes after an answer. */
  go: string;
  /** Requests that are refused, such as `{"POST /api/session": [429, "Wait a minute."]}`. A test can change this at any time. */
  refuse: { [request in keyof Api.Requests]?: [status: number, sentence: string] };
};

/** Answers `/api` in the backend's place, as it would after these. Returns what it holds, which changes along with the page. */
export async function fake(page: Page, start: Partial<Backend>) {
  const backend: Backend = { state: "signed_in", profiles: [], go: "http://localhost:4173/", refuse: {}, ...start };
  const requests: { request: string; query: string; body: unknown }[] = [];
  if (backend.state === "signed_in") {
    const localStorage = [{ name: "session", value: SECRET }];
    await page.context().setStorageState({ cookies: [], origins: [{ origin: "http://localhost:4173", localStorage }] });
  }

  function answer(request: string, body: any, authorization?: string): [status: number, answer?: unknown] {
    const id = /^DELETE \/api\/apps\/([^/]+)$/.exec(request)?.[1];
    const refused = backend.refuse[id ? "DELETE /api/apps/{id}" : (request as keyof Backend["refuse"])];
    if (refused) return [refused[0], { error: refused[1] } satisfies Api.Refusal];
    const signedIn = backend.state === "signed_in" && authorization === `Bearer ${SECRET}`;
    if (request === "GET /api/state") {
      const state = backend.state === "signed_in" && !signedIn ? "signed_out" : backend.state;
      return [200, { state } satisfies Api.State];
    }
    if (request === "POST /api/password" || request === "POST /api/session") {
      backend.state = "signed_in";
      return [200, { secret: SECRET } satisfies Api.Session];
    }
    if (!signedIn) return [401, { error: "Sign in first." }];
    if (id) {
      for (const profile of backend.profiles) profile.apps = profile.apps.filter((app) => app.id !== decodeURIComponent(id));
      return [204];
    }
    switch (request) {
      case "DELETE /api/session":
        backend.state = "signed_out";
        return [204];
      case "GET /api/profiles":
        return [200, backend.profiles];
      case "POST /api/profiles": {
        const { name } = body as Api.NewProfile;
        const made: Api.Profile = { id: name, name, url: `https://machine.example/p/${encodeURIComponent(name)}/mcp`, servers: [], apps: [] };
        backend.profiles.push(made);
        return [201, made];
      }
      case "POST /api/servers": {
        const { profile, name, url } = body as Api.NewServer;
        backend.profiles.find(({ id }) => id === profile)!.servers.push({ name, url });
        return [201];
      }
      case "GET /api/approval":
        return backend.approval ? [200, backend.approval] : [422, { error: "This isn't a request that an app can make." }];
      case "POST /api/approval":
        return [200, { go: backend.go } satisfies Api.Next];
    }
    throw new Error(`nothing in the plan answers ${request}`);
  }

  await page.route("/api/**", async (route) => {
    const { pathname, search } = new URL(route.request().url());
    const request = `${route.request().method()} ${pathname}`;
    const body: unknown = route.request().postDataJSON();
    const headers = route.request().headers();
    // The backend refuses these too.
    if (body && headers["content-type"] !== "application/json") return route.fulfill({ status: 415 });
    requests.push({ request, query: search, body });
    const [status, json] = answer(request, body, headers.authorization);
    await route.fulfill(json === undefined ? { status } : { status, json });
  });
  return Object.assign(backend, { requests });
}
