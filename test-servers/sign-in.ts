import { createHash, generateKeyPairSync, randomBytes, sign } from "node:crypto";
import { createServer, type IncomingMessage, type ServerResponse } from "node:http";

export type Setting = {
  mcp: string;
  pages: string;
  password: string;
  appsRegisterThemselves: boolean;
  who: "IdToken" | "Userinfo" | "Nobody";
  renewalWorksOnce: boolean;
  sendsIssuer: boolean;
  canAskForTheAccount: boolean;
  anyoneListsTools: boolean;
  scopeForSend: string | null;
  givesSecrets?: boolean;
  onlyRegisteredScopes?: boolean;
  refusesToRegisterScope?: string | null;
};
type App = { callbacks: string[]; secret?: string; scopes?: string[] };
type SignIn = { account: string; app: string; scopes: string[]; ended?: boolean };
type Code = { signIn: SignIn; callback: string; challenge: string; nonce?: string; until: number; used?: boolean };
type Json = Record<string, unknown>;

const accounts = ["work", "home"];
const HOUR = 3600;
const { publicKey, privateKey } = generateKeyPairSync("rsa", { modulusLength: 2048 });

class Refused extends Error {
  error: string;
  status: number;
  constructor(error: string, status = 400) {
    super(error);
    this.error = error;
    this.status = status;
  }
}

export function signInPages(setting: Setting) {
  const { mcp, pages } = setting;
  const metadata = new URL("/.well-known/oauth-protected-resource/mcp", mcp).href;
  const knowsWho = setting.who !== "Nobody";
  const scopes = [
    "read",
    ...(setting.scopeForSend ? [setting.scopeForSend] : []),
    ...(knowsWho ? ["openid", "email", "offline_access"] : []),
  ];

  const apps = new Map<string, App>();
  const signedIn = new Map<string, string>();
  const codes = new Map<string, Code>();
  const access = new Map<string, { signIn: SignIn; until: number }>();
  const renewals = new Map<string, { signIn: SignIn; used?: boolean }>();
  const all = new Set<SignIn>();

  const visits: { path: string; grant: string | null }[] = [];
  let issuer = pages;
  let naming = 1;
  let later = 0;
  let refusesAnyAccess = false;
  let lie: {
    status?: number;
    challenge?: false;
    header?: string;
    moved?: string;
    resource?: Json;
    server?: Json;
    refusedScope?: string;
    scopeForSend?: string;
    numbersPerApp?: boolean;
    givesAccessAt?: string;
  } = {};
  let held: { wait: Promise<void>; release: () => void } | undefined;

  const now = () => Math.floor(Date.now() / 1000) + later;
  const secret = (kind: string) => `made-up-key-${kind}-${randomBytes(16).toString("hex")}`;
  const about = ({ account, app }: SignIn) => ({
    sub: lie.numbersPerApp ? `${account}-${naming}-${app}` : `${account}-${naming}`,
    email: `${account}@example.com`,
    email_verified: true,
  });
  const says = () => ({
    issuer,
    authorization_endpoint: `${pages}/authorize`,
    token_endpoint: `${pages}${lie.givesAccessAt ?? "/token"}`,
    ...(setting.appsRegisterThemselves && { registration_endpoint: `${pages}/register` }),
    ...(knowsWho && {
      userinfo_endpoint: `${pages}/userinfo`,
      jwks_uri: `${pages}/keys`,
      subject_types_supported: [lie.numbersPerApp ? "pairwise" : "public"],
      id_token_signing_alg_values_supported: ["RS256"],
    }),
    ...(setting.canAskForTheAccount && { prompt_values_supported: ["select_account"] }),
    ...(setting.sendsIssuer && { authorization_response_iss_parameter_supported: true }),
    scopes_supported: scopes,
    response_types_supported: ["code"],
    grant_types_supported: ["authorization_code", "refresh_token"],
    code_challenge_methods_supported: ["S256"],
    token_endpoint_auth_methods_supported:
      setting.appsRegisterThemselves && !setting.givesSecrets
        ? ["none"]
        : ["client_secret_post", "client_secret_basic"],
    ...lie.server,
  });

  function idToken(signIn: SignIn, nonce?: string) {
    const claims = { iss: issuer, aud: signIn.app, iat: now(), exp: now() + HOUR, nonce, ...about(signIn) };
    const parts = [{ alg: "RS256", kid: "one" }, claims]
      .map((part) => Buffer.from(JSON.stringify(part)).toString("base64url"))
      .join(".");
    return `${parts}.${sign("sha256", Buffer.from(parts), privateKey).toString("base64url")}`;
  }

  function register(app: Json) {
    const callbacks = app.redirect_uris;
    const fine = (callback: string) => {
      const url = URL.parse(callback);
      return (
        url?.protocol === "https:" ||
        (url?.protocol === "http:" && ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname))
      );
    };
    if (!Array.isArray(callbacks) || !callbacks.length || !callbacks.every(fine))
      throw new Refused("invalid_redirect_uri");
    const named = typeof app.scope === "string" ? app.scope.split(" ") : [];
    if (setting.refusesToRegisterScope && named.includes(setting.refusesToRegisterScope))
      throw new Refused("insufficient_scope", 403);
    const id = `app-${randomBytes(8).toString("hex")}`;
    const client_secret = setting.givesSecrets ? secret("client-secret") : undefined;
    apps.set(id, { callbacks, secret: client_secret, scopes: setting.onlyRegisteredScopes ? named : undefined });
    return {
      ...app,
      client_id: id,
      client_id_issued_at: now(),
      client_secret,
      token_endpoint_auth_method: client_secret ? app.token_endpoint_auth_method : "none",
    };
  }

  function back(asks: URLSearchParams, answer: Record<string, string>) {
    const to = new URL(asks.get("redirect_uri")!);
    if (asks.has("state")) answer = { ...answer, state: asks.get("state")! };
    if (setting.sendsIssuer) answer = { ...answer, iss: issuer };
    for (const [name, value] of Object.entries(answer)) to.searchParams.set(name, value);
    return to.href;
  }

  function wrong(asks: URLSearchParams) {
    if (asks.get("response_type") !== "code") return "unsupported_response_type";
    if (asks.get("code_challenge_method") !== "S256" || !/^[\w-]{43}$/.test(asks.get("code_challenge") ?? ""))
      return "invalid_request";
    if (asks.get("resource") !== mcp) return "invalid_target";
    const registered = apps.get(asks.get("client_id")!)?.scopes ?? scopes;
    const isRefused = (scope: string) =>
      !scopes.includes(scope) || !registered.includes(scope) || scope === lie.refusedScope;
    if (asked(asks).some(isRefused)) return "invalid_scope";
  }
  const asked = (asks: URLSearchParams) => (asks.get("scope") ?? "read").split(" ").filter(Boolean);

  function letIn(asks: URLSearchParams, account: string) {
    const signIn = { account, app: asks.get("client_id")!, scopes: asked(asks) };
    all.add(signIn);
    const code = secret("code");
    codes.set(code, {
      signIn,
      callback: asks.get("redirect_uri")!,
      challenge: asks.get("code_challenge")!,
      nonce: asks.get("nonce") ?? undefined,
      until: now() + 60,
    });
    return back(asks, { code });
  }

  function authorize(
    request: IncomingMessage,
    response: ServerResponse,
    asks: URLSearchParams,
    form?: URLSearchParams,
  ) {
    const show = (status: number, page: string) =>
      response
        .writeHead(status, { "content-type": "text/html" })
        .end(`<!doctype html><title>Test server</title><h1>Test server</h1>${page}`);
    const go = (location: string, headers = {}) => response.writeHead(303, { location, ...headers }).end();
    if (!apps.get(asks.get("client_id") ?? "")?.callbacks.includes(asks.get("redirect_uri") ?? "")) {
      return show(400, "<p>This app isn't known here, or it wants to go back to another address.");
    }
    const error = wrong(asks);
    if (error) return go(back(asks, { error }));
    const browser = request.headers.cookie?.match(/signed-in=(\w+)/)?.[1] ?? "";
    if (form) {
      const account = form.get("press")!;
      if (account === "no") return go(back(asks, { error: "access_denied" }));
      if (form.get("password") !== setting.password || !accounts.includes(account))
        return show(403, "<p>That's wrong.");
      const id = randomBytes(16).toString("hex");
      signedIn.set(id, account);
      return go(letIn(asks, account), { "set-cookie": `signed-in=${id}; HttpOnly; SameSite=Lax` });
    }
    const account = signedIn.get(browser);
    const choose = setting.canAskForTheAccount && asks.get("prompt")?.split(" ").includes("select_account");
    if (account && !choose) return go(letIn(asks, account));
    const buttons = accounts
      .map((name) => `<button name="press" value="${name}">Sign in as ${name}</button>`)
      .join(" ");
    show(
      200,
      `<form method="post"><label>Password <input name="password" type="password"></label> ${buttons}
      <button name="press" value="no">Say no</button></form>`,
    );
  }

  function token(request: IncomingMessage, form: URLSearchParams) {
    const basic = request.headers.authorization?.match(/^Basic (.+)$/)?.[1];
    const [id, password] = basic
      ? Buffer.from(basic, "base64").toString().split(":").map(decodeURIComponent)
      : [form.get("client_id") ?? "", form.get("client_secret") ?? undefined];
    const app = apps.get(id);
    const lacksId = setting.givesSecrets && !form.has("client_id");
    if (!app || app.secret !== password || lacksId) throw new Refused("invalid_client", 401);
    const grant = form.get("grant_type");
    if (grant !== "authorization_code" && grant !== "refresh_token") throw new Refused("unsupported_grant_type");
    if (form.get("resource") !== mcp) throw new Refused("invalid_target");

    if (grant === "authorization_code") {
      const code = codes.get(form.get("code") ?? "");
      if (!code || code.signIn.app !== id) throw new Refused("invalid_grant");
      if (code.used) code.signIn.ended = true;
      code.used = true;
      const challenge = createHash("sha256")
        .update(form.get("code_verifier") ?? "")
        .digest("base64url");
      if (
        code.signIn.ended ||
        code.until < now() ||
        code.callback !== form.get("redirect_uri") ||
        code.challenge !== challenge
      ) {
        throw new Refused("invalid_grant");
      }
      return give(code.signIn, true, code.nonce);
    }
    const renewal = renewals.get(form.get("refresh_token") ?? "");
    if (!renewal || renewal.signIn.app !== id) throw new Refused("invalid_grant");
    if (renewal.used) renewal.signIn.ended = true;
    if (renewal.signIn.ended) throw new Refused("invalid_grant");
    renewal.used = setting.renewalWorksOnce;
    return give(renewal.signIn, setting.renewalWorksOnce);
  }

  function give(signIn: SignIn, renewable: boolean, nonce?: string) {
    const token = secret("access");
    access.set(token, { signIn, until: now() + HOUR });
    const refresh_token =
      renewable && (!knowsWho || signIn.scopes.includes("offline_access")) ? secret("renewal") : undefined;
    if (refresh_token) renewals.set(refresh_token, { signIn });
    const id_token = setting.who === "IdToken" && signIn.scopes.includes("openid") ? idToken(signIn, nonce) : undefined;
    return {
      access_token: token,
      token_type: "Bearer",
      expires_in: HOUR,
      scope: signIn.scopes.join(" "),
      refresh_token,
      id_token,
    };
  }

  function signInOf(token: string) {
    const found = access.get(token);
    return found && !refusesAnyAccess && !found.signIn.ended && found.until > now() ? found.signIn : undefined;
  }

  const server = createServer(async (request, response) => {
    const url = new URL(request.url!, pages);
    if (issuer !== pages) url.pathname = url.pathname.replace(/\/moved$/, "");
    if (lie.givesAccessAt) {
      if (url.pathname === "/token") return response.writeHead(404).end();
      if (url.pathname === lie.givesAccessAt) url.pathname = "/token";
    }
    const body = Buffer.concat(await request.toArray()).toString();
    const form = new URLSearchParams(body);
    const grant = url.pathname === "/token" ? form.get("grant_type") : null;
    visits.push({ path: url.pathname, grant });
    const answer = (status: number, content: unknown) =>
      response
        .writeHead(status, { "content-type": "application/json", "cache-control": "no-store" })
        .end(JSON.stringify(content));
    try {
      switch (`${request.method} ${url.pathname}`) {
        case "GET /.well-known/oauth-authorization-server":
        case "GET /.well-known/openid-configuration":
          if (url.pathname.endsWith("openid-configuration") && !knowsWho) break;
          return lie.moved ? response.writeHead(307, { location: lie.moved }).end() : answer(200, says());
        case "GET /keys":
          return answer(200, {
            keys: [{ ...publicKey.export({ format: "jwk" }), kid: "one", alg: "RS256", use: "sig" }],
          });
        case "POST /register":
          if (!setting.appsRegisterThemselves) break;
          return answer(201, register(JSON.parse(body)));
        case "GET /authorize":
          return authorize(request, response, url.searchParams);
        case "POST /authorize":
          return authorize(request, response, url.searchParams, form);
        case "GET /sign-out":
          signedIn.clear();
          return response.end("Signed out");
        case "POST /token":
          if (grant === "refresh_token") await held?.wait;
          return answer(200, token(request, form));
        case "GET /userinfo": {
          const signIn = signInOf(request.headers.authorization?.replace(/^Bearer /, "") ?? "");
          if (!knowsWho) break;
          return signIn?.scopes.includes("openid") ? answer(200, about(signIn)) : answer(401, {});
        }
      }
      answer(404, {});
    } catch (error) {
      if (!(error instanceof Refused)) throw error;
      answer(error.status, { error: error.error });
    }
  });

  return {
    server,
    anyoneListsTools: setting.anyoneListsTools,
    signInOf,
    metadata: () => ({
      resource: mcp,
      authorization_servers: [issuer],
      scopes_supported: ["read"],
      bearer_methods_supported: ["header"],
      ...lie.resource,
    }),
    challenge: (missing?: string) =>
      lie.challenge === false
        ? undefined
        : {
            "www-authenticate": `Bearer resource_metadata="${lie.header ?? metadata}"${missing ? `, error="insufficient_scope", scope="${missing}"` : ""}`,
          },
    missing: (signIn: SignIn, tool?: string) => {
      const needed = lie.scopeForSend ?? setting.scopeForSend;
      return tool === "send" && needed && !signIn.scopes.includes(needed) ? needed : undefined;
    },
    visits: () => visits,
    status: () => lie.status,
    changes: {
      "/enter-app": ({ id, secret, callback }: { id: string; secret: string; callback: string }) =>
        void apps.set(id, { secret, callbacks: [callback] }),
      "/change-client-secret": ({ id, secret }: { id: string; secret: string }) => void (apps.get(id)!.secret = secret),
      "/name-accounts-anew": () => {
        issuer = `${pages}/moved`;
        naming += 1;
      },
      "/wait": (seconds: number) => void (later += seconds),
      "/refuse": (refuse: boolean) => void (refusesAnyAccess = refuse),
      "/end": (account: string) =>
        all.forEach((signIn) => {
          signIn.ended ||= signIn.account === account;
        }),
      "/hold": (hold: boolean) => {
        held?.release();
        held = undefined;
        if (!hold) return;
        const { promise, resolve } = Promise.withResolvers<void>();
        held = { wait: promise, release: resolve };
      },
      "/lie": (change: typeof lie) => void (lie = change),
    } as Record<string, (change: any) => void>,
  };
}

export type SignInPages = ReturnType<typeof signInPages>;
