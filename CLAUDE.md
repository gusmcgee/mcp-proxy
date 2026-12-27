# mcp-proxy

## Superpowers

The skills in `.claude/skills/` are [Superpowers](https://github.com/obra/superpowers) v7.1.0, copied unmodified (MIT, see `.claude/skills/LICENSE.superpowers`).
They are committed here, not installed as a plugin, so they apply to this repository only.

- Skill names have no `superpowers:` prefix here. Where a skill says `superpowers:brainstorming`, invoke `brainstorming`.
- To update, replace the skill folders with `skills/` from a newer release tag and change the version above.

The plugin loads the following at session start through a hook. Hooks don't run in cloud project threads, so it is imported instead:

@.claude/skills/using-superpowers/SKILL.md
