# ClawHub publish sources

Two artifacts are published from here to <https://clawhub.ai>:

| Artifact | Path | Command |
|---|---|---|
| Bundle plugin `webrain` | `clawhub/webrain/` | `clawhub package publish . --family bundle-plugin --bundle-format claude --version 1.1.0 --wait` |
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

`skills/webrain/` here mirrors the repo's `skills/webrain/` tree — the
**25-file bundle** with 13 skills, including `webrain-harness` and the sibling
skills (`auth-media-vision`, `credentials`, `domain-links`, `monitoring`,
`page-tiles`, `pdf-extraction`, `product-market-research`, `web-research`) plus
`references/`, `workflows/`, `prompts/`, `evals/` and `scripts/`. That matches
what `webrain install skills` writes.

The mirror carries one addition for ClawHub — the runtime requirement block in
the frontmatter of `SKILL.md` and `harness/SKILL.md`:

```yaml
metadata:
  openclaw:
    requires:
      bins: ["webrain"]
```

Keep the copy in sync when the skill changes; the repo copy is the source
(`cp -r skills/webrain/. clawhub/webrain/skills/webrain/`, then re-add the
`openclaw:` blocks). This tree prepares bundle plugin **1.1.0** with skill
content version `0.15.0` (harness skill `0.2.0`). Publish the two artifacts with
the commands above.
