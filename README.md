# mcp-proxy

One private place for all your MCP servers and their logins. Sign in to each server once, group logins into profiles, and connect Claude Code, Codex or any other MCP app to a profile with one browser sign-in. A server can have several logins, such as a work and a home account, and every call says which one it uses.

You run it yourself, on any host with Docker. It's at an early stage: each copy is for one user and stays private, and several users come later.

**How far is it?** See the [milestones](https://github.com/gusmcgee/mcp-proxy/milestones). Each ends with something you can try, and the [roadmap](docs/design.md#roadmap) has them in order.

## Run it on your own computer

On the dashboard you can make profiles and add servers that need no sign-in, but no logins of your own yet. All it needs is [Docker](https://docs.docker.com/get-started/get-docker/) with Compose 2.39 or newer, which `docker compose version` shows. Compose 2.37 and 2.38 have a bug: after an update they keep the old version running. The first start takes a few minutes:

```
docker compose up -d
```

Then open the dashboard at http://localhost:8800. It asks for a one-time code, which is in the backend's log:

```
docker compose logs backend
```

Only your own computer can reach it. It comes back by itself when Docker starts, so let Docker start when you sign in to your computer.

| To | Do |
|---|---|
| see what runs | `docker compose ps --all`. The parts `secrets` and `database-user` do one job and end, so `Exited (0)` is right for them |
| see why something doesn't run | `docker compose logs`, with the part's name behind it |
| stop it | `docker compose stop` |
| update it | `git pull`, then `docker compose up -d` again. It builds the new version first, so the app is only gone for some seconds |
| use other ports | Put `DASHBOARD_PORT=9000` and `APP_PORT=9001` in a file `.env` next to `compose.yaml`, then `docker compose up -d`. Apps then need the new address |
| set a new password | `docker compose exec backend backend reset-password` prints a one-time code for it, and signs every browser out. Your apps stay connected |

**None of these deletes your data.** It's in three Docker volumes: `mcp-proxy_postgres` has the database, `mcp-proxy_key` the key that opens its logins, and `mcp-proxy_passwords` the database's passwords. Without the key the logins can't be opened, so the app doesn't start if the database is there and the key isn't.

**To begin from nothing,** delete all of it. Nothing brings the logins back after this. It also helps if the very first start was interrupted and the database doesn't come up:

```
docker compose down
docker volume rm mcp-proxy_postgres mcp-proxy_key mcp-proxy_passwords
```

## Try it

This starts a second copy of the app with test servers and two made-up accounts, `work` and `home`. It can run beside the real one and has its own data:

```
docker compose -f test-servers/try.yaml up -d
docker compose -f test-servers/try.yaml logs backend
```

The second command shows the one-time code for its dashboard, http://localhost:8810. A test server to add there is `http://open-server:8000/mcp`.

The two accounts are in a profile. This connects Claude Code to it:

```
claude mcp add --transport http mcp-proxy-try http://localhost:8811/p/try/mcp --header "Authorization: Bearer made-up-key-app"
```

Ask Claude Code to send one message from work and one from home. http://localhost:8812/record shows which account each of them really used.

If something doesn't work, `docker compose -f test-servers/try.yaml ps --all` shows which part doesn't run, and `logs` in place of `ps --all` shows why. `Exited (0)` is right for `secrets`, `database-user` and `seed`. Starting again from nothing helps if you can't tell: delete the copy, then start it.

To delete the copy and its data:

```
docker compose -f test-servers/try.yaml down
docker volume rm mcp-proxy-try_postgres mcp-proxy-try_key mcp-proxy-try_passwords
```

The images and Docker's build cache stay, up to about 4.5 GB, so the next start takes seconds. This frees most of it. It also empties the build cache of your other projects, so their next build takes longer:

```
docker image rm mcp-proxy-try-backend mcp-proxy-try-seed mcp-proxy-try-dashboard mcp-proxy-try-test-server
docker builder prune --all
```

## Where things are

| Read | For |
|---|---|
| [docs/design.md](docs/design.md) | What the app does, why, how it's tested, and the order it's built in |
| [CLAUDE.md](CLAUDE.md) | The rules for whoever writes the code, person or agent |
| [Issues](https://github.com/gusmcgee/mcp-proxy/issues) | What is being worked on and what comes next |
| `docs/superpowers/plans/` | How one milestone was planned. A plan isn't updated afterwards |
| [.github/pipeline/README.md](.github/pipeline/README.md) | What checks and merges a pull request, and the GitHub settings behind it |

## How work flows

AI agents write and review the code here. No person reads it, so the tests and reviews have to be able to stop a mistake.

1. **Each milestone starts with examples,** such as "an app calls a login that isn't in its profile, and it's refused". One agent writes them as tests before the code exists, and the maintainer approves them.
2. **They sit on a "not built yet" list** until the code makes them pass.
3. **The milestone is planned and split into issues,** one per result you would notice as a user.
4. **An agent picks which ready issue to start,** and a builder opens small pull requests for it. Another agent builds than the one that wrote the tests.
5. **GitHub runs all tests, then Claude reviewers try to break the change.** They report and can't change anything. A second reviewer throws out what is wrong.
6. **A script counts up the results.** What passes merges into `development` by itself. What doesn't goes back to the builder.
7. **When the milestone's issues are closed, the whole app is reviewed.** What it finds is sorted into fix now, fix in a later milestone, or close, before the next milestone starts.
8. **Then `main` moves up to `development`.** So `main` is always the last milestone that was finished and works.

The maintainer is asked only about changed examples, a changed design, deleted data and changes to the pipeline or the copied skills. The pull request then says "Waits for the maintainer", who answers with a button there.

## Taking part

Issues and pull requests are limited to collaborators, so ask the [maintainer](https://github.com/gusmcgee) for access first.

- **To ask for something,** open an issue that says what you want to do and can't. It gets sorted before the next milestone.
- **To build,** ask what's next and follow `CLAUDE.md`, which Claude Code reads by itself. With the [GitHub command line tool](https://cli.github.com) signed in, this lists what is ready:

  ```
  GH_TOKEN=$(gh auth token) uv run .github/pipeline/issues.py
  ```

  An issue counts as yours once your pull request is open and says `Part of #n`.

- **To run every check,** run `uv run .github/pipeline/check_all.py`. It needs [uv](https://docs.astral.sh/uv/getting-started/installation/), [Rust](https://rustup.rs), [Node.js](https://nodejs.org) and a running [Docker](https://docs.docker.com/get-started/get-docker/).

Never put anything about real accounts, devices, networks or servers in this repository, its issues or its pull requests. Everyone can read them.
