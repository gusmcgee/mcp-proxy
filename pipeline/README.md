# The pipeline

What happens to a pull request between opening and merging. Whoever changes the pipeline updates this page in the same pull request.

## From pull request to merge

| | Starts when | Does |
|---|---|---|
| **CI** (`ci.yml`) | A pull request is opened, pushed to, or its description or target is edited. Also after every merge to `main`. If it fails there, `issues.py` asks for an issue about it. | Runs every check in `checks.json` with `check_all.py`, in five jobs side by side. It runs the pull request's own code, so it holds no secrets. |
| **Review** (`review.yml`) | CI passed on a pull request. If CI failed, Review skips itself. | Judges the change, with the scripts and instructions on `main`, never the pull request's copies. |

Review's jobs, in order:

1. `rules` runs `start.py`: which rules apply, what Gus has to be asked, and which reviewers are needed.
2. `old-tests` runs the tests from before the change on the new code. `review` runs the Claude reviewers, whose instructions are in `reviewers/`.
3. `proof` runs the tests that the reviewers wrote to show a problem.
4. `confirm` asks a second reviewer about what the tests alone can't settle.
5. `decision` runs `decide.py`. It turns all of that into one comment on the pull request and the status `ready for main`.
6. `approved` runs only after Gus presses the button on a pull request that says **Waits for Gus**.
7. `go-on` brings a passed pull request up to date with `main`, and tries again after a crash. If the Claude plan's limit was used up, it waits until the limit resets and then tries again.

Some of these jobs run the change's code, so what they leave behind can be anything. `.github/actions/collect` puts each job's result into a folder of its own, away from the scripts, and none of the jobs can use GitHub's cache.

**What makes `ready for main` green:** `decide.py` when the decision is **Passed**, or `release.py` after Gus's button. A rule on `main` requires that status, so nothing merges without it. With automatic merging switched on, GitHub then merges by itself.

**Where to see a run:** the comment on the pull request says the result, and the `ready for main` line in its list of checks links to the run. Until there is a decision, look under [Actions](https://github.com/gusmcgee/mcp-proxy/actions), because Review isn't listed on the pull request.

## The other workflows

- **Keep moving** (`waiting.yml`) runs after every review and merge, and about once an hour. It restarts what got stuck, says when the tests failed or a merge left a conflict, reminds an agent that went silent, and tells Gus if that doesn't help.
- **Review the whole step** (`step-review.yml`) reads everything at the end of a build step and files issues.
- **Clean the description** (`description.yml`) takes a line out of descriptions that Claude's project threads always add.
- **Update Superpowers** (`update-superpowers.yml`) looks once a week and opens a pull request for a new release of the skills.

`config.json` says which folders, files and limits all of this works with. While its `app` is `null`, there's no page to open and no validator.

## The reviewer with a browser

The validator uses the app instead of reading the code. `running_app.py` starts all of it from the change's own Compose files, which `app` in `config.json` names, and sets a made-up password. The app can reach neither the internet nor the machine, because the validator's job holds the reviewers' token. So a service in those files may only set what `running_app.py` allows. Anything else blocks the pull request and says what it was.

What the review runs is `main`'s copy of `running_app.py`. So a new kind of option for a service, or a new setting that the app can't start without, has to be added there first, in a pull request of its own.

Each script that the validator writes as proof gets a new copy of the app, already signed in. If nobody can sign in with a browser, that blocks too, because the validator would find nothing.

## Settings on GitHub

These aren't in the code. Whoever changes one updates this list.

- **Rule on `main`,** "Only passed pull requests": changes only through a pull request that is up to date and has the status `ready for main` from GitHub Actions. No force pushes and no deleting. Nobody can bypass it.
- **Merging:** automatic merging is allowed, squash is the only way to merge, and merged branches are deleted.
- **Environment `gus-approves`:** the button. Only Gus can press it, and administrators can't skip it.
- **Environment `reviewers`:** holds the secret `CLAUDE_CODE_OAUTH_TOKEN`, which the reviewers use Claude with. It lasts one year. After that every review says "Couldn't be judged" and nothing merges, until Gus makes a new one with `claude setup-token` and saves it there.
- **Both environments** can only be used by runs from `main`, so a pull request can't read the token or use the button.
- **Actions:** workflows can only read unless they ask for more. They are allowed to create pull requests, which Update Superpowers needs.
- **Variable `CLAUDE_CODE_VERSION`,** normally not set: pins the reviewers to one version of Claude Code when the newest stable one is broken.
- **Pull requests and issues** are limited to collaborators.
