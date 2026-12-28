# Thin Version Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: use `executing-plans`. Build one task, open its pull request, and stop. `CLAUDE.md`, "Working alone", comes before the skill. Don't tick the boxes.

**Goal:** You open the dashboard with a password, add a server by its URL, and Claude Code and Codex sign in through your browser. A server's question reaches the app that asked.

**Architecture:** The backend gets a second port that serves only `/api`, for the dashboard. The dashboard is a container of its own: Caddy, which serves built pages and forwards `/api`. App sign-in is `oauth-provider`, behind one module of ours. Approval prompts are translated inside the call that caused them. Tasks 1 to 3 put every seam in place, and then seven tasks can be built at once, because each has its own files.

**Tech Stack:** Rust 1.100.1, axum 0.8, rmcp 3.17.0, oauth-provider 0.1.4, utoipa 6, argon2 0.6. Node 26 for building, React 19, Vite 8, TypeScript 5.9, TanStack Router and Query, Tailwind 4, shadcn/ui on Base UI, Playwright 1.66. Caddy 2.

**Spec:** `docs/design.md`: "Step 2" under Examples, "Connecting apps", "Approval prompts", "Dashboard", "Running it", "Known traps" and row 2 of "Build order".

## Global Constraints

- The ten tests for step 2 in `backend/tests/examples.rs` say when this works. Don't edit that file. What they expect from the programs is at the top of `backend/tests/common/mod.rs`, and what they look for on the pages is under "Pages" below.
- `rmcp`, `oauth-provider`, `oauth-provider-axum`, `oauth-provider-mcp` and `oauth-provider-postgres` are pinned exactly. So is every npm package.
- Nothing is written for a particular service. A server that needs a sign-in is refused with a reason.
- Not in this step: logins with keys on the dashboard, tool switches, activity, server states, named keys on the dashboard, old-only servers, progress messages and time limits for calls. `seed` and its app keys stay as they are.
- An app's access never reaches a server, and never appears in a log, an error or an answer. Neither do codes, passwords and session cookies. Only hashes are stored.
- **Whose file it is:** Tasks 1 to 3 create every file that two later tasks would otherwise both change. After them, a file belongs to the one task that lists it. The exception is a `mod` line in `backend/src/lib.rs`, `backend/src/store.rs` or `backend/tests/common/mod.rs`, where several tasks add one. If you need a change in someone else's file, message that thread.
- The store's new parts are files with their own `impl Store`, and each migration is a new file.
- Task 1 also adds every crate that this step needs, except the four `oauth-provider` ones and `chrono`, which come with Task 7. Nobody else changes `Cargo.toml` or `Cargo.lock`.
- Times are `time::OffsetDateTime`. Only `access.rs` touches `chrono`, because `oauth-provider` wants it.
- When an example passes, the test run says so. Whoever's pull request makes it pass takes it off `backend/not-built-yet.txt`, also if it belongs to another issue.
- Light mode uses teal `#00745d`, because `#008066` is too faint for small text.

## What the parts agree on

### Settings

| Setting | Example | Meaning |
|---|---|---|
| `LISTEN` | `0.0.0.0:8000` | For apps: `/p/ID/mcp`, `/health`, `/.well-known/…`, and the sign-in's token, registration and revocation endpoints |
| `LISTEN_DASHBOARD` | `0.0.0.0:8001` | `/api/…`, for the dashboard's web server only |
| `PUBLIC_ADDRESS` | `https://machine.example` | What apps use, without a path. Also the sign-in's issuer. Changing it ends every app's access |
| `DASHBOARD_PORT` | `8443`, also if unset | The dashboard's address is `PUBLIC_ADDRESS` with this port |
| `TEST_CLOCK` | a file's path | Only in debug builds. Holds the seconds to add to the time, read at every use |

A profile's URL is `PUBLIC_ADDRESS/p/ID/mcp`. The ID is random, 22 letters and digits. Requests on `LISTEN` for another host name, or with an `Origin` header, are refused.

### `/api`

JSON both ways. An error has a fitting status and `{"error": "A sentence for the person."}`. Everything but the first three needs the session cookie, else 401. A change whose `Origin` isn't the dashboard's address gets 403.

| Request | Body | Answer |
|---|---|---|
| `GET /api/state` | | `{"state": "first_visit" \| "signed_out" \| "signed_in"}` |
| `POST /api/password` | `{code, password}` | 204 and the cookie. 403 for a wrong or used code. 422 for a password under 8 characters |
| `POST /api/session` | `{password}` | 204 and the cookie. 403 if it's wrong. 429 after five wrong ones in a minute, until the minute is over |
| `DELETE /api/session` | | 204 |
| `GET /api/profiles` | | `[{id, name, url, servers: [{name, url}], apps: [{id, name, connected_at, last_used_at}]}]`. Doesn't contact any server |
| `POST /api/profiles` | `{name}` | 201 and the profile. 422 if the name is empty, over 60 characters or taken |
| `POST /api/servers` | `{url, name, profile}`, where `profile` is an ID | 201. 422 with the reason if it can't be used |
| `DELETE /api/apps/{id}` | | 204, also if it's already gone |
| `GET /api/approval?…` | the query that the app opened the page with | `{app, profile, servers: [name], returns_to}`. 422 if it isn't a valid request |
| `POST /api/approval` | `{query, approve}` | `{go}`, the address where the browser goes next |

The cookie is `__Host-session`: `Secure; HttpOnly; SameSite=Lax; Path=/`. A session ends 30 days after its last use.

A server is refused with a whole sentence that contains one of these: `can't be reached` (nothing answers), `isn't an MCP server` (something else answers), `needs a sign-in` (401), `localhost` (`localhost`, a loopback or unspecified address, or a name that leads to one; nothing is sent there, now or in a later call), `isn't a web address` (not http or https), `already` (the name is taken), `lowercase` (the name isn't a valid label).

### Pages

The dashboard's image serves the pages, forwards `/api/*`, and reads `LISTEN` (`:8080` if unset) and `BACKEND` (`backend:8001` if unset). Tests find things by these names, which are what people see:

- **First visit:** fields `One-time code` and `New password`, button `Set password`.
- **Signed out,** at every address: field `Password`, button `Sign in`. Afterwards the page that was asked for shows.
- **Signed in:** button `Sign out` on every page.
- **`/`:** field `Profile name`, button `Make profile`. Fields `Server URL`, `Name` and `Profile` (a list), button `Add server`. Each profile is a region named after it, with its URL as text, its servers' names, and each app as a list item with a button `Remove`, which works at once.
- **`/approve`:** the app's name, the profile's name, its servers, where the browser goes afterwards, and that the app chose its own name. Buttons `Approve` and `Decline`.
- Every error is in an element with the role `alert`.

## Review Focus

1. **The app restarts while a page is open.** On the first visit the code in the log is new, so the old one is refused with "Look for the newest one in the log". On the home page, the next change works without signing in again. Tasks 4 and 6.
2. **A server goes away after it was added.** The home page still loads at once, and the profile's other servers still work. Tasks 5 and 6.
3. **Claude Code on two computers.** Both are listed with their dates, and removing one leaves the other working. Tasks 6 and 7.
4. **The approval page is stale:** the profile is gone, the page was reloaded after approving, or the link was cut. It says what's wrong and what to do in the app, never a blank page. Tasks 7 and 8.
5. **The backend restarts while Codex is open.** Its next call works, with a session it opened before the restart. Task 9.

## Issues

| Issue | Tasks | Examples | Blocked by |
|---|---|---|---|
| The backend and the dashboard have a place to build in | 1, 2, 3 | none | |
| I set a password and add servers on the dashboard | 4, 5, 6 | `the_first_visit_sets_the_password`, `a_server_that_cant_be_used_says_why` | the first |
| Claude Code and Codex sign in through my browser | 7, 8 | `the_dashboard_needs_the_password`, `a_server_is_added_by_its_url`, `an_app_signs_in_through_the_browser`, `an_app_stays_signed_in`, `an_app_only_gets_its_profile`, `a_removed_app_is_cut_off` | the first |
| A server's question reaches the app that asked | 9 | `a_prompt_waits_for_my_answer`, `a_declined_prompt_does_nothing` | the first |
| One command starts the whole app | 10 | none | the first |
| A reviewer looks at each change in a browser | 11 | none | the second and "One command" |

What each task really needs:

```mermaid
flowchart LR
  T1["1 Seams"] --> T2["2 /api types"]
  T3["3 Empty dashboard"]
  T1 --> T9["9 Prompts"]
  T2 --> T4["4 Password"] & T5["5 Servers"] & T7["7 App access"]
  T3 --> T6["6 Sign-in and home"] & T8["8 Approval page"]
  T2 & T3 --> T10["10 One command"]
  T4 & T6 & T10 --> T11["11 Browser reviewer"]
```

Tasks 1 and 3 start side by side. One thread builds 1 and then 2, because 2 is small and uses what 1 makes. Task 11 starts as soon as 4, 6 and 10 have merged, so it can look at the approval page too. Task 7 can be built at once, but merges only after Gus's yes, which it explains. An issue's last example may need another issue's pages, and then it passes in whichever pull request comes last.

---

### Task 1: The seams

Moves code and adds empty places. The app does the same as before, except that it needs `PUBLIC_ADDRESS` and answers only to that name.

**Files:**
- Modify: `backend/Cargo.toml`, `backend/Cargo.lock`, `backend/src/{lib,main,settings,http,proxy}.rs`, `backend/planted-bugs/*.patch`, `compose.yaml`, `test-servers/try.py`, and `README.md` if the address it prints changes
- Create: `backend/src/{clock,callers,upstream,access,prompts,sessions}.rs`, `backend/src/api/{mod,password,profiles,apps}.rs`
- Test: `backend/tests/addresses.rs`

**Interfaces, for every later task:**

```rust
// settings.rs. `Settings` keeps its two fields for `seed`.
#[derive(Clone)]
pub struct Addresses { pub public: String, pub dashboard: String, pub name: String }  // two origins without a slash at the end, and the host name
impl Addresses {
    pub fn new(public: &str, dashboard_port: u16) -> anyhow::Result<Self>;
    pub fn read() -> anyhow::Result<Self>;      // refuses a path, a query, a user name, and http on any host but localhost
    pub fn profile(&self, id: &str) -> String;  // PUBLIC_ADDRESS/p/ID/mcp
}

// clock.rs
pub fn now() -> time::OffsetDateTime;  // the only place that asks for the time

// callers.rs, moved out of http.rs. Task 7's.
#[derive(Clone, PartialEq)] pub struct Caller(pub String);  // here `key-` and the key's hash in hex
pub async fn check(State<Arc<App>>, …) -> Response;         // puts `Profile` and `Caller` on each request

// upstream.rs, moved out of proxy.rs with the sentences for what went wrong. Task 5's.
pub fn client() -> anyhow::Result<reqwest::Client>;  // made once, for `App`
pub async fn connect(client: &reqwest::Client, login: &Login) -> Result<Connection, ErrorData>;
pub async fn list(client: &reqwest::Client, login: &Login) -> Result<Vec<Tool>, ErrorData>;

// prompts.rs. Task 9's. `call` holds what `call_tool` does today after `route`.
pub fn capabilities() -> ClientCapabilities;  // what `connect` tells a server. Empty for now
pub async fn call(client: &reqwest::Client, login: &Login, tool: String, request: CallToolRequestParams, context: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData>;

// sessions.rs. Task 9's. The service behind the profile URLs, with its settings, moved out of http.rs.
pub fn service(app: &Arc<App>) -> axum::Router<Arc<App>>;

// access.rs. Task 7's. `http.rs` merges its routes.
pub struct Access;
impl Access { pub fn new(store: &Store, addresses: &Addresses) -> anyhow::Result<Self>; }
pub fn routes(app: &Arc<App>) -> axum::Router<Arc<App>>;  // empty for now

// api/mod.rs
pub struct App { pub store: Store, pub client: reqwest::Client, pub addresses: Addresses, pub access: Access, pub password: password::Password }
pub fn router(app: Arc<App>) -> axum::Router;  // empty for now
// api/password.rs. Task 4's.
pub struct Password;
impl Password { pub async fn start(store: &Store) -> anyhow::Result<Self>; }  // Task 4 logs the code here

// In each of access.rs, sessions.rs and api/password.rs. main.rs calls them once a day, and one that fails is logged.
pub async fn tidy(app: &App) -> anyhow::Result<()>;
```

New crates: `argon2` 0.6.0, `async-trait` 0.1, `getrandom` 0.4.4, `time` 0.3 with `serde-well-known`, `url` 2.5.9, `utoipa` 6.0.0 with `time`, `utoipa-axum` 0.3.0, and `tower` for tests only. `sqlx` gets its feature `time`, `rmcp` gets `elicitation`, and `axum` gets `macros`.

- [ ] **Step 1: Failing tests** in `tests/addresses.rs`:
  - `only_the_public_name_is_answered`: a call with the right key and `Host: other.example` is refused, and nothing reaches the server. With the public name it works.
  - `a_wrong_address_stops_the_start`: `PUBLIC_ADDRESS` with a path, with a user name, with `ftp`, and with `http://machine.example` each stop the program with a sentence that names the setting.
- [ ] **Step 2: Run them, and see them fail.** `cargo test --test addresses`
- [ ] **Step 3: Build it.** Move first, in a commit of its own that changes no behavior. The patches in `backend/planted-bugs/` move along with the code that they change. Both ports are open before "listening on" is logged.
  - The check of the name, and of `Origin`, sits in front of everything on `LISTEN`, so it covers the sign-in's endpoints too. It was tried with Claude Code and Codex: neither sends an `Origin`. `/health` is also asked for on `127.0.0.1`, by the container's own check.
  - `rmcp` has its own list, which holds only `localhost`. Give it the public name with `with_allowed_hosts`.
  - Reading `TEST_CLOCK` is under `#[cfg(debug_assertions)]`. Check by hand that `strings target/release/backend` doesn't contain `TEST_CLOCK`.
  - `compose.yaml` passes `PUBLIC_ADDRESS`, `DASHBOARD_PORT` and `LISTEN_DASHBOARD`. `try.py` sets `http://localhost:8811`, and prints that instead of `127.0.0.1`.
- [ ] **Step 4: Run everything.** `python3 pipeline/check_all.py`. Expected: all pass, with step 2's ten examples still on the list.
- [ ] **Step 5: Commit, and open two pull requests:** first the move, then the rest. Together they're over 500 lines.

### Task 2: Types for the dashboard

**Files:**
- Modify: `backend/src/api/{mod,password,profiles,apps}.rs`
- Create: `backend/src/bin/openapi.rs`, `backend/tests/common/api.rs`
- Test: `backend/tests/api.rs`

**Interfaces, for Tasks 3 to 8 and 10:**

```rust
// api/mod.rs
pub type Shared = axum::extract::State<Arc<App>>;
pub struct Problem(pub StatusCode, pub String);  // answers as {"error": …}
pub struct Body<T>(pub T);  // use it instead of axum's `Json`. A wrong body gets {"error": …}, without what was sent
pub fn description() -> utoipa::openapi::OpenApi;
// Each of api/password.rs, api/profiles.rs and api/apps.rs. The last two are behind `password::signed_in`.
pub fn routes() -> utoipa_axum::router::OpenApiRouter<Arc<App>>;
// api/apps.rs. `GET /api/profiles` asks it for each profile's apps, so Task 7 only changes this file. Empty for now.
pub async fn of_profile(app: &App, profile: &str) -> anyhow::Result<Vec<ConnectedApp>>;
```

The types have the names `State`, `NewPassword`, `SignIn`, `Profile`, `Server`, `ConnectedApp`, `NewProfile`, `NewServer`, `Approval`, `Answer` and `Next`, with exactly the fields in the table above.

- [ ] **Step 1: Failing tests,** with a new helper `Proxy::api(&self, method, path, body) -> Reply`, with the method in capitals, that talks to `LISTEN_DASHBOARD` itself:
  - `every_request_is_described_once`: runs `openapi`. Each request in the table is there, with an operation ID that no other has.
  - `changes_from_other_pages_are_refused`: with a missing, a foreign, a `null` and a look-alike `Origin` (`http://localhost:PORT.example`), each `POST` and `DELETE` gets 403.
  - `apps_cant_reach_the_dashboards_part`: `/api/state` on the apps' port is 404, and `/p/ID/mcp` on the other is 404.
- [ ] **Step 2: Run them, and see them fail.** `cargo test --test api`
- [ ] **Step 3: Build it.** All handlers exist with their types and answer 501 through `Problem`. `signed_in` lets nobody through yet. `openapi` prints the description without needing settings or a database. Every answer has `Cache-Control: no-store`.
- [ ] **Step 4: Run everything, commit, and open the pull request.**

### Task 3: An empty dashboard that builds, is checked and has its look

**Files:**
- Create in `dashboard/`: `package.json`, `package-lock.json`, `tsconfig.json`, `vite.config.ts`, `.oxlintrc.json`, `playwright.config.ts`, `index.html`, `Dockerfile`, `Caddyfile`, `.dockerignore`, `src/main.tsx`, `src/index.css`, `src/api.ts`, `src/api.gen.ts`, `src/routes/__root.tsx`, `src/routes/index.tsx`, `src/routeTree.gen.ts`, `types.sh`
- Create: `docs/mockup/*.png`, pictures of the accepted mockup with made-up names
- Modify: `pipeline/checks.json`, `pipeline/config.json`, `CLAUDE.md`, `.gitignore`
- Test: `dashboard/tests/page.spec.ts`

It changes protected files, so it waits for Gus's button. Everything protected in this step goes in here or in Task 11.

**Interfaces:**
- Produces: `api`, an `openapi-fetch` client in `src/api.ts`, and `queryClient` beside it. `api` throws `Refused`, an `Error` with the server's sentence and its `status`, so a 401 can be told apart. Without a backend it throws a plain `Error`: "The proxy doesn't answer. Try again in a moment." `src/routes/` is generated into `routeTree.gen.ts`. `npm run check` runs everything below. `tests/fake.ts` answers `/api` inside Playwright: `fake(page, {state, profiles, …})`, typed by `api.gen.ts`, so a page can be built before its backend. It returns the backend it plays, which a test can change: `refuse: {"POST /api/session": [429, "…"]}`, and `requests` for what was sent.
- It can be built before Task 2 has merged. Then `api.gen.ts` comes from that branch, and this pull request waits for it.

- [ ] **Step 1: The project.** Versions that were tried together: react and react-dom 19.3.1, vite 8.4.6, @vitejs/plugin-react 6.4.0, typescript 5.9.3 (openapi-typescript 7.13.0 breaks on 7), @tanstack/react-router 1.172.1, router-plugin 1.170.3, router-cli 1.168.4, react-query 5.109.0, tailwindcss and @tailwindcss/vite 4.3.5, @base-ui/react 1.10.0, openapi-fetch 0.17.0, oxlint 1.99.0, oxlint-tsgolint 7.1.2000, @playwright/test 1.66.1, @axe-core/playwright 4.14.1. No shadcn component yet.
- [ ] **Step 2: `npm run check`,** also in `pipeline/checks.json` as "dashboard": `npm ci`, `./types.sh --check`, `tsr generate` and no difference in Git, `tsc`, `oxlint --deny-warnings`, then `playwright install --only-shell chromium`, which is skipped where `PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD` is set, and `playwright test`. `types.sh` writes `api.gen.ts` from `cargo run --quiet --locked --bin openapi`, and with `--check` it only compares.
  - The page tests run against the real image, read-only and without capabilities, so every page is tested under its security policy.
  - oxlint: plugins `react`, `jsx-a11y` and `typescript`, `correctness` as errors, and `typeAware`, which finds a forgotten `await`.
- [ ] **Step 3: A failing test,** `page.spec.ts`, in light and in dark: `/` shows the heading `mcp-proxy`, axe finds nothing, and there are no messages in the browser's console.
- [ ] **Step 4: The look.** Colors and fonts from the design as Tailwind theme values, following the system through `prefers-color-scheme`. The colors have shadcn's names, plus `live` and `problem`, so its components fit. Fonts come from `@fontsource`, not from another website.
- [ ] **Step 5: The image.** Build stage `node:26-alpine@sha256:5f34ae846dc28d3666d2929d94301a3cf79ca946c36f467525ee869dfb171e33`, with the certificate secret `ca` and the `HTTPS_PROXY` argument like `test-servers/Dockerfile`. Then `caddy:2-alpine@sha256:003a97808e781aa9f7e75cc2f43d34d461099031faf5e20faefb9f61126836f0` as user 65532.
  - Its address is `{$LISTEN}` with only a port. With a host in it, Caddy answers other names with an empty page.
  - Pages have a strict `Content-Security-Policy`, with nothing from elsewhere, no inline scripts and `frame-ancestors 'none'`. That needs `build.assetsInlineLimit: 0`.
  - An approval link has a secret in its address, so the log leaves out addresses and headers, and `Referrer-Policy` is `no-referrer`.
- [ ] **Step 6: The pipeline.** Add `src/api.gen.ts` and `src/routeTree.gen.ts` to `generated`, because the check now proves what's in them. Not `*.gen.ts`, which would hide any other file with that ending from the reviewers. Add `dashboard/` to the image check in `.github` if there is one by then.
- [ ] **Step 7: `CLAUDE.md`,** one line under "Superpowers": the guides for TanStack Router are in `dashboard/node_modules/@tanstack/{react-router,router-core,router-plugin}/skills/` and match the installed version.
- [ ] **Step 8: Run everything, commit, and open the pull request.**

### Task 4: The password and the session

**Files:**
- Modify: `backend/src/api/password.rs`, `backend/src/main.rs` (the command)
- Create: `backend/src/store/dashboard.rs`, `backend/migrations/20261229100000_dashboard.sql`, `backend/tests/common/session.rs`
- Test: `backend/tests/password.rs`

**Interfaces:**
- Consumes: `App`, `Problem`, `routes()`, `clock::now()`.
- Produces: `signed_in`, the one check for the dashboard and the approval page. In the tests, `Proxy::signed_in(&self) -> Session`, with `Session::api(method, path, body) -> Reply`, for Tasks 5 and 7.

The migration adds `dashboard (only boolean primary key default true check (only), code bytea, password text)` with its one row, and `sessions (hash bytea primary key, last_used_at timestamptz not null)`.

- [ ] **Step 1: Failing tests:**
  - `a_code_works_once`: a wrong code, the right one, the right one again. Then 20 requests at once with the right code on a new database: one gets 204, and the others 403.
  - `a_restart_makes_a_new_code`: before a password is set, the old code gets 403 and its message contains `newest`. Afterwards no code is logged at all.
  - `only_the_password_opens_it`: 50 random changes to the password, each on a new minute of `TEST_CLOCK`, get 403. The right one gets 204.
  - `guessing_is_slowed_down`: five wrong ones, then also the right one gets 429. A minute later it works.
  - `a_session_ends`: after signing out, after 30 days without use, and with one letter of the cookie changed, everything behind it is 401. After 29 days with one use in between, it works.
  - `every_other_request_needs_it`: goes through the description from `openapi`, so a request added later is covered: without a cookie, each but the first three is 401.
  - `a_forgotten_password_can_be_set_again`: `backend reset-password` prints a new code. The old password and every session stop at once, also in the backend that's running, and the code sets a new one. Apps keep their access.
  - `nothing_readable_is_stored`: the database and the logs hold neither the password nor the cookie's value.
- [ ] **Step 2: Run them.** Expected: failures with 501.
- [ ] **Step 3: Build it.** The code is 20 random letters and digits. It's logged after the ports are open, and only its SHA-256 is stored. The password is stored with Argon2id, the crate's default settings, on a blocking thread. The cookie holds 32 random bytes, and Postgres their SHA-256. Setting it is one `update` that needs the right code and takes it away, so two at once can't both win. The design asks for the command under "Safety".
- [ ] **Step 4: Run everything, commit, and open the pull request.**

### Task 5: Profiles and servers

**Files:**
- Modify: `backend/src/api/profiles.rs`, `backend/src/store.rs`, `backend/src/upstream.rs`
- Create: `backend/src/check.rs`, `backend/src/store/profiles.rs`, `backend/migrations/20261229110000_names.sql`
- Test: `backend/tests/profiles.rs`

**Interfaces:**
- Consumes: `App`, `Problem`, and `Session` from Task 4. Until that merges, test `check.rs` and the store directly.
- Produces: `Login.key: Option<SecretString>`, and `Store::profile(&self, id: &str) -> anyhow::Result<Option<Profile>>` with `Profile { id, name, servers: Vec<(String, String)> }`, which Task 7 uses.

```rust
// check.rs. The error is the sentence for the person.
pub async fn usable(client: &reqwest::Client, url: &str) -> Result<url::Url, String>;
```

The migration adds `name text` to `profiles`, unique where it's set, and lets `logins.key_encrypted` be null: a server without a sign-in. A profile that `seed` made has no name and shows its ID.

- [ ] **Step 1: Failing tests:**
  - `a_name_cant_lead_to_localhost_later`: `upstream`'s resolver, given a name that first leads to another address and then to `127.0.0.1`, refuses it the second time. And from outside: a login that `seed` stored with `http://localhost:PORT/mcp` fails, and the listener there sees no connection.
  - `localhost_is_refused_in_every_form`: the forms in `a_server_that_cant_be_used_says_why`, and 50 random addresses in `127.0.0.0/8`, written as four numbers, as one number and as IPv6. A listener on that port sees no connection.
  - `each_reason_is_named`: a server that answers 401, 403, 404, HTML, a redirect to `localhost`, half an answer, and nothing for 11 seconds.
  - `a_server_without_a_sign_in_gets_no_key`: its record shows no `Authorization` header, also when the app sent one.
  - `names_follow_the_rules`: random names against the rule for labels in the design. A taken one says `already`.
  - `two_profiles_can_be_filled_at_once`: 20 servers added at the same time each end up in the profile that was named, and nowhere else.
  - `a_dead_server_doesnt_slow_the_page`: with one server stopped, `GET /api/profiles` answers within a second.
- [ ] **Step 2: Run them, and see them fail.**
- [ ] **Step 3: Build it.** The check has to hold at each connection, not only when a server is added, because a name can lead somewhere else later. So `upstream::client`, which every call and the check use, gets a resolver of ours:
  - It looks the name up and refuses it if any of its addresses is loopback or unspecified, also when written as IPv6. The client connects to the addresses that were checked, so there's no second look-up in between.
  - An address made of numbers skips the resolver. It can't change later, so `usable` checks it once. The step 1 tests rely on that: they store `127.0.0.1` with `seed`.
  - A redirect to another server is already refused. Leave that, the certificates and the connections as they are.

  Then `usable` lists the tools within 10 seconds. Save the server and its place in the profile in one transaction, then the tools' names with `save_tools`.
- [ ] **Step 4: Run everything, commit, and open the pull request.**

### Task 6: The sign-in page and the home page

**Files:**
- Create: `dashboard/src/sign-in.tsx`, `dashboard/src/home/{profiles,add-server,make-profile}.tsx`, `dashboard/src/components/ui/*`
- Modify: `dashboard/src/routes/__root.tsx`, `dashboard/src/routes/index.tsx`, `dashboard/src/index.css`
- Test: `dashboard/tests/sign-in.spec.ts`, `dashboard/tests/home.spec.ts`

**Interfaces:**
- Consumes: `api`, `queryClient` and `fake()` from Task 3.
- Produces: the root route asks for `/api/state` before any page and shows the first visit or the sign-in in its place, with the address unchanged. Task 8's page relies on that.

**Two threads build the home page at the same time,** one with shadcn's own skill and one without, each on its own branch. Both follow this task. The thread with the skill adds it on its branch only, with the version pinned to 4.24.1 instead of `latest`, and leaves out the part about community registries. Neither merges until the coordinator has picked one. The sign-in page goes first, in its own pull request from one of the two.

- [ ] **Step 1: Failing tests,** with `fake()`, in light and in dark, each with axe at the end:
  - Sign-in: the first visit, a wrong code, a short password, a wrong password, too many tries. After signing in at `/approve?x=1`, the address is still that. If any request answers 401 later, the sign-in shows, and what was typed in a form is still there afterwards.
  - Home: with nothing added yet, it says the three first steps. A new profile and a new server show without reloading. While a server is checked, the button can't be pressed again and says so. An error stays next to its form, and the form keeps what was typed. An app shows its name, when it was connected and when it was last used. `Remove` takes away the right one of two with the same name. `Sign out` shows the sign-in. A profile's URL has a button that copies it. A name of 60 characters and 30 servers don't break the page at 1280 and at 390 pixels.
- [ ] **Step 2: Run them, and see them fail.**
- [ ] **Step 3: Build it.** Look at `docs/mockup/` first. It's a starting point for the look, and this page has far less on it. Copy in only the shadcn components that the page uses, and delete the styles they don't need. Base UI needs `<CSPProvider disableStyleElements>`.
- [ ] **Step 4: Look at it.** Take screenshots at both sizes in light and dark, and put them in the pull request's description.
- [ ] **Step 5: Run everything, commit, and open the pull request.**

### Task 7: Apps get their own access

**Files:**
- Create: `backend/migrations/20261229120000_access.sql`, `backend/tests/common/oauth.rs`
- Modify: `backend/src/access.rs`, `backend/src/callers.rs`, `backend/src/api/apps.rs`, `backend/Cargo.toml`, `backend/Cargo.lock`
- Test: `backend/tests/access.rs`

**Interfaces:**
- Consumes: `App`, `Problem`, `clock::now`, `Session`, `Store::profile`.
- Produces:

```rust
// access.rs, the only file that knows `oauth-provider`
pub struct Access { /* one long-lived Provider */ }
pub struct Asked { pub app: String, pub profile: Profile, pub returns_to: String }
pub struct Connected { pub id: String, pub name: String, pub connected_at: OffsetDateTime, pub last_used_at: Option<OffsetDateTime> }
impl Access {
    pub fn new(store: &Store, addresses: &Addresses) -> anyhow::Result<Self>;
    pub async fn asked(&self, query: &str) -> Result<Asked, Problem>;
    pub async fn answer(&self, query: &str, approve: bool) -> Result<String, Problem>;  // where the browser goes
    pub async fn verify(&self, profile: &str, token: &str) -> anyhow::Result<Option<String>>;  // the access's ID
    pub async fn apps(&self, profile: &str) -> anyhow::Result<Vec<Connected>>;
    pub async fn remove(&self, id: &str) -> anyhow::Result<()>;
}

// callers.rs. For an app that signed in, `Caller` holds the access's ID.
```

**Waits for Gus:** `oauth-provider` needs `chrono`, which nobody maintains anymore (RUSTSEC-2026-0543), and there's no newer version to change to. The check for known security holes refuses it without an exception, and Gus decides about that in a pull request of its own. Build this task as far as it goes meanwhile. It merges after that one. Add the four `oauth-provider` crates at `=0.1.4`, and `chrono` 0.4.46 with only what's needed to convert times.

**What was found out about the library,** by trying it with both apps:
- It reads its list of profiles only in `authorization()`. So one provider lives as long as the program, for tokens. For each approval, look the profile up in our own table and build a second one that knows only that URL. Nothing has to be rebuilt.
- Without a `resource` in the request, it takes its first profile. Refuse such a request. With a list of several, its error shows all their URLs.
- Copy its `SCHEMA` into the migration. An app's access is a `family_id`. List them from `oauth_tokens` by `resource`, because the library's own list ignores profiles. Remove one with `storage().revoke_family`.
- `authorization()` can fetch an address that the visitor chose. So the session is checked first, and the provider gets `NoDocuments`. `known_clients()` already has Claude Code and Codex, and other apps can register.
- `sweep(now)` also deletes apps that wait for approval. Run it in `tidy`, with yesterday's time.
- Its `endpoints` accept every website, but the check of `Origin` in front already refuses them. Leave out its own approval form.
- The metadata says that it supports `iss`, or Codex refuses an approval page on another port.

- [ ] **Step 1: Failing tests.** `tests/common/oauth.rs` gets a small made-up app: it registers, asks, and swaps codes. That's faster than a real one, and can misbehave.
  - `an_access_opens_one_profile`: 5 profiles, 20 apps. Every access against every profile: only its own opens. 50 random changes to an access open nothing.
  - `it_lasts_an_hour_and_renews`: 401 after 3,601 seconds, and works after renewing. The access from before a renewal is refused. A renewal that's used a second time ends the app's access, as the design says. After 89 days without use it renews, after 91 it doesn't.
  - `a_code_works_once_and_only_for_its_app`: another app's code, a used one, one that's 11 minutes old, and a wrong verifier are all refused.
  - `only_a_whole_request_is_shown`: without `resource`, with a profile that doesn't exist, with another server's address, or with a return address that the app didn't register, it's 422, and the message names no profile.
  - `removing_one_leaves_the_others`: two with the same name in one profile. Its access, its renewal and a code that isn't swapped yet all stop.
  - `registering_is_limited`: anyone who reaches the address can register an app. After 60 in a minute the next gets 429, and a minute later it works. Apps that are connected notice nothing.
  - `declining_gives_nothing`: the app gets `access_denied` and no access.
  - `a_database_that_is_down_is_no_refusal`: 503, not 401, because an app takes 401 as "sign in again".
  - `no_access_is_ever_shown`: after all this, the database, the logs and the server's record hold no access, renewal or code.
- [ ] **Step 2: Run them, and see them fail.**
- [ ] **Step 3: Build it.** An app key from `seed` still works. For a request without any access, the 401 names the profile's `/.well-known/oauth-protected-resource/p/ID/mcp`.
- [ ] **Step 4: Plant a bug.** Add `backend/planted-bugs/access-opens-every-profile.patch`, where the check ignores the profile.
- [ ] **Step 5: Run everything, commit, and open the pull request.**

### Task 8: The approval page

**Files:**
- Create: `dashboard/src/routes/approve.tsx`
- Modify: `dashboard/src/routeTree.gen.ts`, by the generator
- Test: `dashboard/tests/approve.spec.ts`

**Interfaces:** consumes `api`, `fake()` and the root route's sign-in. If there's no button component on `main` yet, it takes the one from Task 6's branch.

- [ ] **Step 1: Failing tests,** in light and in dark, with axe: it shows everything named under "Pages". An app called `<b>Dashboard</b>` with a name of 200 characters shows as plain text and pushes nothing off the page. `Approve` and `Decline` each send the query exactly as it came, once, and go to `go`. After `Approve` neither button can be pressed again. An invalid request shows the reason and "Start again in the app", and no buttons. A profile without servers says that the app won't have any tools yet.
- [ ] **Step 2: Run them, and see them fail.**
- [ ] **Step 3: Build it.** Send with `fetch`, then `location.assign(go)`. A form would be stopped by the page's own security policy, because the app's address is another website. Say `on this computer` when `returns_to` is `localhost` or a loopback address, and otherwise show its host in full.
- [ ] **Step 4: Run everything, commit, and open the pull request.**

### Task 9: A server's question reaches the app that asked

**Files:**
- Create: `backend/src/store/app_sessions.rs`, `backend/migrations/20261229130000_app_sessions.sql`, `backend/tests/common/old_app.rs`
- Modify: `backend/src/prompts.rs`, `backend/src/sessions.rs`, `test-servers/server.ts`, one test in `backend/tests/proxy.rs`
- Test: `backend/tests/prompts.rs`

**Interfaces:**
- Consumes: `Caller` from Task 1. It only compares it, so it doesn't matter that Task 7 adds another kind.
- Produces: nothing for others.

**How it works,** tried with both apps, also with a prompt left open for almost seven minutes:
- The server answers a call with `InputRequired`. For an app on 2026-07-28, pass it on, and pass `input_responses` and `request_state` through when the app calls again. Nothing is kept in between.
- For an older app, ask with `context.peer.create_elicitation` inside the call's handler, so the prompt goes out on that call's own stream. Then call the server again on the same connection, with the answers and the `request_state`. Repeat while it asks.
- If the app ends its session, `create_elicitation` fails at once. If the app just disappears, that takes about five minutes, the library's limit for a silent session. Either way nothing is sent then, and the app hears that nobody answered, so nothing was done. There's no time limit of our own.
- Both kinds get `[LABEL] ` in front of the message. A question that isn't a form, such as a URL or a request for a model, is refused with a sentence that says so.
- An answer can also hold a `request_state` and no question. A new app gets it as it is. For an older one, call again with that state, at most ten times. `a_failed_call_is_explained_and_not_repeated` expects an error there today. Change only that case.
- An older app needs a session: `with_legacy_session_mode(true)`, `LocalSessionManager`, and a `SessionStore` in Postgres, so that a restart loses none. `rmcp` doesn't check whose session it is.

The migration adds `app_sessions (id text primary key, caller text, state jsonb not null, last_used_at timestamptz not null)`. `sessions.rs` fills in `caller` when the answer to `initialize` names the session, which is before the app knows it. From then on another caller's request with that ID gets 404. `tidy` deletes the ones that weren't used for a week.

- [ ] **Step 1: Failing tests.** They speak both versions themselves, through `Proxy::send_with` and a small older client in `tests/common/old_app.rs`:
  - `each_question_reaches_its_own_call`: 20 older and 20 new apps ask at once with different texts, and answer in random order, half yes and half no. Each sees only its own question. The server's record shows exactly the ones that got a yes.
  - `an_app_that_leaves_does_nothing`: it ends its session with `DELETE` while the question is open. After five seconds the server has got no second call. The same when its connection just closes.
  - `a_session_belongs_to_its_app`: another app with the first one's session ID gets 404, for calls, for the stream and for ending it. The same with 50 random IDs.
  - `a_session_survives_a_restart`: opened before, used after, also for a question.
  - `two_questions_in_a_row_are_both_asked`, and `an_unknown_kind_of_question_is_refused`. The test server gets a tool for each.
  - `the_answer_goes_through_the_right_login`: `work` and `home` on one server ask at once. The record shows each answer with its own account.
- [ ] **Step 2: Run them, and see them fail.**
- [ ] **Step 3: Build it.** Every round of one call goes over the same connection.
- [ ] **Step 4: Plant bugs.** Add `backend/planted-bugs/answers-for-you.patch`, where a failed question counts as a yes, and `session-of-another-app.patch`.
- [ ] **Step 5: Run everything, commit, and open the pull request.**

### Task 10: One command starts the whole app

**Files:**
- Modify: `compose.yaml`, `test-servers/compose.yaml`, `test-servers/try.py`, `test-servers/tests/`, `README.md`

**Interfaces:**
- Consumes: the image from Task 3 and the settings from Task 2.
- Produces: service `dashboard` with `build: dashboard`, on `127.0.0.1:${DASHBOARD_HOST_PORT:-880}`. It and `backend` share the network `inside`, and only there is port 8001. `try.py start` prints the dashboard's address and the one-time code. Task 11 and step 3 rely on both.

- [ ] **Step 1: Failing tests** in `test-servers/tests/`: after `start`, the dashboard answers at `http://localhost:8810`, `/api/state` there says `first_visit`, and the printed code sets a password. Port 8001 can't be reached from the machine. `check` names the dashboard when it's stopped, and says how to start it.
- [ ] **Step 2: Run them, and see them fail.**
- [ ] **Step 3: Build it.** The dashboard's container has `read_only: true`, no capabilities, and a health check. The test server also gets an address that isn't `localhost`, on the network `outside`, so it can be added on the page: `http://open-server:8000/mcp`, with no sign-in and the tool that asks first.
- [ ] **Step 4: `README.md`:** how to try it in five lines, start to finish, with Claude Code. And what to do about a forgotten password.
- [ ] **Step 5: Run everything, do the five lines yourself, commit, and open the pull request.**

### Task 11: The browser reviewer is back

**Files:**
- Modify: `pipeline/config.json` (`app`), `pipeline/running_app.py`, `pipeline/browser_check.js`, `pipeline/README.md`, and the validator's instructions
- Test: `pipeline/tests/`

It changes protected files, so it waits for Gus's button.

- [ ] **Step 1: Failing tests:** the whole app starts from the change's own `compose.yaml` on a network without internet, and is gone afterwards, also after a failure. A password was set before the reviewer starts, and the reviewer's instructions hold it. If the check page can't sign in, that counts as a crash, not as a pass.
- [ ] **Step 2: Run them, and see them fail.**
- [ ] **Step 3: Build it.** The app's address has to be `http://localhost:PORT` in the reviewer's browser. At any other name without https, the browser drops the session cookie. So the browser's container joins the network of the dashboard's.
- [ ] **Step 4: Prove it.** On a branch, break the home page in three ways: a button that does nothing, text on top of other text, and an error in the console. The reviewer names all three. Close that pull request again.
- [ ] **Step 5: Run everything, commit, and open the pull request.**
