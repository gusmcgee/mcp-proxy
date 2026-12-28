# First Real Call Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: use `executing-plans`. Build one task, open its pull request, and stop. `CLAUDE.md`, "Working alone", comes before the skill. Don't tick the boxes.

**Goal:** Claude Code can use two accounts on one server through the proxy, and every call goes through the login it names.

**Architecture:** One Rust crate, `backend`, with a library and two programs: `backend`, the proxy, and `seed`, which fills an empty database for tests and is never part of the app. Each request is checked against its profile's key, looks up which login its tool belongs to in Postgres, and opens its own connection to that login's server. Nothing about a login is kept in memory between requests, so there is nothing to mix up.

**Tech Stack:** Rust 1.100.1, axum 0.8, rmcp 3.17.0, sqlx 0.9 with Postgres 18, chacha20poly1305, Docker Compose, Python for the scripts.

**Spec:** `docs/design.md`: "Step 1" under Examples, "Testing", "Safety", "Known traps" and row 1 of "Build order".

## Global Constraints

- The seven tests in `backend/tests/examples.rs` say when this works. Don't edit that file. What they expect from the programs is at the top of `backend/tests/common/mod.rs`.
- `rmcp = "=3.17.0"`. Nothing is written for a particular service.
- No dashboard, app sign-in, tool switches, activity log, prompts, progress messages, cancellations or time limits for calls. They come in later steps. The names of the tools are stored, because calls are routed by them, but `tools/list` always asks the servers.
- `localhost` server addresses still work in this step, because the tests need them. Refusing them comes with adding a server by URL, in step 2.
- Labels: lowercase letters, digits, `_` and `-`, at most 16 characters, and never `__`.
- Calls are routed by the stored names, compared whole. Nothing splits a name. `a_` with the tool `x` and `a` with the tool `_x` are both `a___x`, so a name that two logins of a profile share is left out of the list, and a call to it is refused.
- A key never appears in a log, an error, an answer or a `Debug` print, and is encrypted before it reaches Postgres. App keys are stored only as SHA-256 hashes.
- `src/lib.rs`, `src/main.rs` and `src/bin/seed.rs` start with this line. In `Cargo.toml` it would apply to the tests too.

  ```rust
  #![cfg_attr(not(test), warn(clippy::unwrap_used, clippy::dbg_macro, clippy::print_stdout, clippy::let_underscore_must_use))]
  ```

- Queries use `sqlx::query_as` and `query_scalar`, not the macros. With a handful of queries, a test that runs each one against a real Postgres checks more than the macros' saved copies, and needs no extra tool. So every query has a test that runs it.

## Review Focus

1. **One server is down.** Its tools are missing from the list, the other login's are there, and a call to it says which login can't be reached. Task 2.
2. **Postgres restarts while the backend keeps running.** Meanwhile an app gets 503, not 401, because an app takes 401 as "sign in again". Afterwards calls work without a restart. Task 2.
3. **A tool whose own name has `__` in it or starts with `_`.** It's routed to the right login with its name unchanged, or refused if two logins share the full name. Task 1.
4. **A large message,** such as one with an attachment. rmcp refuses anything over 4 MB unless told otherwise. Task 2.
5. **Someone tries the app out on the machine that already runs it.** Trying it, and above all stopping it, never touches the real database. Task 3.

## Issues

| Issue | Tasks | Examples | Comes after |
|---|---|---|---|
| My work and home logins each get their own call | 1, 2 | all seven | |
| One command starts the app to try it, and one says what's wrong | 3 | none | the first |
| Planted bugs and forgotten keys turn the checks red | 4 | none | the first |
| A new cloud thread can build and test right away | 5 | none | the first |

Tasks 3, 4 and 5 can be built side by side. 3 and 4 both add a line to `pipeline/checks.json`.

---

### Task 1: Logins and profiles in the database

**Files:**
- Modify: `backend/Cargo.toml`, `backend/Cargo.lock`, `backend/tests/common/mod.rs`
- Create: `backend/migrations/20261228000000_logins_and_profiles.sql`, `backend/src/lib.rs`, `backend/src/settings.rs`, `backend/src/store.rs`, `backend/src/bin/seed.rs`
- Test: `backend/tests/store.rs`

**Interfaces:**
- Produces, for Task 2:

  ```rust
  // settings.rs
  pub struct Settings { pub database_url: SecretString, pub key: SecretBox<[u8; 32]> }
  impl Settings { pub fn read() -> anyhow::Result<Self> }   // DATABASE_URL and KEY_FILE

  // store.rs
  #[derive(Clone)] pub struct Store { /* pool, cipher */ }
  pub struct Login { pub id: i64, pub label: String, pub url: String, pub key: SecretString, pub tools_read: bool }
  impl Store {
      pub async fn open(settings: &Settings) -> anyhow::Result<Self>;   // connects and runs the migrations
      pub async fn add_login(&self, label: &str, url: &str, key: &SecretString) -> anyhow::Result<i64>;
      pub async fn add_profile(&self, id: &str, labels: &[String], app_key: &SecretString) -> anyhow::Result<()>;
      pub async fn opens(&self, profile: &str, app_key: &str) -> anyhow::Result<bool>;
      pub async fn logins(&self, profile: &str) -> anyhow::Result<Vec<Login>>;   // by label
      pub async fn save_tools(&self, login: i64, names: &[String]) -> anyhow::Result<()>;   // replaces the login's old ones
      pub async fn find(&self, profile: &str, name: &str) -> anyhow::Result<Option<(Login, String)>>;   // the login, and the tool's own name
  }
  ```

  `SecretString` and `SecretBox` are from the crate `secrecy` 0.10. They print as redacted.

- [ ] **Step 1: Give the tests an empty database.** In `tests/common/mod.rs`, move the first lines of `Proxy::start` into `pub async fn empty_database() -> Database`, where `pub struct Database(Container)` has `pub fn url(&self) -> String`. `Proxy` uses it too.

- [ ] **Step 2: Write the failing tests** in `backend/tests/store.rs`, each with its own `empty_database()`:

  - `a_login_comes_back_with_its_key`: add `work` and `home` with different keys to one profile, and `other` only to a second one. `logins("a")` returns `home` and `work` with their own keys and `tools_read` false. After `save_tools` for `work` it's true for `work` only.
  - `a_tool_is_only_found_in_its_own_profile`: three logins with random valid labels, two in profile `a` and one in `b`, each with random tool names made of `a`, `_`, `__`, `-` and `.`. For each tool, `find` in its own profile returns its login, that login's key and the tool's own name, and in the other profile and in an unknown one `None`. Use labels and tools for which no two full names are the same.
  - `a_name_that_two_logins_share_is_not_found`: `a_` with the tool `x` and `a` with the tool `_x`. `find` returns `None` for `a___x` in a profile with both, and the right one in a profile with only one of them.
  - `saving_tools_replaces_the_old_ones`: after `["x", "y"]` and then `["y", "z"]`, `find` knows `y` and `z` but not `x`.
  - `a_key_moved_to_another_login_is_refused`: with plain SQL, copy `key_encrypted` from `work` to `home`. `logins("a")` is an error, and `format!("{error:?}")` doesn't contain either key.
  - `only_a_profiles_own_key_opens_it`: `opens` is true for each profile's own key, and false for the other profile's key, for `""` and for an unknown profile.
  - `bad_labels_are_refused`: `add_login` is an error for `""`, `"Work"`, `"a__b"`, `"a b"`, `"é"` and 17 letters, and fine for `"a"`, `"_a_"`, `"a_b-c1"` and 16 letters. Adding `work` twice is an error.
  - `a_profile_with_an_unknown_login_is_refused`: `add_profile("a", &["nobody"], …)` is an error, and `opens("a", …)` is false afterwards.
  - `a_wrong_key_file_is_explained`: running `seed` with a 31-byte KEY_FILE ends with an error that contains `KEY_FILE` and `32 bytes`. Without the file, the error names its path.

- [ ] **Step 3: See them fail.** Run `cargo test --test store` in `backend`. Expected: it doesn't compile, because `backend::store` doesn't exist.

- [ ] **Step 4: Write the migration.** Five tables:

  ```sql
  create table logins (
    id bigint generated always as identity primary key,
    label text not null unique check (label ~ '^[a-z0-9_-]{1,16}$' and position('__' in label) = 0),
    url text not null,
    key_encrypted bytea not null,
    tools_read boolean not null default false
  );
  create table tools (
    login_id bigint not null references logins on delete cascade,
    name text not null,
    primary key (login_id, name)
  );
  create table profiles (id text primary key);
  create table profile_logins (
    profile_id text not null references profiles on delete cascade,
    login_id bigint not null references logins on delete cascade,
    primary key (profile_id, login_id)
  );
  create table app_keys (
    hash bytea primary key,
    profile_id text not null references profiles on delete cascade
  );
  ```

- [ ] **Step 5: Write `Settings`, `Store` and `seed`.** `key_encrypted` is a random 24-byte nonce followed by the XChaCha20-Poly1305 ciphertext, with the login's `id` as big-endian bytes for associated data. That is what makes a moved key fail. `add_login` needs the `id` for that, so it inserts the row with an empty `key_encrypted` and fills it in within the same transaction. `add_profile` is one transaction.

  `find` joins `tools`, `logins` and `profile_logins`, compares `label || '__' || name` with the whole name it got, and returns `None` unless exactly one row matches. `save_tools` writes nothing if `tools_read` is true and the stored names are already the same. Otherwise it locks the login's row and replaces them in one transaction.

  `seed` reads the JSON that `tests/common/mod.rs` describes and adds the logins, then the profiles.

- [ ] **Step 6: See them pass.** Run `cargo test --test store`. Expected: 9 passed. Then `python3 pipeline/check_all.py`: all seven examples still count as not built.

- [ ] **Step 7: Commit, and open the pull request** with `Part of #n`.

---

### Task 2: Calls through the right login

**Files:**
- Modify: `backend/Cargo.toml`, `backend/Cargo.lock`, `backend/src/lib.rs`, `backend/src/settings.rs`, `backend/tests/common/mod.rs`, `backend/not-built-yet.txt`
- Create: `backend/src/main.rs`, `backend/src/http.rs`, `backend/src/proxy.rs`
- Test: `backend/tests/proxy.rs`

**Interfaces:**
- Consumes: `Settings` and `Store` from Task 1.
- Produces, for Task 3: the program `backend`, which serves `/p/{profile}/mcp` and `/health` on LISTEN, and `backend health`, which ends with 0 if `/health` on LISTEN's port answers 200.

  ```rust
  // http.rs
  pub fn router(store: Store) -> axum::Router;
  ```

- [ ] **Step 1: Let the tests describe their own setup.** In `tests/common/mod.rs`, move everything in `Proxy::start` after the JSON is made into `pub async fn start_with(setup: &Value) -> Proxy`, and add `pub fn stop_database(&self)` and `pub async fn start_database(&self)`. A restarted container gets a new port, so publish it on a port that the test picks. Add `pub fn sql(&self, statement: &str)` too, with `docker exec` and `psql`.

- [ ] **Step 2: Write the failing tests.** In `backend/tests/proxy.rs`:

  - `a_dead_server_only_loses_its_own_tools`: `work` and `home` on two test servers. `tools()` shows all four tools. Then drop the server of `home`: `tools()` is `["work__search", "work__send"]`, a call to `work__send` works, and one to `home__send` fails with a message that contains `home` and `can't be reached`. A second proxy whose `home` was never reachable gives the same results.
  - `the_database_can_restart`: a call works. After `stop_database()` a call gets status 503 within 10 seconds. After `start_database()` a call works again within 10 seconds, with the same backend process.
  - `a_large_message_arrives_unchanged`: a text of 10,000,000 bytes that includes `é` and `"`. The reply and the record both hold exactly that text.
  - `the_servers_own_errors_pass_through`: list the tools, then add the tool `gone` to `work` with SQL, as if the server had dropped it since. `work__gone` returns the server's `-32602` and its message. `work__send` without arguments returns a result with `isError: true`. The record shows each call once. `work__nope`, which isn't stored, gets the proxy's own `-32602` and isn't in the record.
  - `web_pages_are_refused`: a call with the right key and the header `Origin: https://example.com` gets 403, and so does one with `Host: example.com`. Neither reaches the record.
  - `an_app_sees_whose_proxy_it_is`: `server/discover` names the server `mcp-proxy`, and it offers tools and nothing else.

- [ ] **Step 3: See them fail.** Run `cargo test --test proxy` in `backend`. Expected: each fails with "the program `backend` doesn't exist yet".

- [ ] **Step 4: Write `http.rs`.** A middleware on `/p/{profile}/mcp` takes the key after exactly `Bearer `, asks `Store::opens`, and answers 401 with `WWW-Authenticate: Bearer` if it's false, or 503 if the database fails. sqlx waits 30 seconds for a connection unless told otherwise, so set 5 in `Store::open`. If it's true, it puts the profile's ID in the request's extensions. That runs on every request, before rmcp sees it. `/health` runs `select 1`, and answers 200 or 503.

- [ ] **Step 5: Write `proxy.rs`,** an rmcp `ServerHandler` that finds the profile's ID in the request's `http::request::Parts`.

  - `list_tools` asks every login's server at the same time, saves the names with `save_tools`, renames each tool to `label__tool`, and leaves out a server that fails or takes over 10 seconds. The stored names of such a server stay. A full name that comes up twice is left out, with a warning in the log.
  - `call_tool` finds the login and the tool's own name with `Store::find`, and sends the call once. If there's none, it reads and saves the lists of this profile's logins whose `tools_read` is false, and looks once more. That's for an app that calls before anyone has listed anything. A lock lets one request at a time do this, and it looks again once it has the lock, so hundreds of first calls read each list once.
  - A name that still isn't found is "invalid params". Once every login of the profile has been read, no server is asked about it. If a login's list couldn't be read, the message names that login with the wording below.
  - Each request opens its own connection with that login's key and closes it. Reusing connections can come once it's shown to be too slow. It's also the first thing that could mix up logins.
  - Connect with `ClientLifecycleMode::Auto` and prefer `2026-07-28`. Send calls with `call_tool_once`, which doesn't follow a prompt by itself.
  - Our own messages name the login's label, never its URL: `The server of the login "home" can't be reached.` if there's no connection, and `The login "home" didn't work.` for anything else that isn't an answer from the server.

  Settings for rmcp's server: `enforce_origin_validation()`, `legacy_session_mode: false`, so a restart loses nothing, and `max_request_body_bytes` of 32 MiB. For its client: `max_json_response_size` and `max_sse_event_size` of 32 MiB.

- [ ] **Step 6: Write `main.rs`.** The log shows our own messages from `info` up, `warn` from everyone else, and nothing from `rmcp`, because it logs a server's whole URL when a connection fails, and a URL can hold a key. A `reqwest` error prints the URL too, so use `without_url()`.

- [ ] **Step 7: See them pass.** Run `cargo test` in `backend`. Expected: everything passes, the seven examples included.

- [ ] **Step 8: Take the seven names off `backend/not-built-yet.txt`.** Run `python3 pipeline/check_all.py`. Expected: all checks passed, 0 not built yet.

- [ ] **Step 9: Commit, and open the pull request** with `Closes #n`. Write on the issue how long `check-all` took on GitHub.

---

### Task 3: Start it with one command

**Files:**
- Create: `compose.yaml`, `backend/Dockerfile`, `backend/.dockerignore`, `test-servers/compose.yaml`, `test-servers/try.py`
- Modify: `README.md`, `pipeline/checks.json`
- Test: `test-servers/tests/test_try.py`

**Interfaces:**
- Consumes: the programs `backend`, `backend health` and `seed`, and the image from `test-servers/Dockerfile`.
- Produces: `compose.yaml`, the real app, which steps 2 and 3 build on. `python3 test-servers/try.py start`, `check` and `stop`.

- [ ] **Step 1: Write the failing test,** one Python `unittest` that uses Docker:

  - `start` ends with 0 and prints a `claude mcp add --transport http` command with the profile's URL and key. A call to `work__send` and one to `home__send` with that URL and key show up in the test server's record under their own accounts.
  - `check` then ends with 0 and names all three parts as running.
  - After `docker stop` on the backend's container, `check` ends with 1, and its output contains `backend` and `python3 test-servers/try.py start`.
  - After `stop`, no container or volume of the project `mcp-proxy-try` is left, and a volume made beforehand under the project name `mcp-proxy` is still there.

- [ ] **Step 2: See it fail.** Run `python3 -m unittest discover -s test-servers/tests`. Expected: `try.py` doesn't exist.

- [ ] **Step 3: Write `backend/Dockerfile`.** One stage builds with `rust:1.100.1-slim-trixie` and `--locked`. The target `seed` holds only `seed`. The last stage, the default, is `debian:trixie-slim` with only `backend`, and `USER 65532:65532`. With `USER 65532` alone, the group would be root's. The build argument `PROFILE` is `release` unless set, and the test sets `dev`. Every image is pinned by digest. Behind Claude's cloud proxy the build needs a certificate: do it as in `test-servers/Dockerfile`, with `CARGO_HTTP_CAINFO` set only if the secret isn't empty. In Compose, that secret is `${NODE_EXTRA_CA_CERTS:-/dev/null}`, and the build also needs `network: host` and the argument `HTTPS_PROXY`.

- [ ] **Step 4: Write `compose.yaml`:**

  - `postgres`: the image that the tests use, a volume at `/var/lib/postgresql`, only on the network `database`, which is `internal: true`.
  - `backend`: on `database` and `outside`, published as `127.0.0.1:${APP_PORT:-881}:8000`, starts once Postgres is healthy. Its healthcheck runs `backend health`.
  - `DATABASE_PASSWORD` and `KEY_FILE` have no default (`${KEY_FILE:?}`), so it can't start with a made-up key by accident. The key file is a Compose secret.

- [ ] **Step 5: Write `test-servers/compose.yaml`,** which adds the test server and `seed`, and `try.py`, which runs `docker compose --project-name mcp-proxy-try --project-directory . -f compose.yaml -f test-servers/compose.yaml`.

  - Paths in both files are relative to the top folder. Compose refuses to build from a folder outside it.
  - `start` makes up a key and a password in a temporary folder of its own, uses port 8811, and waits until everything is healthy. Running it again starts from nothing.
  - `check` first says if Docker itself isn't running. Then it names each part's state, with the last ten log lines of one that isn't healthy, and what to run.

- [ ] **Step 6: See it pass.** Add the check `trying it out` to `pipeline/checks.json`, and run `python3 pipeline/check_all.py`. Write on the issue how long it adds on GitHub. If all checks together take over 10 minutes there, say so to the coordinator.

- [ ] **Step 7: Say in `README.md` how to start it,** in place of the sentence that says there is no app to run. Commit, and open the pull request with `Closes #n`.

---

### Task 4: Planted bugs and forgotten keys

**Files:**
- Create: `backend/planted_bugs.py`, `backend/planted-bugs/*.patch`, `.gitleaks.toml`
- Modify: `pipeline/checks.json`, `pipeline/README.md` if it lists the checks

**Interfaces:**
- Consumes: the code from Task 2, and the examples.
- Produces: the check `planted bugs`. A later step adds a bug by adding one patch file.

- [ ] **Step 1: Write four patches** against `backend/src`. The first line of each says `Must fail: ` and the test's name.

  | Patch | The bug | Must fail |
  |---|---|---|
  | `key-kept-per-server.patch` | A login's key is remembered by its server's URL | `each_login_gets_its_own_call` |
  | `current-login-shared.patch` | "The current login" is in one shared place, with a pause before it's used | `many_calls_at_once` |
  | `key-check-skipped.patch` | Any key opens any profile | `a_wrong_key_is_refused` |
  | `profile-ignored.patch` | `find` looks through every profile's logins | `a_tool_is_only_found_in_its_own_profile` |

- [ ] **Step 2: Write `planted_bugs.py`.** For each patch: copy `backend/` and `test-servers/` to `backend/target/planted-bugs/`, apply the patch there, and run only the named test with a `CARGO_TARGET_DIR` in that folder. It fails if a patch doesn't apply, if the code with it doesn't compile, or if the test passes.

  - Never patch the real files. If it's stopped halfway, the bug would stay.
  - Copy files without their old times (`shutil.copyfile`). Cargo goes by time, and would otherwise test the build with the bug before.

- [ ] **Step 3: Show that it can fail.** Run it with a fifth patch that only changes a comment. Expected: it ends with 1 and says that nothing noticed that bug. Delete the patch.

- [ ] **Step 4: Add both checks** to `pipeline/checks.json`: `planted bugs`, which took 58 seconds the first time and 19 after that for three bugs, and

  ```json
  { "name": "forgotten keys", "run": ["go", "run", "github.com/zricethezav/gitleaks/v8@v8.30.1", "git", "--no-banner", "--redact", "."] }
  ```

  Its module still has its old owner's name. It searches what is committed, so it skips `target/` and `node_modules/`. It finds one thing today, a made-up ID in `pipeline/tests/test_review.py`. Allow exactly that text in `.gitleaks.toml`, not the file or the rule.

- [ ] **Step 5: Show that the second one can fail.** In a scratch copy of the repository, commit a made-up GitHub token with random letters. Expected: it ends with 1.

- [ ] **Step 6: Run `python3 pipeline/check_all.py`,** commit, and open the pull request with `Closes #n`.

---

### Task 5: Cloud threads that are ready to build

**Files:**
- Modify: `.claude/cloud-setup.sh`
- Test: `pipeline/tests/test_cloud_setup.py`

**Interfaces:**
- Consumes: `backend/Cargo.lock` with the packages from Task 2.

- [ ] **Step 1: Write the failing test.** The script with a made-up `cargo` and `docker` first in `PATH`, which only write down how they were called, ends with 0 even if both fail, and the hook is there. The test sets its own `HOME`, because the script now writes to it. A slow or broken download must never cost a thread its start.

- [ ] **Step 2: Extend the script,** after the hook:

  - Write `target-dir = "/opt/target"` under `[build]` in `~/.cargo/config.toml`, so every later build in the thread finds the cache without a setting.
  - In `backend/`, run `cargo clippy --all-targets --locked` and `cargo test --no-run --locked`.
  - Start `dockerd`, pull the Postgres image, build `test-servers/`, and stop `dockerd` again.
  - Stop all of it after 200 seconds with `timeout`. The whole script is cut off at 270.

- [ ] **Step 3: See it pass,** and time the script here after emptying `/opt/target` and Docker. Expected: under 200 seconds.

- [ ] **Step 4: Commit, and open the pull request** with `Part of #n`. It changes `.claude/`, so it waits for Gus.

- [ ] **Step 5: After it merged, ask the coordinator to start a new thread** that runs `time cargo test` in `backend` and checks whether the Docker images are still there. Write the times on the issue. If the images aren't kept, take that part out of the script again. Then close the issue.
