# mcp-proxy

One place to manage MCP servers, their logins, and per-project profiles that any harness can use.

## Direction

1. **Now:** one user, private. That user can still have several logins to the same server, such as two Gmail accounts.
2. **Later:** multiple users.
3. **After that, maybe:** public access.

Build only for the current stage, but keep the later ones possible:

- Store logins and profiles in the database, not in config files or globals.
- Track upstream connections per login. Never share one across logins.
- Require a key on every profile URL and a login on the dashboard, even on localhost. Being able to reach the server is not permission to use it.

Don't add user tables, roles, sign-up or public hosting until the owner starts that stage.
If a shortcut would break one of these rules, ask first.

## Checks

- `python3 pipeline/check_all.py` runs every check. Run it before you open or update a pull request. GitHub runs the same command.
- The checks are listed in `pipeline/checks.json`.
- Every test must fail when the code it covers is wrong.
- A `not-built-yet.txt` list names approved examples whose code doesn't exist yet. When your code makes one pass, take it off the list. Never add one to get a failing test through.
- `placeholder/` is a throwaway app for trying out the build pipeline. Its rules are in `placeholder/DESIGN.md`.

## Superpowers

The skills in `.claude/skills/` are [Superpowers](https://github.com/obra/superpowers), copied unmodified (MIT, see `.claude/skills/LICENSE.superpowers`).
The version is in `.claude/skills/SUPERPOWERS_VERSION`.
They are committed here, not installed as a plugin, so they apply to this repository only.

- Skill names have no `superpowers:` prefix here. Where a skill says `superpowers:brainstorming`, invoke `brainstorming`.
- `.github/workflows/update-superpowers.yml` opens a pull request for each new release. Don't edit the copied skills: updates overwrite them.

The plugin loads the following at session start through a hook. Hooks don't run in cloud project threads, so it is imported instead:

@.claude/skills/using-superpowers/SKILL.md
