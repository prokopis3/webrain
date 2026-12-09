# ClawHub publish sources

Two artifacts are published from here to <https://clawhub.ai>:

| Artifact | Path | Command |
|---|---|---|
| Bundle plugin `webrain` | `clawhub/webrain/` | `clawhub package publish . --family bundle-plugin --bundle-format claude --version 1.0.2 --wait` |
| Skill `webrain` | `clawhub/webrain/skills/webrain/` | `clawhub skill publish . --slug webrain --name "Webrain" --categories research --topics "scraping,browser-automation,mcp,anti-bot,stealth"` |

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

`skills/webrain/` here is a curated copy of the repo skill: the **16-file main
bundle** (`SKILL.md`, `references/` ×8, `workflows/` ×3, `prompts/`, `evals/`,
`credentials/`, `scripts/`) — the same set the published skill ships. It is
**not** the whole `skills/webrain/` tree: the sibling directories
(`product-market-research`, `web-research`, `monitoring`, `page-tiles`,
`pdf-extraction`, `domain-links`, `auth-media-vision`) are separate skills and
are published separately.

The mirror carries one addition for ClawHub — the runtime requirement block in
`SKILL.md` frontmatter:

```yaml
metadata:
  openclaw:
    requires:
      bins: ["webrain"]
```

Keep the copy in sync when the skill changes; the repo copy is the source
(`cp -r skills/webrain/{SKILL.md,references,workflows,prompts,evals,credentials,scripts}
clawhub/webrain/skills/webrain/`, then re-add the `openclaw:` block). Current
published versions: bundle plugin **1.0.2**, skill **1.0.2** (skill content
version `0.13.2`).
