# The pipeline

What happens to a pull request between opening and merging. Whoever changes the pipeline updates this page in the same pull request.

## From pull request to merge

Work merges into `main`, the only branch that stays.

| | Starts when | Does |
|---|---|---|
| **CI** (`ci.yml`) | A pull request is opened, pushed to, or its description or target is edited. Also after every merge. If it fails there, `issues.py` asks for an issue about it. | Runs every check in `checks.json` with `check_all.py`, in five jobs side by side. It runs the pull request's own code, so it holds no secrets. |
| **Review** (`review.yml`) | CI ended on a pull request. | Judges the change, with the scripts and instructions on `main`, never the pull request's copies. |

Review's jobs, in order:

1. `rules` runs `start.py`. It takes back an earlier pass and applies the rules in `rules.py`: what is wrong, what the maintainer has to be asked, and which reviewers are needed. If the tests failed, it says so and nobody reviews.
2. `review` runs one Claude session for each reviewer: `code` always, and `app` when it changes a page or builds an example. If one finds something, a second reviewer checks that and throws out what is wrong.
3. `decision` runs `decide.py`. It turns all of that into one comment on the pull request and the status `ready for main`.
4. `approved` runs only after the maintainer presses the button on a pull request that says **Waits for the maintainer**.

**What makes `ready for main` green:** only `decide.py`, when every reviewer that was needed gave a whole answer and nothing stands, or after the maintainer's button. A rule on the branch requires that status, so nothing merges without it. A crash, a limit or half an answer says "Couldn't be judged". The status belongs to one commit, so a new push needs a new one. With automatic merging switched on, GitHub then merges by itself.

**Two pull requests that pass apart can break together.** CI tests each one together with everything merged so far, but not again when another merges first. CI after each merge finds the rest, and `issues.py` then asks for a fix first.

**Where to see a run:** the comment on the pull request says the result, and the `ready for main` line in its list of checks links to the run.

## Releases

Each finished milestone becomes a [release](https://github.com/gusmcgee/mcp-proxy/releases): a version tag with notes, on `main`. It can already hold unfinished parts of the next milestone.

`issues.py` asks for it once the whole app was reviewed and what had to be fixed first is fixed. Whoever coordinates the work then waits until CI passed on `main`'s newest commit, and publishes that one:

```
gh api -X POST repos/gusmcgee/mcp-proxy/releases -f tag_name=v0.1.0 -f target_commitish=COMMIT \
  -f name='v0.1.0: Add servers on a dashboard' -F generate_release_notes=true -f body='What you can do now, and what to know before you update.'
```

GitHub puts the list of merged pull requests under that text.

**Versions** are `v0.MINOR.PATCH` until the maintainer calls one 1.0. A milestone raises MINOR and sets PATCH to 0. A fix that can't wait for the next milestone raises PATCH, and that release holds everything else that is on `main` by then. While a milestone waits for its release, there's no PATCH, because `issues.py` would take it for that release.

## How a reviewer runs

`.github/actions/ask` starts each one through Anthropic's own [claude-code-action](https://github.com/anthropics/claude-code-action), pinned to one version. `review.py` writes what it's told, from the instructions in `reviewers/`, the design and `CLAUDE.md` on `main`, and checks afterwards that the answer is whole.

A reviewer can read the folder with the change and the source of its Rust libraries, and nothing else. It can't run anything, write anything or reach GitHub. The change's own `CLAUDE.md` and Claude settings are only material to it.

**To try new instructions,** open a pull request with them: they count from the merge on.

## The other workflows

- **Conflicts** (`conflicts.yml`) runs after every merge and tells pull requests that now have a conflict. GitHub starts no tests for those.
- **Review the whole app** (`whole-review.yml`) reads everything at the end of a milestone, files issues and closes the milestone.
- **Tests started** (`started.yml`) starts with CI on a pull request. It takes back an earlier pass until the new review, and takes a line out of descriptions that Claude's project threads always add.
- **Update Superpowers** (`update-superpowers.yml`) looks once a week and opens a pull request for a new release of the skills.

Nothing runs on a timer to look for stuck work. `issues.py` names pull requests that nobody touched for hours.

All scripts run through [uv](https://docs.astral.sh/uv/), which gets the Python that `.python-version` names. `.github/actions/uv` installs it, and the commit that action is pinned to also decides uv's version.

`config.json` says which folders, files and limits all of this works with. While its `app` is `null`, there's no page to open and no app reviewer.

## The reviewer with a browser

The app reviewer uses the app instead of reading the code. `running_app.py` starts all of it from the change's own Compose files, which `app` in `config.json` names, and sets a made-up password. While it runs, the app can reach neither the internet nor the machine, because Claude's token is on that machine. Only building it, before that, may download things. So a service in those files may only set what `running_app.py` allows. Anything else blocks the pull request and says what it was, and so does an app that doesn't start or that nobody can sign in to.

What the review runs is `main`'s copy of `running_app.py`. So a new kind of option for a service, or a new setting that the app can't start without, has to be added there first, in a pull request of its own.

## Settings on GitHub

These aren't in the code. Whoever changes one updates this list.

- **Default branch:** `main`. GitHub runs the review from it.
- **Rule on `main`,** "Only passed pull requests": changes only through a pull request with the status `ready for main` from GitHub Actions, squashed into one commit. No force pushes and no deleting. Nobody can bypass it.
- **Merging:** only squashing is allowed, automatic merging too, and merged branches are deleted.
- **Environment `gus-approves`:** the button. Only the maintainer can press it, and administrators can't skip it.
- **Environment `reviewers`:** holds the secret `CLAUDE_CODE_OAUTH_TOKEN`, which the reviewers use Claude with. It lasts one year. After that every review says "Couldn't be judged" and nothing merges, until the maintainer makes a new one with `claude setup-token` and saves it there.
- **Both environments** can only be used by runs from `main`, so a pull request can't read the token or use the button.
- **Actions:** workflows can only read unless they ask for more. They are allowed to create pull requests, which Update Superpowers needs.
- **Releases** can't be changed once they're published. A bad one is followed by a new PATCH.
- **Pull requests and issues** are limited to collaborators.
- **Security holes** can be reported privately, by anyone with a GitHub account.
