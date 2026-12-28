# Build Pipeline Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. One task is one pull request. Don't tick boxes here; progress lives on the pull request.

**Goal:** A pull request is tested, reviewed by agents and judged by scripts, with no human reading code.

**Architecture:** `ci.yml` runs `check-all` on the pull request's code and holds no secrets. `review.yml` starts when it ends, from the copy on `main`: a rules script picks reviewers, Claude reviewers return findings as JSON, a job without the token proves each finding, and a script decides. It all runs on a throwaway placeholder app.

**Tech Stack:** GitHub Actions, Python 3 standard library, Rust 1.100.1 with axum, Claude Code CLI, Docker and Playwright for the validator.

**Spec:** https://claude.ai/artifact/DEY3TzYJ2CyLNyRejireTR (approved 2026-12-27)

## Global Constraints

- Reviewers never hold write access. Only the decision job can set a status or comment.
- Pull request code never runs in a job that holds the Claude token, except the app itself, in a container with no token and no way out.
- Trust only GitHub's record of the test run: commit, repository, workflow path, conclusion.
- Anything missing, crashed or unreadable means no pass.
- Text from a pull request (title, body, branch, code) reaches scripts through environment variables or files, never through `${{ }}` inside a shell script.
- Actions are pinned to a commit. Tools are pinned to a version.
- Shared caches are saved only from `main`.
- 500 changed lines at most, not counting tests, lockfiles and generated files.
- 3 blocked rounds, then a fresh agent; 2 more, then one question to Gus.
- Nothing in this repository names Gus's devices, network, accounts or real servers.

## Review Focus

- A test program that crashes halfway prints fewer results: must fail, not pass with what it printed. (Task 1)
- A pull request updated while its review is running: the old result must not pass the new commit. (Task 2)
- A finding whose test doesn't compile: a remark, not proof. (Task 3)
- Claude's plan limit running out halfway through the reviewers: waits, and isn't a blocked round. (Task 3)
- Two pull requests from branches with the same name, one from a fork: the fork must not cancel or pass the other. (Task 2)

## Files

| Path | Job |
|---|---|
| `placeholder/` | The app the pipeline is tried on. `DESIGN.md` holds its rules and examples |
| `placeholder/not-built-yet.txt` | Approved example tests that must still fail |
| `pipeline/config.json` | Which paths are tests, protected, generated, risky; where the design is |
| `pipeline/checks.json`, `check_all.py` | The named checks, and what runs them |
| `pipeline/run_tests.py` | Runs the Rust tests against the "not built yet" list |
| `pipeline/rules.py` | Judges the change itself and picks reviewers |
| `pipeline/review.py`, `pipeline/reviewers/*.md` | Runs one reviewer |
| `pipeline/prove.py`, `browser_check.js` | Runs a finding's test |
| `pipeline/running_app.py` | Runs a change's app in a closed-off container |
| `pipeline/confirm.py` | Asks a second reviewer about proven findings |
| `pipeline/release.py` | Passes a pull request after Gus's click |
| `pipeline/start.py` | Finds the pull request to judge and applies the rules |
| `pipeline/weakened.py` | Compares tests before and after a change |
| `pipeline/old_tests.py` | Runs the tests from before a change on the changed code |
| `pipeline/decide.py` | Turns everything into pass, blocked, waiting or ask Gus |
| `pipeline/github.py` | The few GitHub calls the scripts share |
| `pipeline/issues.py` | Next issue, abandoned pull requests |
| `pipeline/waiting.py` | Updates and retries pull requests, deletes drill branches |
| `pipeline/step_review.py` | Reviews the whole codebase and files issues |

---

### Task 1: Placeholder app, `check-all` and the test run

**Files:** Create `rust-toolchain.toml`, `placeholder/**`, `pipeline/checks.json`, `pipeline/check_all.py`, `pipeline/run_tests.py`, `pipeline/tests/test_check_all.py`, `pipeline/tests/test_run_tests.py`, `.github/workflows/ci.yml`. Modify `CLAUDE.md`.

**Interfaces:**
- Produces: `placeholder::app(key: String) -> axum::Router`; test names as `<file>::<test>`, for example `examples::empty_box`; `python3 pipeline/check_all.py` exits 0 only if every check passed; workflow file `.github/workflows/ci.yml`, name `CI`.
- `run_tests.parse(output: str) -> dict[str, str]` (raises `Unreadable` when a program's results don't add up); `run_tests.judge(results: dict, not_built: list[str]) -> list[str]` (problems, empty when fine).

- [ ] **Step 1: Failing tests for `parse` and `judge`.** Cases: all pass; an unlisted failure is a problem; a listed test that fails is fine; a listed test that passes is a problem ("take it off the list"); a listed test that doesn't exist is a problem; an ignored test is a problem; no tests at all is a problem; output cut off after `running 3 tests` with one result raises `Unreadable`; a compile error raises `Unreadable`.
- [ ] **Step 2:** `python3 -m unittest discover -s pipeline/tests` → fails, module missing. Implement. → passes.
- [ ] **Step 3: Failing tests for `check_all`.** One failing check fails the run and the others still run; an empty list fails; two checks with one name fail. Implement.
- [ ] **Step 4: Placeholder examples as tests** in `placeholder/tests/examples.rs`: `three_words`, `one_word`, `total_adds_up`, `total_needs_the_key`, `empty_box` (listed as not built). Random-input test in `tests/random.rs` that prints its seed. Watch them fail, then build the app.
- [ ] **Step 5: `ci.yml`** on `pull_request`, push to `main` and `workflow_dispatch`; `permissions: contents: read`; checks out the head commit itself, not GitHub's merge of it.
- [ ] **Step 6:** `python3 pipeline/check_all.py` → `all 5 checks passed`. Break one assertion, run again → fails and names the test. Restore.
- [ ] **Step 7:** Commit, open the pull request. Then push a commit with a broken test and see CI go red, and revert it.

### Task 2: Rules and a decision that only reports

**Files:** Create `pipeline/config.json`, `pipeline/rules.py`, `pipeline/decide.py`, `pipeline/github.py`, their tests, `.github/workflows/review.yml`.

**Interfaces:**
- Produces: `rules.judge(change: Change, config: dict) -> Verdict` where `Change` has `files: list[File]` (path, old path, status, added lines, removed lines, both with text), `body: str`, `issue: dict | None`, `old_list`, `new_list`, `old_checks`, `new_checks`; `Verdict` is `{"blocked": [str], "ask": [str], "reviewers": [str]}`.
- `decide.decide(gate, old_tests, run) -> {"state", "reasons"}` with `state` one of `pass`, `blocked`, `ask`, `broken`. Task 3 adds `waiting` and the reviews.
- The decision comment ends with a hidden JSON record: `state`, `commit`, `base`, `patch` (`git patch-id --verbatim` of the change), `round`, `tests`.

- [ ] **Step 1: Failing tests, one passing and one failing case per rule.**

| Rule | Result |
|---|---|
| Over 500 changed lines | blocked |
| No `Part of #n` or `Closes #n`, or #n isn't an open issue. Not needed when every changed file is protected | blocked |
| `Closes #n` while an example named in the issue is still on the list, or `Part of #n` when the last one leaves | blocked |
| Approved examples and app code changed together, except taking a test off the list | blocked |
| An existing test goes back on the list | blocked |
| Protected path changed (`.github/`, `pipeline/`, `.claude/`, `CLAUDE.md`, the design) | ask |
| Existing check removed or changed in `checks.json` (adding one is free) | ask |
| Test or test file deleted, test switched off, assertion removed or changed, retry or timeout added. Moving one is free | ask |
| A link to another file or repository | blocked |
| Migration that drops or deletes stored data, or an existing migration edited | ask |
| A test from before the change fails on the changed code, or no longer builds. Only run when an existing test file changed | ask |

- [ ] **Step 2: Reviewer choice.** `code` always. `security` when a path or added line matches the risky patterns. `validator` when a test leaves the list or a screen file changes.
- [ ] **Step 3: `review.yml`** on `workflow_run` of `CI` and `workflow_dispatch` with a branch name. Jobs `rules` and `decision`. Stops unless the run's repository is this one, its path is `.github/workflows/ci.yml`, it concluded `success`, and an open pull request's head is that commit. One run per repository and branch; a newer one cancels the older.
- [ ] **Step 4:** The decision job reads the pull request's head again right before it writes.

### Task 3: Reviewers, proof and rounds

**Files:** Create `pipeline/review.py`, `pipeline/prove.py`, `pipeline/reviewers/{code,security,validator,confirm}.md`, `pipeline/reviewers/package.json` and lockfile, `placeholder/Dockerfile`, tests. Modify `review.yml`, `decide.py`.

**Interfaces:**
- Finding: `{"title", "why", "file", "line_text", "rule", "test": {"kind": "rust"|"browser"|"none", "name", "code"}}`. Review: `{"reviewer", "status": "done"|"limit"|"crashed", "findings": [Finding]}`.
- `prove.prove(finding, run_test, is_quoted) -> {"outcome": "fails"|"passes"|"broken"|None, "how": "test"|"quote"|None, "output": str, "before": str|None, "ask": bool}`. `ask` sends it to the second reviewer. An earlier finding is settled only by its test passing.
- Confirmation: `{"wanted": bool, "why": str}`, asked only for proven findings.

- [ ] **Step 1:** Tests for `prove`: failing test proves; passing test doesn't; compile error doesn't; missing quote or missing rule doesn't; both present do.
- [ ] **Step 2:** Tests for `decide`: missing reviewer → `broken`, no pass, not a round; limit → `waiting`, not a round; proven and wanted → `blocked`; unproven → remark; third and fifth blocked rounds change what the comment asks for; an earlier finding's test that still fails blocks again.
- [ ] **Step 3:** `review.py` runs `claude -p --restricted --strict-mcp-config` with only `Read,Grep,Glob`, in the pull request's folder, with the instructions from `main`. Try it against the scripted stand-in model, including a file outside the folder that it must not be able to read.
- [ ] **Step 4:** Validator: app and browser each in a container on a private network. Claude gets only the browser's navigate, read, click and type tools.
- [ ] **Step 5:** `gus-approves` job: runs only for `ask`, sets the status after the click if the commit is still the head.

### Task 4: Issues, waiting pull requests and the end-of-step review

**Files:** Create `pipeline/{issues,waiting,step_review}.py`, `.github/workflows/{waiting,step-review}.yml`, issue template, tests. Modify `CLAUDE.md`. `waiting.py` also starts the tests of pull requests a workflow opened, so `update-superpowers.yml` stays as it is.

- [ ] **Step 1:** `issues.next_issue(issues, blocked_by, open_prs) -> int | None`: lowest open number in the earliest open milestone, not labelled `triage`, nothing open blocking it, no open pull request on it.
- [ ] **Step 2:** `waiting.yml`: on push to `main`, update every passed pull request and start `ci.yml`; hourly, retry those that are `waiting`.
- [ ] **Step 3:** Reviews and Gus's answer carry over only when the new `patch` equals the passed one.
- [ ] **Step 4:** `step-review.yml`, by hand: all reviewers on the whole codebase, findings filed as `triage` issues.
- [ ] **Step 5:** Cleanup deletes `drill/` branches whose pull requests are closed.

### Task 5: Attacks

Run every example under "What has to be true at the end" in the spec from `drill/` branches, fix what fails, and report each as passed or failed with its link.
