# mcp-proxy

One private place for all your MCP servers and their logins. Sign in to each server once, group logins into profiles, and connect Claude Code, Codex or any other MCP app to a profile with one browser sign-in. A server can have several logins, such as a work and a home account, and every call says which one it uses.

You run it yourself, on any host with Docker. It's at an early stage: each copy is for one user and stays private, and several users come later.

**How far is it?** See the [milestones](https://github.com/gusmcgee/mcp-proxy/milestones). Each ends with something you can try, and the [roadmap](docs/design.md#roadmap) has them in order.

## Run it on your own computer

Take the newest version from the [releases](https://github.com/gusmcgee/mcp-proxy/releases). Each is a finished milestone that was tested and reviewed as a whole. `main` is newer, but can hold half a milestone.

On the dashboard you can make profiles and add servers that need no sign-in, but no logins of your own yet. It needs [uv](https://docs.astral.sh/uv/getting-started/installation/), which gets the right Python by itself, and a running [Docker](https://docs.docker.com/get-started/get-docker/) or [Podman](https://podman.io), and the first time takes a few minutes:

```
uv run app.py start
```

It prints the dashboard's address, `http://localhost:8800`, and the one-time code to set its password with. Only your own computer can reach it. It comes back by itself when Docker starts, so let Docker start when you sign in to your computer.

**With Podman,** you still need the command `docker` with its parts Compose and Buildx, but Docker itself can stay off. `start` finds Podman by itself and prints an `export` line. Run that line before the `docker` commands below. After Podman restarts, run `start` again.

| To | Do |
|---|---|
| see which part isn't running, and what to do | `uv run app.py check` |
| stop it | `uv run app.py stop` |
| update it | `git fetch --tags`, `git checkout` with the newest version, such as `v0.1.0`, then `uv run app.py start` again. It builds the new version first, so the app is only gone for some seconds |
| use other ports | Change them in `~/.mcp-proxy/settings.json`, then `start`. Apps then need the new address |

**None of these deletes your data.** The database is in the Docker volume `mcp-proxy_postgres`, and the key that opens its logins is in the folder `~/.mcp-proxy`. Keep that folder: without it the logins can't be opened, and `start` refuses to make a new key for them.

**Forgot the dashboard's password?** This prints a new one-time code to set another with, and signs every browser out. Your apps stay connected.

```
docker exec mcp-proxy-backend-1 backend reset-password
```

**To begin from nothing,** delete all of it. Nothing brings the logins back after this:

```
docker rm --force $(docker ps --all --quiet --filter label=com.docker.compose.project=mcp-proxy)
docker volume rm mcp-proxy_postgres
rm -r ~/.mcp-proxy
```

## Try it

This starts a second copy of the app with test servers and two made-up accounts, `work` and `home`. It can run beside the real one:

```
uv run test-servers/try.py start
```

It prints the dashboard's address, the one-time code for its password, and the command that adds the app to Claude Code. If something doesn't work, `uv run test-servers/try.py check` says which part isn't running and what to do. `uv run test-servers/try.py stop` stops everything and deletes its data. None of this touches the real app or its data.

`stop` keeps the built images and Docker's build cache, up to about 4.5 GB, so the next start takes seconds. This frees most of it. It also empties the build cache of your other projects, so their next build takes longer:

```
docker image rm mcp-proxy-try-backend mcp-proxy-try-seed mcp-proxy-try-dashboard mcp-proxy-try-test-server && docker builder prune --all
```

## Where things are

| Read | For |
|---|---|
| [docs/design.md](docs/design.md) | What the app does, why, how it's tested, and the order it's built in |
| [CLAUDE.md](CLAUDE.md) | The rules for whoever writes the code, person or agent |
| [Issues](https://github.com/gusmcgee/mcp-proxy/issues) | What is being worked on and what comes next |
| `docs/superpowers/plans/` | How one milestone was planned. A plan isn't updated afterwards |
| [pipeline/README.md](pipeline/README.md) | What checks and merges a pull request, and the GitHub settings behind it |

## How work flows

AI agents write and review the code here. No person reads it, so the tests and reviews have to be able to stop a mistake.

1. **Each milestone starts with examples,** such as "an app calls a login that isn't in its profile, and it's refused". One agent writes them as tests before the code exists, and the maintainer approves them.
2. **They sit on a "not built yet" list** until the code makes them pass.
3. **The milestone is planned and split into issues,** one per result you would notice as a user.
4. **An agent picks which ready issue to start,** and a builder opens small pull requests for it. Another agent builds than the one that wrote the tests.
5. **GitHub runs all tests, then Claude reviewers try to break the change.** They report and can't change anything. A second reviewer throws out what is wrong.
6. **A script counts up the results.** What passes merges into `main` by itself. What doesn't goes back to the builder.
7. **When the milestone's issues are closed, the whole app is reviewed.** What it finds is sorted into fix now, fix in a later milestone, or close, before the next milestone starts.
8. **Then it's released,** with a version number and notes. Between two releases, `main` can hold half a milestone.

The maintainer is asked only about changed examples, a changed design, deleted data and changes to the pipeline or the copied skills. The pull request then says "Waits for the maintainer", who answers with a button there.

## Taking part

Issues and pull requests are limited to collaborators, so ask the [maintainer](https://github.com/gusmcgee) for access first.

- **To ask for something,** open an issue that says what you want to do and can't. It gets sorted before the next milestone.
- **To build,** ask what's next and follow `CLAUDE.md`, which Claude Code reads by itself. With the [GitHub command line tool](https://cli.github.com) signed in, this lists what is ready:

  ```
  GH_TOKEN=$(gh auth token) uv run pipeline/issues.py
  ```

  An issue counts as yours once your pull request is open and says `Part of #n`.

- **To run every check,** run `uv run pipeline/check_all.py`. It needs [uv](https://docs.astral.sh/uv/getting-started/installation/), [Rust](https://rustup.rs), [Go](https://go.dev/dl), [Node.js](https://nodejs.org) and a running [Docker](https://docs.docker.com/get-started/get-docker/).

Never put anything about real accounts, devices, networks or servers in this repository, its issues or its pull requests. Everyone can read them.
