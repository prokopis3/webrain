# ClawHub publish sources

Two artifacts are published from here to <https://clawhub.ai>:

| Artifact | Path | Command |
|---|---|---|
| Bundle plugin `webrain` | `clawhub/webrain-plugin/` | `clawhub package publish . --family bundle-plugin --bundle-format claude --version 1.0.0 --wait` |
| Skill `webrain` | `clawhub/webrain-plugin/skills/webrain/` | `clawhub skill publish . --slug webrain --name "Webrain" --categories research --topics "scraping,browser-automation,mcp,anti-bot,stealth"` |

The bundle is the single source of truth for the published skill payload:
`.claude-plugin/plugin.json` marks it as a Claude-format bundle, `.mcp.json`
wires the `webrain mcp` stdio server, and `skills/webrain/` holds the skill plus
its `references/` and `workflows/`.

## Why a bundle, not a code plugin

OpenClaw maps bundle content into native features: skill roots load as skills
and `.mcp.json` servers are launched and exposed as `webrain__<tool>`. A code
plugin would need a TypeScript runtime, an `openclaw` peer dependency and built
`dist/` JavaScript to expose the same tools the MCP server already provides.

## Regenerating

`skills/webrain/` here is a curated copy of the repo skill (`SKILL.md`,
`references/`, `workflows/`) with one addition for ClawHub — the runtime
requirement block:

```yaml
metadata:
  openclaw:
    requires:
      bins: ["webrain"]
```

Keep the two in sync when the skill changes; the repo copy is the source.
