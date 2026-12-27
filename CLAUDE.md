# mcp-proxy

## Superpowers

The skills in `.claude/skills/` are [Superpowers](https://github.com/obra/superpowers), copied unmodified (MIT, see `.claude/skills/LICENSE.superpowers`).
The version is in `.claude/skills/SUPERPOWERS_VERSION`.
They are committed here, not installed as a plugin, so they apply to this repository only.

- Skill names have no `superpowers:` prefix here. Where a skill says `superpowers:brainstorming`, invoke `brainstorming`.
- `.github/workflows/update-superpowers.yml` opens a pull request for each new release. Don't edit the copied skills: updates overwrite them.

The plugin loads the following at session start through a hook. Hooks don't run in cloud project threads, so it is imported instead:

@.claude/skills/using-superpowers/SKILL.md
