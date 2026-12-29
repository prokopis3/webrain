# @ixnk/webrain

The `webrain` command for Node and Bun users. This package is a small downloader, not a
bundled binary: it fetches the prebuilt Rust binary for your platform from the
GitHub release, verifies it against the release's `checksums.txt`, caches it, and
runs it with your arguments.

## Requirements

- Node.js 18 or newer, or Bun.
- Network access the first time a version is used. After that the binary is
  cached and runs offline.

## Install globally (recommended)

```bash
npm install -g @ixnk/webrain
# or with Bun
bun add -g @ixnk/webrain
```

Then use the plain command:

```bash
webrain --version
webrain install          # first run: downloads Chrome for Testing
webrain doctor
webrain mcp --http 9223
```

## Run without installing

```bash
npx @ixnk/webrain --version
bunx @ixnk/webrain --version
```

The command is the same `webrain` CLI the shell installers provide. There are no
runtime dependencies, no postinstall scripts, and no telemetry. Once the
package is installed (npm or Bun), the shim makes only two network requests — the release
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
  `WEBRAIN_VERSION=0.25.0 npx @ixnk/webrain --version`. A leading `v` is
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

Maintainers publish through [`.github/workflows/publish-npm.yml`](../../../.github/workflows/publish-npm.yml).
It runs automatically after the `Release` workflow completes successfully, and can
also be dispatched manually once the release assets exist. It validates the shim,
checks that `package.json` and `Cargo.toml` agree, skips a version already on the
registry, and runs `npm publish --access public --provenance`.

**Required repository secret:** `NPM_TOKEN` — an npm automation token (or a granular
token with read/write permission and 2FA bypass) belonging to an account that can
publish in the `@ixnk` npm scope. The workflow uses the built-in OIDC
`id-token` for provenance; a GitHub token cannot publish to npm. If the version is
not yet on npm and `NPM_TOKEN` is unset, the token check fails with instructions.
