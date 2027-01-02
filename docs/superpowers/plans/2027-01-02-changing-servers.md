# Keep working when servers change or fail: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: use executing-plans to build one task of this plan. Nobody ticks its steps: progress goes on the issue.

**Goal:** a profile keeps working when a server speaks an older MCP version, goes silent, breaks off during a call or changes how you sign in, and the dashboard says plainly what went wrong.

**Architecture:** every connection to a server gets a listener of ours, which hands progress and questions to the call they belong to. Each login remembers which MCP version its server speaks. Calls to old servers share one connection per app session and login, all others keep one of their own. Each call leaves a row in the database that says how it ended, and "Activity" reads it from there.

**Tech stack:** as in the design. No new package.

**Spec:** `docs/design.md`. Its tables under "When something breaks" have the words and sentences.

"Old" is MCP 2025-11-25 and before, "new" is 2026-07-28.

## Global constraints

- Never repeat a call whose result is unknown. Opening a connection again is fine if the call wasn't sent on the last one.
- A question reaches only the app session that made the call. If it can't be asked, the server gets `cancel`, never `decline` or `accept`.
- "Nothing was done" is only said when it's certain. An old server asks while its tool already runs, so there only the tool's own answer says what happened.
- What the app is told and what the dashboard shows come from one value.
- Every wait that this plan adds has an end.
- Never log or answer with a key, a token, a client secret, a code or a server's full address.
- Migrations only add, and the version before has to run on the changed database.
- At most 500 changed lines without tests in a pull request.
- Whoever wrote the examples doesn't build the code for them. If an example is wrong, say so on the issue.

## Review focus

1. A new server is slow once. It must not count as an old one from then on (2.1).
2. An app is open when its profile gets its first old server. Its calls go on (2.2).
3. A kept connection died unnoticed. The next call must not be lost on it (2.3).
4. Two calls wait on one old server, and its question doesn't say whose it is. The tool of one is switched off before you answer. The yes does nothing (2.3).
5. The computer's clock jumps during a call. That isn't four minutes of silence (1.1).

## What was tried first

With made-up servers, Claude Code 2.1.358 and Codex 0.180.0, on Linux:

- **An old server's question** mostly comes on the separate stream and names no call. `rmcp` tells the cases apart with `InboundStreamOrigin`.
- **An open app whose profile gets its first old server** loses every call if the new version is refused everywhere. If only `server/discover` is refused, it goes on with the tools it had.
- **When the proxy restarts during a call,** Claude Code says so at once. Codex asks for the rest of the answer, gets an empty 200 from `rmcp` and asks again, for 300 seconds. Switching off `sse_retry` helps only until the app has been shown a question.
- **A server whose computer fell asleep** ends its call after about 30 seconds already, through `reqwest`'s `tcp_user_timeout`. That doesn't help if something in between holds the connection. Then it's silent.

## Order

```mermaid
flowchart LR
  A["1.1 Silence"] --> S["4.1 Save the calls"] --> B["1.2 Cancelling"] --> C["1.3 Stopping"]
  S --> L["1.4 Large answers"]
  S --> W["4.2 Why a login fails"] --> D["4.3 Activity"]
  V["2.1 Which version"] --> P["2.2 Profile"] --> Q["2.3 Old questions"]
  V --> W --> T["2.4, 3.5"]
  B --> Q
  R1["3.1 Accounts"] --> R2["3.2 Permissions"] --> R3["3.3 Client ID"]
  V --> R2
  R4["3.4 Renewals"] --> T --> R6["3.6"]
  R3 --> R7["3.7"]
  W --> R7
```

1.1, 2.1, 3.1 and 3.4 start side by side. 2.3 ends the longest chain and is the riskiest part, so 1.1 and 2.1 go first. Group 5 comes last.

A file belongs to the tasks that list it. Two that are open at once and share one agree on who merges first. Everyone may touch a `mod` line, a field in `App`, a planted bug that no longer applies, `not-built-yet.txt` (lines only leave) and `api.gen.ts` (made with `node write-api-types.ts`).

| Task | Issues | In `backend/src` | Tests and others | After |
|---|---|---|---|---|
| 1.1 | | `upstream/listener.rs` (new), `upstream.rs`, `prompts.rs`, `tools.rs`, `clock.rs` | `waiting.rs` (new) | |
| 1.2 | | `upstream/listener.rs`, `prompts.rs` | `waiting.rs`, `prompts.rs` | 4.1 |
| 1.3 | #177, #430 | `stopping.rs` (new), `main.rs`, `sessions.rs`, `sessions/questions.rs`, `forward.rs`, `prompts.rs` | `stopping.rs` (new), `forward.rs`, `docs/running.md` | 1.2 |
| 1.4 | | `upstream.rs`, `upstream/odd_answers.rs`, `upstream/failure.rs`, `prompts.rs`, `sessions.rs`, `check.rs` | `waiting.rs`, `docs/running.md` | 4.1, 2.1 |
| 2.1 | #307 | `upstream.rs`, `upstream/too_long.rs` (becomes `odd_answers.rs`), `upstream/failure.rs`, `tools.rs`, `check.rs`, `store/{logins,tools}.rs`, `signin/flow.rs`, `api/logins.rs`, `bin/seed.rs`, a migration | `versions.rs` (new), `store.rs` | |
| 2.2 | | `proxy.rs`, `store/profiles.rs` | `versions.rs` | 2.1 |
| 2.3 | | `upstream/kept.rs` (new), `upstream/{listener,odd_answers}.rs`, `upstream.rs`, `prompts.rs`, `sessions.rs`, `sessions/questions.rs`, `api/apps.rs`, `main.rs` | `old_questions.rs` (new) | 1.2, 2.2 |
| 2.4 | #413 | `tools.rs` | `tools.rs` | 4.2 |
| 3.1 | #319 | `signin/flow.rs`, `signin/oauth.rs`, `signin/oauth/finding.rs`, `api/sign_ins.rs` | `sign_ins.rs`, `dashboard/src/routes/signed-in.tsx` | |
| 3.2 | #329, #412 | `signin/flow.rs`, `store/sign_ins.rs`, `api/{sign_ins,logins}.rs` | `sign_ins.rs`, `dashboard/src/logins/` | 2.1, 3.1 |
| 3.3 | #337 | `signin/flow.rs`, `store/sign_ins.rs`, `api/logins.rs` | `sign_ins.rs` | 3.2 |
| 3.4 | #429, #338 | `signin/access.rs` | `access_on_calls.rs` | |
| 3.5 | #410 | `signin/access.rs`, `signin/oauth/access.rs`, `upstream/failure.rs` | `access_on_calls.rs`, `problems.rs`, `dashboard/src/home/problem.tsx` | 3.4, 4.2 |
| 3.6 | #411 | `signin/oauth.rs`, `signin/oauth/{finding,access}.rs` | `oauth/finding.rs`, `sign_ins.rs` | 3.1, 3.5 |
| 3.7 | #409 | `api/sign_ins.rs`, `signin/flow.rs`, `upstream/failure.rs` | `sign_ins.rs`, `dashboard/src/logins/` | 3.3, 4.2 |
| 4.1 | #431 | `store/calls.rs` (new), `calls.rs` (new), `prompts.rs`, `tools.rs`, `upstream/failure.rs`, `upstream/too_long.rs`, `main.rs`, a migration | `calls.rs` (new) | 1.1 |
| 4.2 | #336, #308, #310, #392 | `upstream/failure.rs`, `tools.rs`, `check.rs`, `store/logins.rs`, `api/logins.rs` | `problems.rs`, `dashboard/src/home/problem.tsx` | 2.1, 4.1 |
| 4.3 | | `api/calls.rs` (new) | `calls.rs`, `dashboard/src/routes/{root,activity}.tsx`, `dashboard/src/activity/` (new) | 4.2 |
| 5.1 | | | `hard.rs`, `backend/planted-bugs/` | groups 1 to 4 |
| 5.2 | | | `conformance.rs` (new), `test-servers/conformance.ts` | 2.3 |
| 5.3 | | | `docs/running.md` | 5.1, 5.2 |

## Shared interfaces

The task in brackets writes it. Whoever has to change one says so on the open issues that use it.

```sql
-- 2.1
alter table logins add speaks text check (speaks in ('old', 'new'));   -- null: not known yet

-- 4.1
create table calls (
  id bigint generated always as identity primary key,
  began_at timestamptz not null,
  took_ms bigint,
  login_id bigint references logins on delete set null,
  login text not null,
  profile text not null,
  app text not null,
  tool text not null,
  outcome text check (outcome in ('worked', 'asked', 'tool_error', 'stopped', 'not_done', 'not_known')),   -- null while it runs
  reason text
);
create index on calls (began_at);
```

```rust
// clock.rs (1.1): goes on evenly when the computer's time is set. Debug builds add the seconds in the file TEST_RUNNING_CLOCK.
pub fn running() -> std::time::Duration;

// upstream/listener.rs (1.1)
pub struct Listener { /* rmcp's ClientHandler, with the waiting calls in the order they were sent */ }
pub enum Heard {
  Progress(ProgressNotificationParam),
  Question { form: ElicitRequestParams, names_this_call: bool, taken_back: CancellationToken, answer: oneshot::Sender<ElicitResult> },   // 2.3
}
pub struct Sent { /* rmcp's RequestHandle, and a receiver of `Heard` */ }
impl Connection {
  pub async fn send(&self, tool: &str, request: ClientRequest, options: PeerRequestOptions) -> Result<Sent, ServiceError>;   // `tool` as the app calls it
}

// store/calls.rs and prompts.rs (4.1)
pub enum Outcome { Worked, Asked, ToolError, Stopped, NotDone(Reason), NotKnown(Reason) }
pub enum Reason { Silent, CutOff, ServerError, Unusable, TooLarge, AppStopped, AppEnded, Unreachable, Refused, MoreAccess, CantShow, NotSupported, NobodyAnswered, NotAllowedAnymore, OwnProblem }
pub struct Ended { pub told: Result<CallToolResponse, ErrorData>, pub outcome: Outcome }

// stopping.rs (1.3)
pub enum Stage { Running, FinishingCalls, EndingCalls }
impl Stopping {
  pub fn go_to(&self, stage: Stage);
  pub async fn reaches(&self, stage: Stage);
}

// upstream.rs (2.1)
pub enum Speaks { Old, New }
pub async fn tools(clients: &Clients, url: &Url, credential: &Credential, known: Option<Speaks>) -> Result<(Vec<Tool>, Speaks), Failure>;
// `Login` gets `speaks: Option<Speaks>`, and `save_tools` and `NewLogin` take it along.

// upstream/kept.rs (2.3)
impl KeptConnections {
  pub async fn get(&self, app: &Arc<App>, session: &str, login: &Login, shows_forms: bool) -> Result<Arc<Connection>, Failure>;
  pub async fn end_session(&self, session: &str);
  pub async fn end_unused(&self);
}
```

| Request | Change | Task |
|---|---|---|
| `POST /api/sign-ins/finish` | `before: string \| null`, the account that the login had until now | 3.1 |
| `GET /api/logins` | `permissions: string`, all that the next sign-in would ask for | 3.2 |
| `POST /api/logins/{id}/sign-in` | takes `permissions?: string` | 3.2 |
| `GET /api/logins` | `reason` gets `refused_list` and `forwarder_gone` (4.2), `sign_in_silent` (3.5) | |
| `GET /api/calls/problems?after=ID` | `{ calls: number, newest: number \| null, missing: number }`, the problems after that call | 4.3 |
| `GET /api/calls?only_problems=true&before=ID` | 100 calls, newest first | 4.3 |

The test servers have what the examples need: `/end-work`, `/report`, `/did`, `/working`, `/told-to-stop`, `/refuse-methods`, and `old: "refuses"`, `"says nothing"` or `"answers empty"`. `be_silent_for(seconds)` in `common/proxy.rs` moves both clocks. Add what your own tests need.

---

## 1 Calls that don't end well

### Task 1.1: Silence

Examples: `a_silent_call_ends`, `a_server_that_falls_asleep_comes_back`.

- [ ] `Listener` declares no capabilities and answers no question until 2.3, as today.
- [ ] `Connection::send` holds an async lock while it sends and notes the request's id and progress token. The listener takes the same lock before it looks for a call, so nothing arrives before its call is known. An entry goes when its `Sent` is dropped.
- [ ] `Sent` waits on the handle's own receiver, because `await_response` would use up the handle that cancelling needs.
- [ ] `prompts.rs` looks at `clock::running()` every second. After 240 seconds without an answer or progress for this call, it cancels the call at the server and ends it. Cancelling has five seconds and a task of its own, because a hanging connection can't take a message either.
- [ ] The app hears: "The login "work" said nothing for four minutes, so it isn't known whether the call went through. Check that before you try again." That saves no problem. It starts `read_in_the_background`, also if the last list is under a minute old, and no answer there sets "Can't reach".
- [ ] Tests: progress every three minutes keeps a call going for ten; `TEST_CLOCK` moved by an hour ends nothing; the record shows a silent call once; an old app goes away during twenty silent calls, and after four minutes the server has no connection from the proxy left.

### Task 1.2: Progress and cancelling

Examples: `a_stopped_call_stops_at_the_server`, `a_long_call_can_take_its_time`.

- [ ] Progress goes to the app with the app's own token, if it gave one. A number that isn't higher than the last is dropped, because `rmcp` can hand messages over out of order. Passing it on may take a second at most.
- [ ] When `context.ct` is cancelled, `RequestHandle::cancel` ends the call at the server. Look at it once more right before sending, because connecting can take ten seconds.
- [ ] A new app that closes its stream [has cancelled the call](https://modelcontextprotocol.io/specification/2026-07-28/basic/utilities/cancellation). An old one [hasn't](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports), so its call goes on.
- [ ] Tests: that, for each pair of app and server; cancelled while connecting, the record stays empty; one of four calls is cancelled and only that one ends; a cancelled call on a silent server leaves no connection.

### Task 1.3: Stopping and restarting

Example: `a_restart_lets_calls_finish`. Two pull requests.

- [ ] **Stopping (#177).** On SIGTERM both listeners take no more connections, and the answers to `GET` end at once. Wrap their body in `sessions.rs`, because `rmcp`'s `cancellation_token` would end calls too.
- [ ] After seven seconds, each call that still runs is cancelled at its server and gets the message for an unknown result. If a new server only waits for a person's answer, nothing was done, and the message says so. `main` waits until the servers are told and the calls saved, nine seconds at most, because Docker kills it after ten. `finish_and_stop` for renewals runs beside this.
- [ ] The forwarder ends once no request but a `GET` has run for a second, nine seconds at most. Until then it still takes new ones, because a running call may need a second request.
- [ ] Tests: nothing runs and five apps are connected, both processes end within two seconds; a call of three seconds gets its answer, also from a `localhost` server; one of 20 seconds gets its message, and an old server was told; an app session goes on after the restart.
- [ ] `docs/running.md`: stopping and updating give calls up to seven seconds.
- [ ] **A restart that nobody announced (#430).** In `sessions/questions.rs`, `create_stream` adds to each event's number a random name for this run of the proxy and the request's id, URL-encoded because it comes back in a header. `resume` goes on as today if the run is this one. If not, or if `rmcp` no longer knows the stream, it answers that request: "The proxy was restarted during this call, so it isn't known whether it went through. Check that before you try again." Numbers of the separate stream stay as they are, and so does `sse_retry`.
- [ ] Tests with an old app that asks for the rest: killed before anything was shown, and after a question; only the connection broke, and the answer still comes; a request whose id has a quote, a space and a letter outside ASCII. By hand with Codex.

### Task 1.4: Large answers

Example: `an_answer_over_the_limit_ends_only_its_call`.

- [ ] `MAX_MESSAGE` goes. Answers have `rmcp`'s own limit of 16 MiB. `sessions.rs` sets the same for requests from apps, because `rmcp` would take only 4. A list keeps its 2 MB.
- [ ] `odd_answers.rs` notes which request the large answer was for, also on a stream that was picked up again, where it remembers which request each event id belongs to. If it can't tell, it leaves no note.
- [ ] The app hears: "The server of the login "work" sent an answer that is too big. It can have up to 16 MB. The call may have gone through, so check that before you try again." The login gets no problem.
- [ ] Tests: just under and just over the limit, as JSON, as an event and on a stream that was picked up again; a request of 15.9 MB; after a large answer, the next failure on the same connection has its own message.
- [ ] `docs/running.md` names the limit.

## 2 Old and new servers

### Task 2.1: Which version a server speaks

Example: `an_old_server_can_be_added`.

- [ ] A list or a new login finds out, in ten seconds as today. `server/discover` first. No connection, a bad certificate, 401, 403 or a redirect is the answer. If it works, the server is new. Anything else leads to `initialize` on a connection of its own. After four seconds of silence `initialize` starts beside it. If that works first, `server/discover` still has until the eighth second, because a new server may only be slow. The last two seconds are for the tools. If neither works, the message is the one for `initialize`, unless that never got an answer.
- [ ] When `initialize` has worked, the server is old after a JSON-RPC error, 404, 405, 501 or an empty 202. After any other answer, such as 500, 503 or an error without an id, `server/discover` is asked once more, and the server is old only if that fails again. After silence it's old too, unless it's known as new. An old one becomes new as soon as `server/discover` works.
- [ ] Decide on `rmcp`'s `ClientInitializeError`, because `Failure` no longer tells an empty 202 from a broken connection.
- [ ] `too_long.rs` becomes `odd_answers.rs`. It sees a body before `rmcp` drops its status, so it reports an error without the request's id as one of the server (#308). `"5"` counts as the id 5.
- [ ] Only a list changes `speaks`, in the statement that saves the tools. A call uses what's known. If opening fails in a way that would make a list try the other version, it does too, because nothing was sent yet.
- [ ] Tests in `versions.rs` with a scripted server: each way to turn down `server/discover`; a server that takes both versions and answers `server/discover` after six seconds, or once with 500, or with 503 and an error without an id, is new, both when it's added and later; one that always answers 500, or 400 without an id, becomes old; old to new and back between two lists, with a call in between; a 401 sends no `initialize`.

### Task 2.2: What a profile offers

Example: `old_and_new_servers_share_a_profile`.

- [ ] If one login of the profile has `speaks = 'old'`, `discover` in `proxy.rs` answers `ErrorData::method_not_found::<DiscoverRequestMethod>()`. `supported_protocol_versions` stays, so every other new request still works.
- [ ] Tests: after the last old login left, `server/discover` works again; a new app's call to an old server's tool works, and that server is told that the app shows no questions.
- [ ] By hand: Claude Code stays open while an old login is added and removed, and calls a new server's tool after each.

### Task 2.3: Questions of old servers

Examples: `an_old_servers_question_reaches_me`, `two_apps_never_get_each_others_questions`. Two pull requests.

**Kept connections**

- [ ] An old login called from an app session gets a connection found by the session's id and the login's id. Two first calls at once open one. It declares forms only if the app shows them.
- [ ] It's closed when the app says goodbye (`DELETE`) or is removed, when the address, key or access changed (compare a hash), and after 30 minutes without a call. `rmcp`'s `close_session` isn't that moment: it comes after five quiet minutes, while the session lives on in the database.
- [ ] Before a call, `ping` it with five seconds to answer, unless another call is running on it. Anything but a result or an error with the ping's id opens a new one.
- [ ] A new connection's first call waits until the separate stream's `GET` has its answer, or an early question is lost and the call hangs.
- [ ] `retry_config` gets a `max_delay` of two seconds and no limit on tries. `rmcp` never opens the separate stream again after a first `GET` that failed or an event over the limit. `odd_answers.rs` notes both, and the next call gets a new connection. 405 is fine: that server has no such stream.

**Questions**

- [ ] A question goes to the call in `InboundStreamOrigin`, or to the oldest one that waits on this connection. `prompts.rs` asks it from inside that call, with the login's label in front. If that call ends before its app was shown the question, the next oldest asks.
- [ ] A question without a call can belong to any call that waits there. While it's open, the four minutes stand still for all of them. The answer of the asking call is held back until the question is over, two minutes at most. A yes counts only if `still_allowed` lets every one of them through and their login is the one that asked.
- [ ] After each question the four minutes start again. If the server takes its question back (`taken_back`), it ends.
- [ ] The server gets `cancel` if the yes doesn't count, no call waits, the call is cancelled or the session ends. The call then waits on for the tool's own answer.
- [ ] `rmcp` refuses questions that aren't forms by itself. One test.
- [ ] Tests in `old_questions.rs`: both ways of asking, each accepted, declined and left alone; a server that remembers something for one app session and not for another; it restarts between two calls; a question while nothing runs; two calls at once, each answer to its own question; the quick one is done while the slow one's question is open, answered and never answered; one of their tools is switched off meanwhile; a question taken back; the separate stream is cut and a question comes three seconds later; the first `GET` fails and the next call gets its question.

### Task 2.4: Apps that start together (#413)

- [ ] Requests that come while a login's first list is being read wait for it too, two seconds at most for all logins together. The first waits ten, as today. Later ones don't wait.
- [ ] Tests: three apps at once and a server that takes 300 ms per request, all get its tools; with a silent server the second app gets the other tools after two seconds, and a later one at once.

## 3 Logins that need a repair

### Task 3.1: Renamed accounts (#319)

Example: `a_renamed_account_asks_me`.

- [ ] `is_same` gets a third result, can't tell: the issuers differ, or the server gives each client ID its own numbers and the client ID changed. For that, `AuthServer` gets `only_pairwise`, true if `subject_types_supported` is only `pairwise`, and false in sign-ins saved before.
- [ ] Can't tell leads to "Keep", and nothing is saved before that. Different is refused as today. Email addresses are never compared. For a new login, such an account is named in `may_be_the_same`.
- [ ] The page says: "Until now **work** was for OLD. The server names its accounts differently now, so the proxy can't tell if this is the same one. Keep it only if it is." With `before` null it says what it says today.
- [ ] The planted bug `any-account-signs-in-again` still turns a test red.

### Task 3.2: Permissions (#329, #412)

Example: `a_logins_permissions_can_change`.

- [ ] "Change permissions" in the menu of a login that signs in on a page. Its field holds all that the next sign-in would ask for. What's typed takes the place of all of it, once that sign-in has worked. Empty means what the server suggests.
- [ ] A refused permission says: "This server refuses a permission that was asked for, so nothing was saved. Change the login's permissions, then sign in again."
- [ ] What `untried` gained while the sign-in page was open is kept when it's saved (#412). Read and save with the version, as `save_sign_in` does.
- [ ] Tests: a server that shows its refusal on its own page and never sends you back can be signed in to again with other permissions; a tool needs more while the page is open, and the sign-in after this one gives it.

### Task 3.3: A shared client ID (#337)

Example: `a_shared_client_id_is_corrected_once`.

- [ ] When a sign-in with a typed client ID has worked, every other login with the same issuer and typed ID gets the same secret. Their access stays, their problem `client_id` goes, and `access_version` rises, so that a late refusal of the old secret doesn't count.
- [ ] A renewal that is saved at the same moment isn't lost: save with the version that was read, and read again if it changed.
- [ ] IDs that the proxy registered are never shared. "Client ID from" lists logins without a problem first.

### Task 3.4: Renewals (#429, #338)

Two pull requests.

- [ ] **#429 first.** A call's one renewal counts only if the server was really asked for it. If newer access was already saved, `renew_if_still_old` returns without asking, and the call may still renew once. Test: an old app's question stays open until the access ran out, another call renews it, that runs out too, and then the yes works.
- [ ] **#338.** After a clear no to a renewal, calls in the next minute get their message without asking again. After a minute one call asks. No answer isn't a no, and a new sign-in counts at once. Test: ten calls, one request. A minute later, one more.

### Task 3.5: A sign-in that moved (#410)

- [ ] If the saved address for access answers 404, 405, 410 or a redirect, read the published information once more. The same issuer with another address: renew there, and save that address with the new access. Another issuer: a new sign-in is needed. Nothing changed: no answer, as today. Never follow the redirect, and never ask twice after a 5xx or silence, because the token may be used up.
- [ ] If the sign-in server doesn't answer, the reason is `sign_in_silent`, and neither the app nor the page blames the MCP server.
- [ ] Tests: moved, with a 404 and with a redirect; moved to another issuer; only the sign-in server is down, then back.

### Task 3.6: Servers that call themselves 127.0.0.1 (#411)

- [ ] `is_part_of` and `is_same_issuer` treat `localhost`, `127.0.0.1` and `[::1]` as one host if scheme and port are the same. `resource` is sent as the server said it.
- [ ] If the answer to a registration says how the secret is sent, that goes before the published information. `Client` keeps it.
- [ ] `information_for_another_server_is_refused` expects the opposite for this one case. Its others stay, and another port joins them.

### Task 3.7: A login without a key that needs a sign-in (#409)

- [ ] `POST /api/logins/{id}/sign-in` takes a login without a key too. It starts like a new sign-in and ends by changing this login. Until then the login stays as it was.
- [ ] The menu has "Sign in" beside "Add key", and the message to the app names both. A server without a sign-in page says so and offers a key.
- [ ] Tests: after the sign-in the switches are the same; given up half-way, nothing changed.

## 4 Show what went wrong

### Task 4.1: Save the calls

- [ ] A row is written when a call starts and finished when it ends, through a queue of 1,000. A call never waits for it or fails because of it. What can't be saved counts as `missing` and goes into the log. If only the end is lost, the row goes.
- [ ] `prompts.rs` and `upstream/failure.rs` return `Ended`. What apps are told stays the same, except as below.
- [ ] A JSON-RPC error of the server is `tool_error`, like a result with `isError`. An error without the request's id, and "Session expired (HTTP 404)" with -32603, which `rmcp` makes itself, are `not_known`.
- [ ] An old server may answer 400 instead of 404 for a session it forgot. If `too_long.rs` gets that for a stream it continues (`last_event` is set), it reports `SessionExpired`. Otherwise `rmcp` asks again every half second without an end. Test with 404 and 400: a server that numbers its events restarts during a call, and the app hears within seconds that the result isn't known.
- [ ] Once an answer to a question has gone to the server, later rounds no longer say "so nothing was done" (#431), and the row is `not_known`. An answer that's refused before it's sent says "so your answer wasn't passed on". Test: the server acts after the first yes, and the second question ends with an error, a deleted login and a removed app.
- [ ] A cancelled call is always `stopped`, also while a question is open.
- [ ] At the start, rows without an outcome become `not_known` with `app_ended`. Rows older than seven days are deleted then, and once an hour.
- [ ] Tests in `calls.rs`: each reason that can happen by then, where the server's record agrees; the process is killed during a call; the database stops during a call, which works all the same; a deleted login keeps its rows; a made-up key, address, input, answer and question are in no column.

### Task 4.2: Why a login doesn't work (#336, #308, #310, #392)

Example: `a_login_refused_for_a_moment_comes_back`.

- [ ] A refused list still sets "Needs sign-in", now with the reason `refused_list`, and a good list clears the two together. A refused call takes the reason away, and then only a working call or new access clears it. A refused list changes nothing about that. The page says the same in both cases.
- [ ] An error of the server that comes as a JSON-RPC error becomes `Failure::ServerError`, with the status that `odd_answers.rs` noted. What the server said with it goes to the app, but isn't saved.
- [ ] "invalid www-authenticate header value" from `rmcp` is a refusal (#310).
- [ ] If the forwarder can't be reached, the reason is `forwarder_gone`.
- [ ] `problem.tsx` gets the design's new sentences, and "so its tools are from" (#392).
- [ ] One test in `problems.rs` for each.

### Task 4.3: "Activity"

Examples: `a_failed_call_is_on_the_dashboard`, `ordinary_calls_arent_problems`, and `a_call_lost_in_a_restart_is_on_the_dashboard`, which also needs 1.3: whichever merges second takes it off the list. Two pull requests: the sign in the menu, then the page.

- [ ] "Activity" in the menu looks like "Logins" and reads out as "Activity 3 with a problem". `Pages` in `root.tsx` asks for it with `TEN_SECONDS`. The newest call you've seen is kept in the browser, beside the session.
- [ ] The page starts with the problems, and "All calls" shows the rest. With none the list is empty, and nothing says that all is well. A call that failed because of its login links to it. Times use `When`. It loads again when the newest call changed.

## 5 Everything together

### Task 5.1: Hard tests

- [ ] A random test in `hard.rs`: two old apps with two sessions each and one new app, three logins on old servers and two on new ones, two of them on the same server. Calls ask, report progress, are cancelled, go silent or lose their server, and servers and the proxy restart. By the servers' records, no call arrives twice, each comes from the login it named, and each yes reached its own session's question. "Activity" agrees. Fixed order on pull requests, `TEST_SEED` gives another.
- [ ] Planted bugs, each caught by a named test: a kept connection found by the login alone; the new version refused everywhere; a silent call sent again; a question declined when nobody can be asked; progress given to another call; silence that makes a server old; a failed call saved as "Not done" although the record shows it.

### Task 5.2: MCP's official tests

- [ ] The server part of `@modelcontextprotocol/conformance`, which is installed already, runs against the proxy with one old and one new test server behind it, once for each version, inside the backend tests. What can't pass because of the labels in front of tool names is listed with its reason, as in `test-servers/conformance.ts`.

### Task 5.3: Rehearsal and security check

- [ ] A fresh agent does every example by hand with real Claude Code and Codex, and updates the app while a call to a `localhost` server runs.
- [ ] A second one tries to get another app's questions or sessions, another login's account, secret or permissions, and anything private out of the saved calls.
- [ ] `docs/running.md`: after an old server was added, open your apps again. An app that speaks only the new version needs a profile without old servers.
