# The pipeline

What happens to a pull request between opening and merging. Whoever changes the pipeline updates this page in the same pull request.

## From pull request to merge

Work happens on short-lived branches, one for each pull request, and merges into `main`. GitHub deletes a branch after its merge. Only `main` stays.

| | Starts when | Does |
|---|---|---|
| **CI** (`ci.yml`) | A pull request into `main` is opened or pushed to. Also after every merge. If it fails there, `issues.py` asks for an issue about it. | Chooses with `needed_checks.py` which checks in `checks.json` the change needs, and runs them with `check_all.py`, in up to eight jobs side by side. It runs the pull request's own code, so it holds no secrets and can only read. |
| **Claude's review** (`review.yml`) | At the same time, and also when the title, the description or the target is edited. | Judges the change, with the scripts and instructions on `main`, never the pull request's copies. The pull request's own code never runs in a job that can write. |

The review's jobs, in order:

1. **Check the rules** first takes back an earlier pass, before anything that can fail. Then `start.py` applies the rules in `rules.py`: what is wrong, what the maintainer has to be asked, and which reviewers are needed. It only reads the change, as text. It knows nothing about the tests. It also points the code reviewer to deleted test files and to changed files that tests compare against.
2. **Claude reviews the change** runs one Claude session for each reviewer: `code` always, and `app` when it changes a page or builds an example. `code` also gets the text of the issues that the change closes, and reports what is still missing. If one finds something, a second reviewer checks that and throws out what is wrong.
3. **Decide and comment** runs `decide.py`. It turns all of that into the status "Claude's review" and one comment on the pull request, which GitHub shows under the name github-actions. It also runs after a crash, so a pull request never waits without a word.
4. **Accept the maintainer's approval** runs only after the maintainer presses the button on a pull request that says **Waits for the maintainer**.

**What lets GitHub merge:** two things for the pull request's newest commit, and a rule on `main` requires both.

- **"Tests passed"** is the last job of CI. It always runs, because GitHub counts a skipped job as passed, and fails unless every chosen check passed.
- **"Claude's review"** is a status that only `decide.py` makes green, when every reviewer that was needed gave a whole answer and nothing stands, or after the maintainer's button. A crash, a limit or half an answer says "Couldn't be judged", and so does a title or description that changed meanwhile. It's only given to pull requests into `main`.

Neither waits for the other, so failed tests don't stop a review. With automatic merging switched on, GitHub merges by itself once both are there. An edit in the last seconds before that comes too late, as it would after the merge: GitHub needs a few seconds to start the review that takes the pass back.

**The review starts through a workflow that does nothing.** `changed.yml` runs on every push and edit, and `review.yml` waits for it to start. GitHub takes a workflow that starts this way from `main`, so a pull request can't change its own review.

**CI started by hand** doesn't let GitHub merge: it tests a branch without what was merged since, and GitHub doesn't count it. Update Superpowers has no other way to start CI, and its branch was just made from `main`. So it sets "Tests passed" itself, as a status, once that run succeeded. A pull request whose target changes to `main` has no tests yet: push to it, or close and reopen it.

**Which checks run** depends on the files that changed. A check in `checks.json` runs if one of its `only_for` patterns fits a changed file, and always if it has no `only_for`. A file that is neither a document nor in one of the `parts` in `config.json` runs everything, and so does a run started by hand. All of `.github/` except its documents is such a file, so a change to these rules is tested with all checks. A change to documents alone needs no issue. It is searched for forgotten keys and reviewed, and the few documents that the pipeline's tests read run those tests too. The commands of each check are all in `checks.json`, because the maintainer is asked about changes to it. So none of them is the name of a script in a `package.json`, and `npm ci` gets `--ignore-scripts`. Whoever makes a check look at another file or folder adds it to its `only_for`. Checks with the same `job` run on one machine, one after the other. A check with `by_hand_also_on` runs on that machine of GitHub's too, but only when CI is started by hand, as before a release. That's how the app gets built and started on ARM without slowing pull requests down.

**Two pull requests that pass apart can break together.** CI tests each one together with everything merged so far, but not again when another merges first. CI after each merge finds the rest, and `issues.py` then asks for an issue about it.

**Jobs hand on what Claude or others wrote as files,** never as outputs: GitHub drops an output that looks like it holds a login, also when it's only a sentence about one. Anyone with a GitHub account can download these files for a day, and what Claude wrote ends up in a comment or an issue. So before Claude's answer leaves its job, `review.py` looks for the two tokens that job holds, as they are and in base64. If it finds one, nobody gets the answer: the review says "Couldn't be judged", and the two workflows that review the whole app and sort issues fail.

**Running an old review again does nothing,** because the description may have changed since. Start a new one instead.

**Only runs of CI on the default branch fill the shared cache,** so a pull request can't plant anything in it. The review may not write to it at all, because it runs the change's app in the default branch's name.

**A review that will be skipped has a concurrency group of its own.** Otherwise a fork's branch with the same name as one here could cancel a real review.

**Text by strangers could give orders to agents.** So the review of the whole app leaves out strangers' issues, `issues.py` gives only their numbers and leaves out pull requests from copies, and only collaborators can comment.

**Where to see a run:** the comment on the pull request says the result, and the line "Claude's review" in its list of checks says what it's doing now and links to the run. That's the only line where Claude works. The ones that start with "CI" are scripts.

## How issues get sorted

A new issue has the label `triage` until it's sorted. Then it has a milestone and the label `bug` or `enhancement`. `waits for plan` means that nobody starts on it before its milestone has a plan, so that label goes when the milestone's description links one.

- **Nothing gets lost.** Each run takes every issue that isn't sorted, so it also makes up for a run that failed. Until then `issues.py` lists them.
- **What someone chose stays.** Claude only fills in what is missing.
- **When it needs a decision,** such as a duplicate or something the design rules out, Claude says so in a comment and adds the label `question`. Whoever coordinates the work decides, or adds what was missing to the issue's text and removes the label, which starts the sorting again. Claude closes nothing.
- **An issue's text can't do much.** Claude has no access to GitHub. The job that does holds no Claude token and only sets those labels, a milestone and links to open issues. Issues by strangers are never sorted.
- **What waits for a release:** a bug that is too bad to release goes into the closed milestone, which holds the release up.

**To change how Claude sorts,** edit `reviewers/sort.md`.

## Releases

Each finished milestone becomes a [release](https://github.com/gusmcgee/mcp-trunk/releases): a version tag with notes, on `main`. It can already hold unfinished parts of the next milestone.

`issues.py` asks for it once the whole app was reviewed and what had to be fixed first is fixed. Whoever coordinates the work prepares it, and the maintainer publishes it, because Claude's cloud threads may not. The coordinator:

1. raises `version` in `backend/Cargo.toml`, and with it in `Cargo.lock`, in a pull request with an issue of its own in the closed milestone, unless `main` already has the new number. The app tells servers and apps that number.
2. starts CI by hand on `main`, because that runs every check, while a run after a merge only runs what that merge needed:

   ```
   gh api -X POST repos/gusmcgee/mcp-trunk/actions/workflows/ci.yml/dispatches -f ref=main
   ```

3. writes the notes in a file `notes.md` outside the repository, for someone who doesn't know the project: what you can do now, what changes for you when you update, and what wasn't tested. They don't mention a security hole that isn't fixed. They end with a link to all changes since the last release, `https://github.com/gusmcgee/mcp-trunk/compare/v0.1.0...v0.2.0` with the right two numbers. GitHub's own list of merged pull requests is left out, because most of them are about how the app is built.
4. makes the link to GitHub's form, filled in with the commit that the run tested, once it passed:

   ```
   git fetch origin main
   commit=$(gh api 'repos/gusmcgee/mcp-trunk/actions/workflows/ci.yml/runs?event=workflow_dispatch&branch=main&per_page=1' \
     --jq '.workflow_runs[] | select(.conclusion == "success") | .head_sha')
   version=$(git show "$commit:backend/Cargo.toml" | sed -n 's/^version = "\(.*\)"$/\1/p')
   jq --null-input --raw-output --arg tag "v$version" --arg target "${commit:?CI started by hand has not passed}" --arg title "v$version: The milestone's title" \
     --rawfile body notes.md '$ARGS.named | map_values(@uri)
       | "https://github.com/gusmcgee/mcp-trunk/releases/new?tag=\(.tag)&target=\(.target)&title=\(.title)&body=\(.body)"'
   ```

5. gives the maintainer that link, who reads the page and presses "Publish release".

The tag comes from the app's own number, so the two can't differ. If nobody raised it, GitHub refuses the release, because that tag already has one.

**Versions** are `v0.MINOR.PATCH` until the maintainer calls one 1.0. A milestone raises MINOR and sets PATCH to 0. A fix that can't wait for the next milestone raises PATCH, and that release holds everything else that is on `main` by then. While a milestone waits for its release, there's no PATCH, because `issues.py` would take it for that release.

## How a reviewer runs

`.github/actions/run-reviewer` starts each one through Anthropic's own [claude-code-action](https://github.com/anthropics/claude-code-action), pinned to one version. It uses only that action's lower part, `base-action`, which has no access to GitHub. `review.py` writes what it's told, from the instructions in `reviewers/`, the design and `CLAUDE.md` on `main`, and checks afterwards that the answer is whole.

A reviewer can read the folder with the change and the source of its Rust libraries, and nothing else. Of a changed lock file it's shown only the libraries that are new or come from another place than before. It can't run anything, write anything or reach GitHub. The change's own `CLAUDE.md` and Claude settings are only material to it. The source of the libraries is only downloaded, by a Cargo that starts outside the change, because Cargo follows the settings of the folder it starts in.

**To try new instructions,** open a pull request with them: they count from the merge on.

## The other workflows

- **Conflicts** (`conflicts.yml`) runs after every merge and tells pull requests that now have a conflict. GitHub starts no tests for those.
- **Review the whole app** (`whole-review.yml`) reads everything at the end of a milestone, files issues and closes the milestone. An agent starts it when `issues.py` says so.
- **Description** (`description.yml`) starts with the review. It takes a line out of descriptions that Claude's project threads always add. `main`'s copy of it runs, never the pull request's.
- **Sort new issues** (`sort-issues.yml`) starts when someone opens an issue or removes the label `question`, and after "Review the whole app", because GitHub starts nothing for issues that a workflow files. Claude says for each issue that isn't sorted what kind it is, which milestone it belongs to, what blocks it and whether it can start before that milestone's plan. `sort_issues.py` checks the answer and applies it.
- **Update Superpowers** (`update-superpowers.yml`) looks once a week and opens a pull request for a new release of the skills. The maintainer has to approve it, because Claude follows skills as instructions. Closing it skips that release. Skills of our own stay.

Nothing runs on a timer to look for stuck work. `issues.py` names pull requests that nobody touched for hours.

**To plant another bug,** change the code, save `git diff` as a new `.patch` file in `backend/planted-bugs/`, put `Must fail: ` and the name of the test that has to notice it on a line above, and undo the change. `planted_bugs.py` plants each one in a copy of the code.

All scripts run through [uv](https://docs.astral.sh/uv/), which gets the Python that `.python-version` names. `.github/actions/uv` installs it, and the commit that action is pinned to also decides uv's version.

`config.json` says which folders, files and limits all of this works with. While its `app` is `null`, there's no page to open and no app reviewer.

## Formatting and linting

`uv run .github/pipeline/formatting.py` formats the Python with Ruff and the TypeScript with Prettier, and fixes what Ruff's linter can fix by itself. Their versions are pinned in that script, which downloads them when needed. CI runs it with `--check`, and [ty](https://docs.astral.sh/ty/) checks the Python types.

In Claude's cloud threads, `.claude/cloud-setup.sh` installs a Git hook that does the same with the files of each commit. It only looks at what is staged. The commit is refused if a problem in the Python needs a person or if a file can't be read, and `git commit FILE` has to be repeated after a file was formatted. If a tool can't run, the commit goes through with a note, because CI checks anyway. On your own computer there's no hook: run the command above before you push. A thread's saved disk is rebuilt about every two days, so a changed hook arrives that late, but what it runs comes with the branch.

## The reviewer with a browser

The app reviewer uses the app instead of reading the code. `running_app.py` starts all of it from the change's own Compose files, which `app` in `config.json` names, and sets a made-up password that opens nothing real. Compose files can name any other file to read, so they are read in a container that holds only the change and has no network. While it runs, the app can reach neither the internet nor the machine, because Claude's token is on that machine. Only building it, before that, may download things. So a service in those files may only set what `running_app.py` allows. Anything else blocks the pull request and says what it was, and so does an app that doesn't start or that nobody can sign in to.

What the review runs is `main`'s copy of `running_app.py`. So a new kind of option for a service, or a new setting that the app can't start without, has to be added there first, in a pull request of its own.

## Settings on GitHub

These aren't in the code. Whoever changes one updates this list.

- **Default branch:** `main`. GitHub runs the review from it.
- **Rule on `main`,** "Only passed pull requests": changes only through a pull request with "Claude's review" and "Tests passed" from GitHub Actions, squashed into one commit. No force pushes and no deleting. Nobody can bypass it.
- **Merging:** only squashing is allowed, automatic merging too, and merged branches are deleted.
- **Environment `gus-approves`:** the button. Only the maintainer can press it, and administrators can't skip it.
- **Environment `reviewers`:** holds the secret `CLAUDE_CODE_OAUTH_TOKEN`, which the reviewers and "Sort new issues" use Claude with. It lasts one year. After that every review says "Couldn't be judged", nothing merges and no issue gets sorted, until the maintainer makes a new one with `claude setup-token` and saves it there.
- **Both environments** can only be used by runs from `main`, so a pull request can't read the token or use the button.
- **Actions:** workflows can only read unless they ask for more. They are allowed to create pull requests, which Update Superpowers needs.
- **Releases** can't be changed once they're published. A bad one is followed by a new PATCH.
- **Pull requests and issues** are limited to collaborators.
- **Comments** are limited to collaborators too, under Moderation, Interaction limits. GitHub allows that for six months at most and ends it without a word. `issues.py` asks for a new one from 30 days before. The workflows can still comment.
- **Security holes** can be reported privately, by anyone with a GitHub account.
- **Secret scanning and push protection** are on, so GitHub refuses a push that holds a kind of key it knows.
- **Code scanning** (CodeQL) is off, because it mostly reports made-up passwords in tests.
- **Dependabot alerts** are on, also for malware in npm packages, and so is the dependency graph they need. Only the alerts: Dependabot opens no pull requests of its own.
