# Contributing

Issues, pull requests and comments are limited to collaborators, so ask the [maintainer](https://github.com/gusmcgee) for access first.

Everyone can read this repository, its issues and its pull requests. Never put anything about real accounts, devices, networks or servers in them.

## Asking for something

Open an issue that says what you want to do and can't. If you're a collaborator, Claude gives it a label and a milestone within a few minutes, or asks in a comment what has to be decided first. Any other issue waits until whoever coordinates the work has read it.

## Building

AI agents write and review the code here, and no person reads it. So the tests and reviews have to be able to stop a mistake: each milestone starts with examples that become tests before the code exists, and Claude reviewers try to break every pull request. What passes merges by itself.

1. Read [docs/design.md](docs/design.md), which says what the app does and why, and [CLAUDE.md](CLAUDE.md), the rules for whoever writes the code, person or agent. Claude Code reads the second one by itself.
2. Ask what's next. With the [GitHub command line tool](https://cli.github.com) signed in, this lists the issues that are ready, and then the ones that aren't sorted yet:

   ```sh
   GH_TOKEN=$(gh auth token) uv run .github/pipeline/issues.py
   ```

3. Open a small pull request that says `Part of #n`. From then on the issue counts as yours. A change to documents alone needs no issue.
4. Format what you wrote. This also fixes some lint errors, and lists those in the Python that need you:

   ```sh
   uv run .github/pipeline/formatting.py
   ```

5. Before you push, run the checks your change could break, with the names from [checks.json](.github/pipeline/checks.json). GitHub runs every check that the changed files need before a merge. They need [uv](https://docs.astral.sh/uv/getting-started/installation/), [Rust](https://rustup.rs), [Node.js](https://nodejs.org) and a running [Docker](https://docs.docker.com/get-started/get-docker/):

   ```sh
   uv run .github/pipeline/check_all.py NAME
   ```

[.github/pipeline/README.md](.github/pipeline/README.md) explains what checks and merges a pull request, and when the maintainer is asked.
