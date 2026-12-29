# mcp-proxy

One private place for all your MCP servers and their logins. Sign in to each server once, group logins into profiles, and connect Claude Code, Codex or any other MCP app to a profile with one browser sign-in. A server can have several logins, such as a work and a home account, and every call says which one it uses.

It's a personal project by [Gus](https://github.com/gusmcgee), for one user for now. The code is public, the running app isn't meant to be.

**How far is it?** See the [milestones](https://github.com/gusmcgee/mcp-proxy/milestones). Each is one step that ends with something you can try.

## Try it

On the dashboard you can make profiles and add servers that need no sign-in, but no logins of your own yet. One command starts the app with test servers and two made-up accounts, `work` and `home`. It needs Python 3 and a running [Docker](https://docs.docker.com/get-started/get-docker/), and the first time takes a few minutes:

```
python3 test-servers/try.py start
```

It prints the dashboard's address, the one-time code for its password, and the command that adds the app to Claude Code. If something doesn't work, `python3 test-servers/try.py check` says which part isn't running and what to do. `python3 test-servers/try.py stop` stops everything and deletes its data. None of this touches the real app or its data.

`stop` keeps the built images and Docker's build cache, up to about 4.5 GB, so the next start takes seconds. This frees most of it. It also empties the build cache of your other projects, so their next build takes longer:

```
docker image rm mcp-proxy-try-backend mcp-proxy-try-seed mcp-proxy-try-dashboard mcp-proxy-try-test-server && docker builder prune --all
```

**Forgot the dashboard's password?** This prints a new one-time code to set another with, and signs every browser out. Your apps stay connected. The real app's container is `mcp-proxy-backend-1`:

```
docker exec mcp-proxy-try-backend-1 backend reset-password
```

## Where things are

| Read | For |
|---|---|
| [docs/design.md](docs/design.md) | What the app does, why, how it's tested, and the order it's built in |
| [CLAUDE.md](CLAUDE.md) | The rules for whoever writes the code, person or agent |
| [Issues](https://github.com/gusmcgee/mcp-proxy/issues) | What is being worked on and what comes next |
| `docs/superpowers/plans/` | How one step was planned. A plan isn't updated afterwards |
| [pipeline/README.md](pipeline/README.md) | What checks and merges a pull request, and the GitHub settings behind it |

## How work flows

AI agents write and review the code here. No person reads it, so the tests and reviews have to be able to stop a mistake.

1. **Each step starts with examples,** such as "an app calls a login that isn't in its profile, and it's refused". One agent writes them as tests before the code exists, and Gus approves them.
2. **They sit on a "not built yet" list** until the code makes them pass.
3. **The step is planned and split into issues,** one per result Gus would notice.
4. **An agent picks which ready issue to start,** and a builder opens small pull requests for it. Another agent builds than the one that wrote the tests.
5. **GitHub runs all tests, then Claude reviewers try to break the change.** They report and can't change anything. A second reviewer throws out what is wrong.
6. **A script counts up the results.** What passes merges into `development` by itself. What doesn't goes back to the builder.
7. **When the step's issues are closed, the whole app is reviewed.** What it finds is sorted into fix now, fix in a later step, or close, before the next step starts.
8. **Then `main` moves up to `development`.** So `main` is always the last step that was finished and works.

Gus is asked only about changed examples, a changed design, deleted data and changes to the pipeline or the copied skills. The pull request then says "Waits for Gus", and Gus answers with a button there.

## Taking part

Pull requests are limited to collaborators, so ask Gus for access first.

- **To ask for something,** open an issue that says what you want to do and can't. It gets sorted before the next step.
- **To build,** ask what's next and follow `CLAUDE.md`, which Claude Code reads by itself. With the [GitHub command line tool](https://cli.github.com) signed in, this lists what is ready:

  ```
  GH_TOKEN=$(gh auth token) python3 pipeline/issues.py
  ```

  An issue counts as yours once your pull request is open and says `Part of #n`.

- **To run every check,** run `python3 pipeline/check_all.py`. It needs Python 3, [Rust](https://rustup.rs), [Go](https://go.dev/dl), [Node.js](https://nodejs.org) and a running [Docker](https://docs.docker.com/get-started/get-docker/).

Never put anything about real accounts, devices, networks or servers in this repository, its issues or its pull requests. Everyone can read them.
