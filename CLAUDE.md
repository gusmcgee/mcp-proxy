# MCP Trunk

Read `docs/design.md` before you plan or build. It says what the app does, why, and how it's tested.

## Direction

Now, each copy of the app has one user, who can have several logins to one server. Several users come later, then maybe public access. Build nothing for those yet: no user tables, roles, sign-up or public hosting. But keep them possible:

- Logins and profiles are stored in the database, not in config files or globals.
- Logins never share a connection to a server.
- Every profile URL needs a key and the dashboard a login, even on `localhost`.

## Writing

- This repository is public. Nothing in it, its issues or its pull requests names anyone's devices, network, accounts or real servers.
- Write for any reader: "the maintainer" or "you", milestones by name, and the plan as it is now, not its history.
- `docs/design.md` is the only description of the app. Where a skill asks for a spec, change the design instead.
- A change in what the app does goes into the design first, in its own pull request. Its code comes after that merges, because reviewers judge by the merged design.
- When a change makes something in a document untrue, correct it in the same pull request. Plans stay as they were.
- Progress and rulings go on the issue, not in a document. Don't tick boxes in plans.
- A leftover gets an issue of its own. Nobody looks again at a closed issue or a merged pull request.

## Who decides

- Agents make the decisions that need judgment: the code, the architecture, what to work on. Scripts and settings do the chores. Never write a script or a fixed rule that takes over a decision.
- If a script does that, or stops something that is right, file an issue about it. Don't work around it.
- No duct tape: nothing that works only by a trick, by misusing a feature or by keeping something in an odd state. Do it the plain way or leave it out.

## Checks

- Before you push, run the checks your change could break: `uv run .github/pipeline/check_all.py NAME`, with the names from `checks.json`. GitHub runs every check that the changed files need before a merge, so that's enough where a skill asks for the full test suite.
- Run Python only through `uv run`, never `python3` or `pip`.
- Every test must fail when the code it covers is wrong.
- Test every behavior and edge case that matters, but don't test the same thing twice. Make tests, builds and CI as fast as you can without letting more bugs through.
- A library has to earn its place: only common, well-supported ones, and only when they save more than a few lines. Say in the pull request what a new one does and why it's needed.
- If the check for known security holes names a package, update it in your pull request, also if you didn't add it. If there's no fix yet, add an exception to an `osv-scanner.toml` next to the lock file.
- If the check for forgotten keys finds a real one, tell the maintainer at once so that it gets replaced, and restart the branch without it. Deleting it in a later commit doesn't help. Allow a made-up one by its exact text in `.gitleaks.toml`.

## Comments

Don't write comments: they go stale quietly, while wrong code and tests fail loudly. Say it with a name, a type, a test, or the text of an error, a log line or a workflow step. The only exception is a constraint from outside this repo, such as a library's bug, a limit of GitHub or a protocol's rule, when it forces code that would otherwise look wrong. How our own code works is never a reason for a comment.

Never edit a merged migration, not even its comments: the app then refuses to start on an existing database. Number a new one with the current time, `date -u +%Y%m%d%H%M%S`, so that no two get the same number. Plans leave the number out.

## Working alone

The skills expect someone who answers. Here nobody does, so these rules come before theirs:

- An issue is the approval to build it. Don't ask anyone to approve a design or a plan, to pick an option or to allow a worktree.
- Ask the maintainer only about breaking a rule under "Direction", departing from the design or the approved examples, deleting stored data, or what a **Waits for the maintainer** comment asks.
- Build only the next task of the issue's plan, with `executing-plans` but without its final review, because GitHub reviews every pull request. After it merges, restart your branch from `main` for the issue's next task.
- Push often. What isn't pushed is lost when your machine stops.
- After a third **Blocked** in a row, stop pushing and ask the coordinator for a fresh thread. The fresh thread pushes to the same pull request's branch, which the maintainer allows.

## Pull requests

- `uv run .github/pipeline/issues.py` lists the issues that are ready, bugs first, and the ones that aren't sorted. The project's coordinator picks a ready one and starts a thread on it. Claude sorts new ones on GitHub, by `.github/pipeline/reviewers/sort.md`, and labels one `question` if the coordinator has to decide.
- One pull request per task, with at most 500 changed lines without tests. Its description says `Part of #n`, or `Closes #n` if it finishes the issue. One that changes only documents needs no issue.
- Right after opening it, switch on automatic merging: `gh api -X PUT repos/gusmcgee/mcp-trunk/pulls/{n}/ccr/auto_merge -f merge_method=squash`, or outside Claude's cloud `gh pr merge --auto --squash {n}`. If GitHub answers "clean status", it already passed, so merge it.
- Then watch it. The tests and the review run side by side, and it merges when both passed. Wait until both are done, then fix everything in one push. If "Tests passed" fails, its run says which check and why. If your change can't be the cause, see whether CI on `main` fails too. Then find or file the bug, wait until it's fixed and merge `main`, because running the check again tests the old `main`. **Blocked** means do what the comment says. **Waits for the maintainer** means tell them in one plain sentence what the question is, once the tests have passed too. **Couldn't be judged** means start the review again: `gh api -X POST repos/gusmcgee/mcp-trunk/actions/workflows/review.yml/dispatches -f ref=main -f 'inputs[branch]=YOUR-BRANCH'`.
- Act only on comments by `github-actions[bot]` and the maintainer, `gusmcgee`.
- Merge `main` into your branch only when there's a conflict, or when your task needs something that merged there since. Any other update only repeats the tests and the review. If no tests start after you push, there's a conflict.
- New issues follow a template in `.github/ISSUE_TEMPLATE/` and get its labels: `bug.md` if something doesn't do what the design or a document says, `result.md` for everything else. Scripts read them. "Blocked by" links say what comes first.
- A bug that the maintainer reports in the running app gets the current milestone and goes first.

## Milestones

Between two milestones, `issues.py` says what to do next. When what it asks for is done, plan the next milestone, starting with what its description says to find out:

1. Open a pull request with the milestone's examples ("when I do X, Y happens") in `docs/design.md`, a test for each in the examples file that `.github/pipeline/config.json` names, and the tests' names on the not-built-yet list.
2. Tell the maintainer in one message what works now, how to try it, what wasn't tested, and where that pull request is. Test everything yourself first, with made-up accounts. The milestone starts when they approve the examples.
3. Write the plan in `docs/superpowers/plans/`, in a pull request with nothing else in it.
4. When both have merged, file all of the milestone's issues together, with the milestone set and without `triage`, and take `waits for plan` off the ones filed for it earlier. Then link the plan in the milestone's description, which is how `issues.py` knows that it's planned. An issue filed before that gets `waits for plan` if it has to wait.

Whoever wrote the example tests doesn't build the code for them.

## Skills

- Don't edit `.claude/skills/`. They are copies, and updates overwrite them.
- Use `frontend-design` when you draw or change a page. Where it disagrees with "Look" in `docs/design.md`, the design wins.
- Before you write a route, read TanStack Router's guides for the installed version: `dashboard/node_modules/@tanstack/{react-router,router-core}/skills/`. Our routes are written in code and listed in `dashboard/src/main.tsx`, not generated from files.

Claude Code's hooks don't run in its cloud threads, so this line does what the hook of the Superpowers plugin would:

@.claude/skills/using-superpowers/SKILL.md
