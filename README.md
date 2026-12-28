# mcp-proxy

One private place for all your MCP servers and their logins. Sign in to each server once, group logins into profiles, and connect Claude Code, Codex or any other MCP app to a profile with one browser sign-in. A server can have several logins, such as a work and a home account, and every call says which one it uses.

It's a personal project by [Gus](https://github.com/gusmcgee), for one user for now. The code is public, the running app isn't meant to be.

**How far is it?** See the [milestones](https://github.com/gusmcgee/mcp-proxy/milestones). Each is one step that ends with something you can try. There's no app to run until the first one is closed.

## Where things are

| Read | For |
|---|---|
| [docs/design.md](docs/design.md) | What the app does, why, how it's tested, and the order it's built in |
| [CLAUDE.md](CLAUDE.md) | The rules for whoever writes the code, person or agent |
| [Issues](https://github.com/gusmcgee/mcp-proxy/issues) | What is being worked on and what comes next |
| `docs/superpowers/plans/` | How one step was planned. A plan isn't updated afterwards |
| [pipeline/README.md](pipeline/README.md) | What checks and merges a pull request, and the GitHub settings behind it |
| `placeholder/` | A throwaway app the pipeline was tried on |

## How work flows

AI agents write and review the code here. No person reads it, so the tests and reviews have to be able to stop a mistake.

1. **Each step starts with examples,** such as "an app calls a login that isn't in its profile, and it's refused". One agent writes them as tests before the code exists, and Gus approves them.
2. **They sit on a "not built yet" list** until the code makes them pass.
3. **The step is planned and split into issues,** one per result Gus would notice.
4. **An agent picks which ready issue to start,** and a builder opens small pull requests for it. Another agent builds than the one that wrote the tests.
5. **GitHub runs all tests, then Claude reviewers try to break the change.** They report and can't change anything. A problem blocks only with proof, such as a test that fails.
6. **A script counts up the results.** What passes merges by itself. What doesn't goes back to the builder.
7. **When the step's issues are closed, the whole app is reviewed.** What it finds is sorted into fix now, fix in a later step, or close, before the next step starts.

Gus is asked only about changed examples, a changed design, deleted data, changes to the pipeline or the copied skills, and work that stays stuck. The pull request then says "Waits for Gus", and Gus answers with a button there.

## Taking part

Pull requests are limited to collaborators, so ask Gus for access first.

- **To ask for something,** open an issue that says what you want to do and can't. It gets sorted before the next step.
- **To build,** ask what's next and follow `CLAUDE.md`, which Claude Code reads by itself. With the [GitHub command line tool](https://cli.github.com) signed in, the first line lists what is ready, and the second marks the one you pick as yours:

  ```
  GH_TOKEN=$(gh auth token) python3 pipeline/issues.py
  GH_TOKEN=$(gh auth token) python3 pipeline/issues.py --take <number>
  ```

- **To run every check,** run `python3 pipeline/check_all.py`. It needs Python 3, [Rust](https://rustup.rs) and [Go](https://go.dev/dl).

Never put anything about real accounts, devices, networks or servers in this repository, its issues or its pull requests. Everyone can read them.
