# @webrain/cli

The `webrain` command for Node users. This package is a small downloader, not a
bundled binary: it fetches the prebuilt Rust binary for your platform from the
GitHub release, verifies it against the release's `checksums.txt`, caches it, and
runs it with your arguments.

## Requirements

- Node.js 18 or newer.
- Network access the first time a version is used. After that the binary is
  cached and runs offline.

## Use

```bash
npx @webrain/cli --version
npx @webrain/cli doctor
npx @webrain/cli install          # first run: downloads Chrome for Testing
npx @webrain/cli mcp --http 9223
```

Or install it globally:

```bash
npm install -g @webrain/cli
webrain doctor
```

The command is the same `webrain` CLI the shell installers provide. There are no
runtime dependencies, no postinstall scripts, and no telemetry. Once the npm
package is installed, the shim makes only two network requests — the release
binary and its checksums file — and only when that version is not cached.

## What it downloads

| Platform | Release asset |
|---|---|
| Linux x86_64, glibc | `webrain-linux-x86_64` |
| Linux x86_64, musl | `webrain-linux-x86_64-musl` |
| Linux aarch64, glibc | `webrain-linux-aarch64` |
| Linux aarch64, musl | `webrain-linux-aarch64-musl` |
| macOS Apple Silicon | `webrain-macos-aarch64` |
| macOS Intel | `webrain-macos-x86_64` |
| Windows x86_64 | `webrain-windows-x86_64.exe` |
| Windows aarch64 | `webrain-windows-aarch64.exe` |

On Linux the musl build is chosen when the running Node was built against musl
(`process.report`) or `ldd --version` reports musl; otherwise the glibc build is
used. Other platforms and architectures get a clear error pointing at the shell
installer, because no prebuilt binary is published for them.

Downloads are verified with SHA-256 against the release's `checksums.txt` before
the file is made executable. A missing checksum entry or a mismatch aborts the
install; nothing is written to the cache in that case. The verified binary is
written to a temporary file and renamed into place, so an interrupted download
cannot replace a working install.

## Cache and environment

- `WEBRAIN_INSTALL_DIR` — put the binary in this directory instead of the
  default cache. It is the same variable `scripts/install.sh` uses. If a
  `webrain` binary is already there, it is used as-is.
- `WEBRAIN_VERSION` — pin a release, for example
  `WEBRAIN_VERSION=0.24.3 npx @webrain/cli --version`. A leading `v` is
  accepted. The default is this package's own version.

Default cache: `~/.cache/webrain/<version>/`.

## Unsupported platforms

Prebuilt binaries exist for the targets in the table above. Elsewhere, use the
shell installers or build from source:

```bash
# Linux / macOS
curl -fsSL https://raw.githubusercontent.com/prokopis3/webrain/main/scripts/install.sh | bash
```

```powershell
# Windows
irm https://raw.githubusercontent.com/prokopis3/webrain/main/scripts/install.ps1 | iex
```

## Monorepo development

Run the shim in place, with no install step:

```bash
node integrations/npm/webrain-cli/bin/webrain.js --version
```

The version in `package.json` is maintained by hand: bump it in the same commit
as `[workspace.package].version` in the root `Cargo.toml`. The package must not
claim a version whose release assets are not on GitHub yet.

Maintainers publish with the workflow shipped next to this package (publish-npm.workflow.yml); copy it to `.github/workflows/publish-npm.yml` with a token that has the GitHub `workflow` scope
(`workflow_dispatch`, `NPM_TOKEN` secret, `--provenance`). It is intentionally
not triggered by a tag: `release.yml` uploads the binaries for the same tag, and
npm must not announce a version while those assets are still building.
