# Sign in to any server, with several accounts: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: use executing-plans to build one task of this plan. Steps use checkbox (`- [ ]`) syntax. Nobody ticks them: progress goes on the issue.

**Goal:** several logins per server, by key or on the server's own sign-in page, with profiles and tool switches. Every call provably uses the login it names.

**Architecture:** Postgres holds everything: logins with one encrypted block of credentials each, saved tool lists, and one row per switched-on tool. Apps get their tool list from the database at once, and servers are asked again in the background. `rmcp`'s sign-in client, behind a small interface of ours, gets and renews access, one renewal at a time per login. A small forwarder in the computer's own network passes requests on to `localhost`, so the address and its Host header stay as they are.

**Tech stack:** what the design's "Stack" names, plus `rmcp`'s feature `auth` (Task 4.1), which brings `oauth2` and `chrono`.

**Spec:** `docs/design.md`. Its examples under "Sign in to any server, with several accounts" come in five groups. The first number of a task is its group. "An app gets in" is already built, so this plan starts with the second group.

## Global constraints

- Generic MCP only. Nothing in code, text or tests is for a particular service, and no real name, address or account appears anywhere.
- Tests use made-up accounts. The servers' own record is the judge.
- Migrations only add. Each task that needs one brings its own and tests it on an empty database and on one that `main` made.
- Never repeat a call whose result is unknown. An answer of 401 is a known refusal, so one more try after a renewal is allowed.
- Never log or answer with a key, a token, a client secret, a code or a server's full address.
- An error never deletes a login.
- The app works with any engine that `docker compose` can use. Nothing calls Docker or Podman by a path or socket of its own.
- One pull request does one thing, with at most 500 changed lines without tests. Where a task says several pull requests, each leaves `main` working.
- Whoever wrote the examples doesn't build the code for them. If an example is wrong, say so on the issue instead of changing it.

## Review focus

What the design implies and a builder would easily miss. Each has a test in the task named.

1. The server is down when its login is put into a profile. Its read-only tools must turn on later, when the list first arrives (Task 2.1).
2. A server's metadata names a sign-in page like `javascript:…` or `file:…`. The browser would run it on the dashboard. Only `https`, or `http` where the rules below allow it, is ever opened (Task 4.1).
3. A tool has no label, or only one that says it isn't read-only. It counts as destructive and starts off, which is MCP's own default. `destructiveHint` means nothing on a tool labeled read-only (Task 2.1).
4. A renewal is running when its login is deleted or signed in again. The late answer must not bring the old access back (Task 4.2).
5. An account name from a server is long, has line breaks or gives instructions. It's cut to 100 characters, without control characters, before it reaches an app or the page (Tasks 4.1 and 2.3).

## What was found out first

| Question | Answer | How sure |
|---|---|---|
| Does a container reach a server that listens only on `127.0.0.1`? | Yes, through the forwarder of Task 3.1 | Tried on Linux with Docker, rootless Docker and rootless Podman. On a Mac it relies on `host.docker.internal`, which only documentation and a part of Podman's network program speak for |
| And one only on `[::1]`? | On Linux it should. On a Mac it can't | Not tried. Task 3.1's test covers it wherever the machine has IPv6 |
| Does the dashboard work in Safari? | Yes, as far as its engine shows | The dashboard's tests ran in Playwright's WebKit: 104 of 108 passed, and the other four failed on what the test itself uses, not on the page. Safari itself wasn't tried |
| Do many calls that renew one login at once cause a single renewal? | Yes, with one lock per login and a second look at the saved access behind it | A throwaway version passed `access_renews_itself` and `no_call_ever_uses_another_account` |

---

## Order

```mermaid
flowchart LR
  S2["2 Tools under control"] --> S3["3 localhost and keys"]
  F["3.1 Forwarder"] --> A["4.1 Sign-in client"] --> S3
  S3 --> S4["4 Signing in on the server's page"]
  A --> S4
  S4 --> S5["5 Everything together"]
```

2.1, 2.2 and 3.1 start side by side and share no code. 4.1 is the riskiest part and starts as soon as 3.1's forwarder is in.

A page can be built before its requests exist, against `dashboard/tests/fake.ts`. It merges after them, because its types are made from the backend. Between 2.2 and 2.3 the switches are on the page but change nothing yet, so those two merge one right after the other.

### Who changes what

Tasks run at the same time only where the last column allows it. A file belongs to the task that lists it. If you need a change in another one, ask whoever builds that task.

| Task | In `backend/src` | In `backend/tests` | Elsewhere | Waits for |
|---|---|---|---|---|
| 2.1 Switches and a profile's logins | `store/tools.rs`, `store/profiles.rs`, `api/tools.rs`, `api/profiles.rs`, `api.rs`, `bin/seed.rs`, the callers of `replace_tools` | `tools.rs`, `profiles.rs` | | nothing |
| 2.2 Home page | | `common/pages/home.rs` | `dashboard/src/home/`, `routes/home.tsx`, `components/`, `index.css`, `dashboard/tests/` without `approve` | nothing. Merges after 2.1 |
| 2.3 Lists and calls | `tools.rs`, `proxy.rs` | `proxy.rs`, `common/proxy.rs` | the approval page: `routes/approve.tsx`, `dashboard/tests/approve.spec.ts` | 2.1. Merges after 2.2 |
| 3.1 Forwarder | `forward.rs`, one line in `main.rs` | `forward.rs` | `compose.yaml`, `backend/Dockerfile`, `test-servers/compose.yaml`, `test-servers/tests/test_app.py`, `docs/running.md` | nothing |
| 3.2 Servers on `localhost` | `upstream/clients.rs`, `settings.rs`, `check.rs` | `addresses.rs`, `localhost.rs`, `check.rs`, `common/proxy.rs` | | 3.1, 4.1's first pull request, 2.3 |
| 3.3 Keys and logins | `store/logins.rs`, `api/logins.rs`, `check.rs`, `upstream/failure.rs`, `bin/seed.rs` | `logins.rs`, `check.rs` | | group 2, 3.2 |
| 3.4 New login and logins pages | | `common/pages/logins.rs` | `routes/new-login.tsx`, `routes/logins.tsx`, `routes/add-server.tsx`, `src/logins/` | 2.2. Beside 3.3, merges after it |
| 4.1 Sign-in client | `signin/oauth.rs`, `upstream/clients.rs` until 3.2 starts | `oauth.rs` | `test-servers/conformance.ts`, `test-servers/package.json`, `backend/Cargo.toml`, `backend/osv-scanner.toml` | 3.1's first pull request |
| 4.2 Access on calls | `signin/access.rs`, `store/sign_ins.rs`, `upstream.rs`, `upstream/failure.rs`, `prompts.rs` | `access_on_calls.rs`, `prompts.rs` | | 4.1, 3.3 |
| 4.3 Sign-in flow | `signin/flow.rs`, `api/sign_ins.rs` | `sign_ins.rs` | `routes/signed-in.tsx`, then `src/logins/` | 4.2's first pull request, 3.4 |
| 5.1 Hard tests | | `hard.rs` | `backend/planted-bugs/` | group 4 |
| 5.2 Rehearsal | | | `test-servers/try.yaml`, `test-servers/compose.yaml`, `docs/running.md` | group 4. Beside 5.1 |
| 5.3 Security review | | | | 5.1, 5.2, and the two issues below that come before it |

**What several tasks touch:** one `mod` line in `lib.rs`, `store.rs`, `tests/all.rs` and `tests/common/mod.rs`, one line for the routes in `api.rs`, one field in `App`, one line in `dashboard/src/main.tsx` for a new page, `not-built-yet.txt`, from which lines are only taken, and the generated `api.gen.ts`. If that one clashes, make it again with `node write-api-types.ts` in `dashboard/`. Only 4.1 changes `Cargo.toml`.

**Clicks:** the examples never click by themselves. They call `me.keep_login()` and the like. The task that builds a page owns the file with its clicks, in `backend/tests/common/pages/`.

**App keys:** a test that isn't about how apps sign in gives an app its key straight in the database, with `proxy.key_for(profile_url)`.

### Issues

Each task has an issue of its own. These were there before the plan:

| Issue | Place |
|---|---|
| #75, one stalled server delays every profile | Task 2.3 closes it |
| #233, two ways to save a login | Task 3.3's first pull request closes it, before any key is entered on a page |
| #256, tools that only run as MCP tasks are shown | A pull request of its own, in `upstream.rs`, before Task 4.2. `rmcp` 3.17.1 is the newest version and drops the mark, so ask with a request of our own that keeps the server's answer as it came |
| #171, a key that doesn't fit the database is refused | A pull request of its own, in `store.rs` and `store/vault.rs`, any time before 5.2 |
| #114 and #115, what is asked and shown when checks and libraries change | After group 4 and before 5.3, while no feature is in review |
| #258 and #259, building on ARM and the steps of a release | After 5.3, before the release |
| #57, #207, #243, #253, how tests and threads run | Not part of this plan, and nothing here waits for them. #253 gets urgent at about 400 backend tests |

## Shared interfaces

Fixed, so that the pages and the backend can be built at the same time. The task in brackets writes it down as code. Whoever has to change one says so on the milestone's other open issues that use it.

### Database

```sql
-- 2.1
alter table tools
  add definition jsonb,                     -- the tool as the server gave it, without what jsonb can't hold
  add effect text not null default 'delete' check (effect in ('read', 'change', 'delete')),
  add listed boolean not null default true;
alter table profile_logins add started boolean not null default false;
create table tool_switches (                -- a row means on
  profile_id text not null, login_id bigint not null, tool text not null,
  primary key (profile_id, login_id, tool),
  foreign key (profile_id, login_id) references profile_logins on delete cascade
);
alter table logins add tools_read_at timestamptz;
-- 3.3
alter table logins
  add kind text not null default 'key' check (kind in ('open', 'key', 'sign_in')),
  add key_header text,                      -- null: "Authorization: Bearer"
  add note text not null default '',
  add problem text check (problem in ('sign_in', 'client_id', 'no_answer'));
-- 4.2
alter table logins
  add account text,                         -- what the page shows, once known
  add account_confirmed boolean not null default false,
  add sign_in_encrypted bytea,              -- one block, always replaced whole
  add sign_in_version bigint not null default 0;
```

Profiles from before 2.1 start with only read-only tools on. Logins from before 3.3 with an empty key become `open` when they're read.

### Backend

```rust
// store/tools.rs (2.1)
pub struct Route { pub login: Login, pub name_on_server: String, pub wants_headers: bool }
pub enum Found { Route(Route), Off { login: String }, Unknown }
impl Store {
  pub async fn find(&self, profile: &str, name: &str) -> anyhow::Result<Found>;
  pub async fn offered(&self, profile: &str) -> anyhow::Result<Vec<Tool>>;              // named, switched on, listed
  pub async fn save_tools(&self, login: i64, tools: &[Tool]) -> anyhow::Result<()>;       // instead of `replace_tools`
  pub async fn start_switches(&self, change: &mut PgTransaction<'_>, profile: &str, login: i64) -> anyhow::Result<()>;
  pub async fn switch(&self, profile: &str, login: i64, on: &[String], off: &[String]) -> anyhow::Result<bool>;
}

// upstream/clients.rs (4.1 adds the type, 3.2 its rules for real use)
impl Clients {
  /// `localhost` is the forwarder's socket. Without one, `localhost` is refused.
  pub fn new(localhost: Option<PathBuf>) -> anyhow::Result<Self>;
  pub fn for_server(&self, url: &Url) -> &reqwest::Client;
  /// For an address that a server's sign-in information names. Refuses what that server may not lead to.
  pub fn for_sign_in(&self, server: &Url, address: &Url) -> Result<&reqwest::Client, NotAllowed>;
}

// store/logins.rs (3.3)
pub struct Login { pub id: i64, pub label: String, pub url: Url, pub credential: Credential }
pub enum Credential { Open, Key { header: Option<HeaderName>, key: SecretString }, SignIn }
impl Store {
  pub async fn add_login(&self, new: &NewLogin) -> anyhow::Result<Option<i64>>;          // the only one that saves a login. None: the name is taken
  pub async fn report(&self, login: i64, problem: Option<Problem>) -> anyhow::Result<()>; // writes only a change
}

// forward.rs (3.1): what `backend forward` runs
pub async fn run(socket: &Path) -> anyhow::Result<()>;

// signin/oauth.rs (4.1): talks to sign-in servers, stores nothing. The only file that knows rmcp's auth module
pub struct AuthServer { pub issuer: String, pub authorize: Url, pub token: Url, pub register: Option<Url>, pub userinfo: Option<Url>,
                        pub resource: Option<String>, pub scopes: Vec<String>, pub help: Option<Url>, pub says_who: bool, pub sends_issuer: bool, pub secret_in: SecretIn }
pub struct Client { pub id: String, pub secret: Option<SecretString> }
pub struct Asked { pub scopes: Vec<String>, pub extra: Vec<(String, String)> }
pub struct Tokens { pub access: SecretString, pub refresh: Option<SecretString>, pub ends_at: Option<OffsetDateTime> }
pub struct Account { pub issuer: String, pub subject: String, pub shown: String }
pub struct SignIn { pub server: AuthServer, pub client: Client, pub asked: Asked, pub tokens: Tokens, pub account: Option<Account> }
pub enum Wrong { NoAnswer, Ended, ClientId, Unusable(&'static str) }   // Ended: signing in again helps
pub async fn discover(clients: &Clients, server: &Url) -> Result<Option<AuthServer>, Wrong>;
pub async fn register(clients: &Clients, server: &Url, at: &AuthServer, back: &Url) -> Result<Client, Wrong>;
pub fn page(at: &AuthServer, client: &Client, asked: &Asked, back: &Url, once: &Once) -> Url;       // Once: state, verifier, nonce
pub async fn exchange(clients: &Clients, server: &Url, at: &AuthServer, client: &Client, back: &Url, once: &Once, code: &str) -> Result<(Tokens, Option<Account>), Wrong>;
pub async fn renew(clients: &Clients, server: &Url, now: &SignIn) -> Result<Tokens, Wrong>;

// store/sign_ins.rs (4.2): what `sign_in_encrypted` holds is a `SignIn`
impl Store {
  pub async fn sign_in(&self, login: i64) -> anyhow::Result<Option<(SignIn, i64)>>;       // with its version
  /// False if the login is gone or has another version by now. Then nothing is saved.
  pub async fn save_sign_in(&self, login: i64, version: i64, now: &SignIn) -> anyhow::Result<bool>;
}

// signin/access.rs (4.2)
impl ServerAccess {
  /// The headers for a request to this login's server. Renews first if the access has run out.
  pub async fn headers(&self, app: &Arc<App>, login: &Login) -> Result<Sent, Wrong>;
  /// After a 401. True if there's newer access than what was `sent`, so one more try makes sense.
  pub async fn renewed(&self, app: &Arc<App>, login: &Login, sent: &Sent) -> Result<bool, Wrong>;
}
```

### Dashboard API

Every answer that isn't 2xx is a `Refusal` with a sentence for the person.

| Request | Body | Answer | Task |
|---|---|---|---|
| `GET /api/profiles` | | `[Profile]`, now with logins | 2.1 |
| `POST /api/profiles` | `{name, logins: [id]}` | `Profile`, now with logins | 2.1 |
| `PUT /api/profiles/{id}/logins` | `{logins: [id]}` | `Profile` | 2.1 |
| `PUT /api/profiles/{id}/logins/{login}/tools` | `{on: [name], off: [name]}` | 204 | 2.1 |
| `GET /api/logins` | | `[Login]` | 2.1, then 3.3 |
| `POST /api/logins/check` | `{url}` | `Checked` | 3.3 |
| `POST /api/logins` | `NewLogin` with a key or nothing | `Login` | 3.3 |
| `PATCH /api/logins/{id}` | `{note?, key?}` | `Login` | 3.3 |
| `DELETE /api/logins/{id}` | | 204 | 3.3 |
| `POST /api/sign-ins` | `{new: NewLogin, own_client?, extra?, scopes?}` or `{again: id, own_client?}` | `{go}` | 4.3 |
| `POST /api/sign-ins/finish` | `{query}` | `Finished` | 4.3 |
| `POST /api/sign-ins/{id}/keep` | | `Login` | 4.3 |

```ts
Profile  { id, name, url, logins: { login: number, tools_on: string[] }[], apps: ConnectedApp[] }
Approval { profile, name, says, returns_to, logins: { name, account, problem }[], can_change: string[] }
           // 2.3 adds `can_change`, 3.3 `problem`, 4.3 `account`
Login    { id, name, server, tools: { name, description, effect: "read"|"change"|"delete" }[],          // 2.1
           kind: "open"|"key"|"sign_in", note, problem: "sign_in"|"client_id"|"no_answer"|null,             // 3.3
           account: string|null, account_confirmed: boolean, own_client: boolean }                          // 4.3
Checked  { url, needs: "nothing"|"key"|"browser"|"own_client", callback, help: string|null, tools: Tool[]|null }
NewLogin { url, name, note, profiles: string[], key?: string, key_header?: string }
own_client  { id, secret? } | { from_login: number }
Finished { id, account: string|null, saved: Login|null }   // `saved` is null while it waits for "keep"
```

---

## 2 Tools under control

### Task 2.1: Switches and a profile's logins

Two pull requests. First, saving tools and switches:

- [ ] `save_tools` takes the place of `replace_tools`. It updates rows and marks missing ones `listed = false`. It never deletes, so a tool that comes back under the same name is compared with what it was.
- [ ] The first list for a login in a profile switches on what has the effect `read`, then sets `started`. It happens in the transaction that saves the list, or in the one that adds the login if a list is there already. **Both first lock the login's row** (`select … for update`). Without that, each can miss the other and the switches stay off for good, which was reproduced on Postgres. The start comes before `save_tools` returns early for an unchanged list.
- [ ] A tool that was `read` and isn't anymore loses its switch in every profile.
- [ ] `effect`: `read` with `readOnlyHint: true`, whatever `destructiveHint` says, because MCP gives that one a meaning only on tools that aren't read-only; `change` with `destructiveHint: false`; everything else `delete`.
- [ ] A tool with a NUL character in its text is left out. `jsonb` refuses it, and one such tool would block the whole list.
- [ ] `seed` takes `"tools": {"work": ["send"]}` per profile, because older examples use `send`. The app itself has no such setting. `common/proxy.rs` hands it over already.
- [ ] A random test with many logins, profiles and changed lists finds no tool on that shouldn't be.

Then, a profile's logins:

- [ ] `POST /api/profiles` makes a profile with its logins in one transaction, and `PUT …/logins` adds and removes in one. A login that stays keeps its switches. A new one starts with `start_switches`.
- [ ] `Profile` keeps `servers` until 2.2's page no longer uses it.
- [ ] A random test that changes profiles while apps call shows no call through a login that isn't in the profile.
- [ ] `router()` and `description()` are built from one list of routes, so none can be missing from the description.
- [ ] `every_other_request_needs_it` in `tests/password.rs` already sends every described request without a session, so it covers new routes by itself.
- [ ] Test `the_description_names_every_request_once`. utoipa silently drops one of two handlers with the same name.

### Task 2.2: Home page

The tabs, apps, "Copy URL", first steps and "Add server" are there. This task adds the logins and their switches. Read the dashboard part of the design, the skill `frontend-design` and TanStack Router's guides first.

- [ ] It uses the parts in `dashboard/src/components/`, which `dashboard/tests/parts/page.tsx` shows. No new package.
- [ ] `dashboard/tests/fake.ts` answers every request in the table above with two profiles, seven logins on three servers in every state, and 30 tools. So pages don't wait for the backend.
- [ ] "New profile": name it and pick its logins.
- [ ] Each login with its account and problem, switches by effect, "Add logins", and "Take out of this profile" in the login's menu.
- [ ] Two logins of one server share one list of tools, with a column of switches each. The menu turns on a whole group, but never "Delete or overwrite", whose tools go one by one.
- [ ] A switch shows the new state only once the backend has it. A failed change says so and goes back.
- [ ] The clicks in `common/pages/home.rs` are drafts and may change. They expect a switch called `LOGIN__TOOL`, then for "Add logins" a box per login and "Add 1 login".
- [ ] Screenshots at 1440 × 790, 1920 × 960 and 390 wide, dark and light, with 2, 7 and 13 logins, judged by a fresh reviewer.

### Task 2.3: Lists and calls

- [ ] `list_tools` answers from the database. A login whose list is over a minute old is asked again in the background, once at a time, when an app lists its tools or the dashboard reads the logins. So a new tool shows up on the page without an app. Only a login that was never listed is waited for, at most 10 seconds and only by the first request. Later ones answer without it until its list is there. No lock is shared by several logins, which closes #75.
- [ ] `call_tool` checks the switch on every call. Off: "The tool … of the login … is switched off in this profile. It can be switched on in the dashboard."
- [ ] `instructions` in both `initialize` and `discover` list the profile's logins, and later their account and note, under 2 KB. Claude Code cuts them there.
- [ ] From here on, tools that aren't read-only are off, so every older test that calls one turns it on first. The examples do that with `me.turn_on`, which does nothing until `TOOLS_HAVE_SWITCHES` in `common/pages/home.rs` is true. So this merges after 2.2's switches, and sets it.
- [ ] The approval page names each switched-on tool that can change or delete something.

Task 2.3 makes the seven examples of this group pass.

**Group 2 is done when** a fresh agent has done the examples by hand in the running app, with real Claude Code open while a tool is switched off.

## 3 `localhost` and keys

### Task 3.1: Forwarder

A container of its own passes requests on to this computer's `localhost`. The backend can't get there, and its own container must not join the computer's network, because the database's isolated network depends on that.

Two pull requests: `backend forward` with its tests, which 4.1 waits for, and then the container.

- [ ] **First, SELinux:** on a Fedora in a virtual machine, with SELinux enforcing, two containers share a volume and one connects to the other's Unix socket. If it's refused, use what Docker and Podman document for shared volumes. Never switch SELinux off for a container without asking the maintainer.
- [ ] `backend forward` listens on the socket at `LOCALHOST_SOCKET`. The socket of the last run may still be there. It passes each request on to the port in the request's Host header, and leaves the header as it is. Streams, cancelling and cut-offs go through both ways, and it follows no redirect.
- [ ] For each request it tries `127.0.0.1`, then `[::1]`, then `host.docker.internal`, and goes on whenever no connection comes, for whatever reason: a machine without IPv6 doesn't say "refused". A request is sent only once there is a connection, so it never goes out twice. It has no setting for this.
- [ ] A Host other than `localhost`, `127.0.0.1` or `[::1]` gets 421. If nothing answers, 502.
- [ ] Tests over a real socket: a Host with another name, another address, a user name in front (`localhost@elsewhere`) or an absolute address in the request line never leads to a connection elsewhere. Planted bug: the forwarder passes on to another address.
- [ ] `compose.yaml` gets the service `localhost`: the backend's image, `network_mode: host`, `read_only`, no capabilities, no secret, no port, and the volume that only it and the backend have. `/run/localhost` in the image belongs to user 65532, so the new volume does too. No `extra_hosts`: Compose refuses it together with the next step.
- [ ] `test-servers/compose.yaml` gives this service `network_mode: service:dashboard` instead. There, `localhost` is the dashboard's container, which test servers can join. So the second copy and the reviewer that uses the app never reach the real computer.
- [ ] `test_app.py`: a request through the socket of the started app reaches a server that listens only on `127.0.0.1`, and one only on `[::1]` where the machine has IPv6.
- [ ] `docs/running.md` says how to add such a server, and that on a Mac it has to listen on `127.0.0.1`.

### Task 3.2: Servers on `localhost`

- [ ] The backend reads `LOCALHOST_SOCKET`. Without it, `localhost` is refused, so later public hosting stays safe.
- [ ] Two kinds of connection. The one for `localhost` servers only ever goes to the socket. The one for all others refuses `localhost` and loopback, also under another name, and never gets the socket.
- [ ] `for_sign_in`: `https` anywhere, `http` only on the server's own host. `localhost` only if the server itself is on `localhost`. If the server's address is public, private and link-local addresses are refused, also when written as numbers, which never reach the name lookup.
- [ ] For a `localhost` server, `127.0.0.1`, `[::1]` and `localhost` count as the same machine, also inside its sign-in information. Test one that calls itself `http://127.0.0.1:…`.
- [ ] `https://localhost` is refused with a sentence that says to use `http`.
- [ ] An ordinary test for a name that leads into a private network, because `a_server_elsewhere_cant_reach_my_computer` can only use numbers and `localhost`. `localhost_is_refused_in_every_form` stays: it's about a backend without the socket.
- [ ] The forwarder's 502 becomes `no_answer`, with this message: "Nothing answers at `localhost:PORT`. Check that the server is running, and that it listens on `127.0.0.1` and not only on `[::1]`."
- [ ] The tests' proxy in `common/proxy.rs` starts a forwarder of its own. Then `a_localhost_server_works` runs the real way.

### Task 3.3: Keys and logins

- [ ] **First,** in a pull request of its own that closes #233: `add_login` is the only function that saves a login. It keeps the scheme, host and port readable and encrypts the whole address, as `add_server` does today, with an optional key. `seed` calls it too. `login_keys_stay_secret` gets a second login whose key is in its address.
- [ ] A label follows today's rules and never changes. A note has at most 200 characters and no control characters.
- [ ] A key can go in `Authorization` or a header of any other name. `Host`, `Cookie`, `Mcp-*` and connection headers are refused.
- [ ] A new login is saved with its profiles in one transaction. Deleting one removes its row, so its credentials are gone.
- [ ] `check` says what a server needs. In this task: a 401 or 403 is `key`, a tool list is `nothing`. The person can pick another one.
- [ ] Refuses `0.0.0.0`, other loopback numbers and names such as `notes.localhost`, and says to use `localhost`. Refuses the proxy's own two ports, and says that this is the proxy itself. `127.0.0.1` and `[::1]` become `localhost`. An ordinary test checks each of these, with its sentence.
- [ ] A key is tried before it's saved. If the server refuses it, nothing is saved.
- [ ] A refused key is the problem `sign_in`, no answer is `no_answer`. The next call that works clears it. Messages say the login, the reason and what to do, with the dashboard's address.
- [ ] A server that is off, never answers or cuts off its reply never makes a message ask for a sign-in. One test for each.
- [ ] Old-style servers: list and call work, tested against the TypeScript library's old mode. The proxy doesn't tell them that it can show questions, so they say no by themselves.

### Task 3.4: New login and logins pages

- [ ] New login: address and "Check", the found way to sign in chosen, key, name, note, profiles, and how many tools will be on. It takes the place of the page "Add server", and `POST /api/servers` goes with it.
- [ ] Logins: server (its address up to the port), account, note, problem, profiles, "Change note", "Change key", "Delete" with a dialog that names the profiles it leaves. Same rules for screenshots as 2.2. Wherever a page says "server" and means an account on one, it now says "login".

Task 3.4 makes the four examples of this group pass.

**Group 3 is done when** a fresh agent has added a `localhost` server that wants a key, with the app started by `docker compose up -d`, and used it from Claude Code.

## 4 Signing in on the server's page

The made-up server that people sign in to exists: `test-servers/sign-in.ts`, started by `SignInServer` in `backend/tests/common/sign_in.rs`, with its own tests in `backend/tests/sign_in_server.rs`.

### Task 4.1: Sign-in client

With `rmcp`'s `auth` feature, behind the interface above. It already ties a client ID to its sign-in server and refuses mix-ups, and it lets a store of our own hold new access back until the account is checked. A login with a client secret is renewed with `set_metadata` and `configure_client`, because `initialize_from_store` can't.

It brings `chrono`, which has the notice [RUSTSEC-2026-0543](https://rustsec.org/advisories/RUSTSEC-2026-0543.html): nobody maintains it anymore, no hole is known.

The check for known security holes refuses `chrono` until `osv-scanner.toml` has an exception, for this one notice only.

Three pull requests: the package, the exception, the official tests and `Clients`; then `discover` and `register`; then `page`, `exchange`, `renew` and the account. The first needs the maintainer, because of the exception.

`rmcp` does what the list says without a mark. **Ours** marks what we add around it. Test all of it.

- [ ] **First** the official client tests, `@modelcontextprotocol/conformance` 0.2.0, pinned in `test-servers/package.json`, against a small command that only runs this module. Red at the start, and the judge from then on. They run on `localhost`, so this task's first pull request makes `Clients`, and the command starts a forwarder of its own. What can't pass is listed with a reason.
- [ ] Finds the server's metadata from the 401's `resource_metadata`, then at the two well-known places. Then the sign-in server's own, OAuth first and OpenID second, with the issuer's path in both positions.
- [ ] `help` is where the server explains how to get a client ID: `service_documentation` of the sign-in server, else `resource_documentation` of the MCP server. Like a sign-in page, it only opens over `https` or on the server's own host. Otherwise, or if neither is there, it's `None`.
- [ ] `resource` in the metadata must be this server's address or a parent of it. `issuer` must be the one asked for.
- [ ] **Ours:** every address goes through `clients.for_sign_in`, by our own `OAuthHttpClient`. The page that the browser opens is checked the same way.
- [ ] **Ours:** refuses a server without PKCE `S256` in its metadata, with a sentence.
- [ ] Registers as a public client with the return address of the dashboard: `native` for `localhost`, otherwise `web`.
- [ ] **Ours:** asks for `openid email` and `offline_access` only when the server lists them. Asks for the scopes in the 401, else those in the metadata, unless the person set some.
- [ ] A returned `iss` must match. If the server says it sends one, a missing one is refused. So is a missing one when the sign-in page is on another origin than its issuer.
- [ ] A client ID and its secret belong to one issuer. If the server names another one later, they aren't sent there. **Ours:** the same for `from_login`.
- [ ] **Ours:** the account comes from the ID token that arrives with the access, straight from the server. Checks `iss`, `aud`, `exp` and `nonce`. Without one, it asks `userinfo`. Neither: `None`.
- [ ] **Ours:** sends `prompt=select_account` when the server lists it, so a second account isn't silently the first one again.
- [ ] `renew` keeps the old renewal token if the answer has none. No answer or 5xx is `NoAnswer`. `invalid_client` is `ClientId` for an ID that the person entered. For one that we registered it's `Ended`, and the next sign-in registers anew. Every other definite refusal is `Ended`, so there's always a button that helps.
- [ ] **Ours:** answers over 1 MB and redirects are refused. Each request has 10 seconds.

### Task 4.2: Access on calls

Two pull requests: the migration and `store/sign_ins.rs`, then the rest.

- [ ] One lock per login. A renewal runs in its own task, so it finishes and saves when the call that started it is cancelled. Everyone who waited shares its result, also a failure, so a sign-in server that's down costs one wait and not one per call.
- [ ] Renews when the access has run out by our clock, or after a 401. Never earlier, because each renewal is a chance to lose the login. A 401 also covers a clock that is wrong.
- [ ] New access that can't be saved stays in memory and is saved again until it works. On a stop signal the backend finishes a renewal first. Many servers accept each renewal token once, so losing the answer loses the login.
- [ ] Saves with the version it read. If that has changed, its result is thrown away.
- [ ] A 401 to a call: one renewal, one more try. A second 401 is the problem `sign_in`. A 403 that asks for more access keeps the login as it is, remembers the scopes for the next sign-in, and says which login needs it.
- [ ] `NoAnswer` never becomes `sign_in`.

### Task 4.3: Sign-in flow

- [ ] `check` now looks for sign-in metadata: with a way to register it's `browser`, without it's `own_client`. **Metadata wins over a tool list**, because some servers list their tools to anyone and refuse calls.
- [ ] `dashboard/write-api-types.ts` doesn't know "either this or that" (`oneOf`) yet, which `POST /api/sign-ins` needs. Teach it there.
- [ ] A started sign-in lives in memory for 10 minutes, bound to the dashboard session that started it. It works once.
- [ ] The return address is the page `/signed-in` on the dashboard, not a request of the API. The page takes the code out of the address bar at once and posts it.
- [ ] **A browser that is still signed in at the server gives the same account again.** If another login on this server has the same issuer and subject, the new one is refused: "This is the account that `work` already uses. Sign out on the server's page, then try again." If the server can't say who signed in and it already has a login, the question says exactly that, with the other logins' names.
- [ ] A no on the server's page comes back as an error. Nothing is saved, and the page says so.
- [ ] New login: nothing is saved before "Keep". Again, same account: saved at once. Again, other account: refused with a message that names it, and the old access stays. An account is shown by its email address if there is one. Again, unknown account: asks first.
- [ ] Again after `client_id`: the form lets you correct the client ID. `from_login` copies the client ID and its secret, and the secret is never sent to the page.
- [ ] The two pages from 3.4 get "In the browser", "With my own client ID" with the callback address to copy, a link to the server's own instructions when it names any (`help`), and the two optional settings, extra sign-in parameters and starting permissions. Also the account, and "Sign in again".

Task 4.3 makes the eleven examples of this group pass.

**Group 4 is done when** a fresh agent has added two accounts of one server through a real browser, let their access end, and used both from Claude Code.

## 5 Everything together

### Task 5.1: Hard tests

- [ ] Both examples of this group pass. `no_call_ever_uses_another_account` uses a fixed order on pull requests, and `TEST_SEED` gives it another one. Run it with 100 of them. Add an ordinary test that also deletes logins while calls are running.
- [ ] An ordinary test kills the backend and its database and starts them again, once with the right clock, once with one that is a day behind and once a day ahead. Both accounts still work without a new sign-in. `TEST_CLOCK` takes negative seconds already.
- [ ] An ordinary test adds a server with a large tool list like a real one's, all names made up. Every tool can be seen and called.
- [ ] New planted bugs, each caught by a named test: access kept per server and not per login; two renewals at once; the switch checked only when listing; the account check skipped; a late renewal saved over a new sign-in; `localhost` allowed for remote servers' sign-in; the session accepted from a cookie; the same account accepted twice.

### Task 5.2: Rehearsal

- [ ] `test-servers/try.yaml` gets two sign-in servers, reached as `localhost`. They share the dashboard container's network, like the forwarder there, so the browser and the backend both find them. It works the same on every computer and for the browser reviewer.
- [ ] A fresh agent goes through every example by hand, with the app started by `docker compose up -d`, made-up accounts and real Claude Code and Codex. Also: restart Docker, and update from the last release with data in place.

### Task 5.3: Security review

- [ ] Fresh agents, none of whom built it, each with one goal: get a call through the wrong login; get a secret out; sign in or approve without the person; reach the computer from a hostile server; get past a switch. They work on the running app with a hostile MCP server and a hostile web page.
- [ ] What they find becomes a test, then a fix, then a second look. Real accounts come after that, first one that can do little harm.

---

## How each result is tested

| Result | Who judges | How |
|---|---|---|
| Profiles and switches | the record | a refused call must be missing there, after a call that shows the server works |
| `localhost` and keys | the record | through a forwarder in every test run, and through the started app on Linux. Not on a Mac, because GitHub's Macs can't run containers |
| Sign in, several accounts | the record's account per call | a real browser, picks the wrong account on purpose, official suite |
| Stay signed in | the sign-in server's record | its clock moves an hour, renewals are held open, access is ended, the backend and its database are killed and start with a wrong clock |
| Right account | the record | random calls at once, planted bugs |
| Real accounts are safe | what the attackers got | 5.3 |
