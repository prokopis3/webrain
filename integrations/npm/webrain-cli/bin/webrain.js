#!/usr/bin/env node
'use strict';

// @ixnk/webrain — a zero-dependency downloader for the prebuilt webrain binary.
//
// It is deliberately not a bundled binary: npx must work on a clean machine
// with no install scripts, so the release asset is fetched from GitHub, checked
// against the release's checksums.txt, cached, and executed with the same argv.

const { spawnSync } = require('node:child_process');
const crypto = require('node:crypto');
const fs = require('node:fs');
const https = require('node:https');
const os = require('node:os');
const path = require('node:path');

const REPO = 'prokopis3/webrain';
const RELEASES = `https://github.com/${REPO}/releases/download`;
const INSTALLERS = {
  unix: `https://raw.githubusercontent.com/${REPO}/main/scripts/install.sh`,
  windows: `https://raw.githubusercontent.com/${REPO}/main/scripts/install.ps1`,
};
const TIMEOUT_MS = 60_000;
const MAX_REDIRECTS = 5;
const packageVersion = require('../package.json').version;

function resolveVersion() {
  const raw = String(process.env.WEBRAIN_VERSION || packageVersion).trim().replace(/^v/, '');
  if (!/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/.test(raw)) {
    throw new Error(`invalid version "${raw}" (expected X.Y.Z, e.g. WEBRAIN_VERSION=0.25.0)`);
  }
  return raw;
}

function unsupportedPlatform() {
  throw new Error(
    [
      `no prebuilt binary for ${process.platform}-${process.arch}.`,
      'Published: Linux x86_64/aarch64 (glibc and musl), macOS arm64/x64, Windows x86_64/aarch64.',
      `build from source: https://github.com/${REPO}`,
    ].join('\n  ')
  );
}

function platformAsset() {
  const arch = { x64: 'x86_64', arm64: 'aarch64' }[process.arch];
  if (!arch) return unsupportedPlatform();
  if (process.platform === 'linux') {
    return `webrain-linux-${arch}${isMusl() ? '-musl' : ''}`;
  }
  if (process.platform === 'darwin') return `webrain-macos-${arch}`;
  if (process.platform === 'win32') return `webrain-windows-${arch}.exe`;
  return unsupportedPlatform();
}

function isMusl() {
  try {
    const report = process.report && process.report.getReport();
    if (report && report.header) return !report.header.glibcVersionRuntime;
  } catch {
    // process.report can be disabled; fall through to ldd.
  }
  const probe = spawnSync('ldd', ['--version'], { encoding: 'utf8', timeout: 5000 });
  const text = `${probe.stdout || ''}\n${probe.stderr || ''}`;
  if (/musl/i.test(text)) return true;
  // Unknown/static libc is treated as glibc: it is the common case, and the
  // glibc build runs on any distro with a glibc loader.
  return false;
}

function cachePaths(version) {
  // WEBRAIN_INSTALL_DIR is a plain install directory, the same variable the
  // shell installers use. It is used as-is, so a binary already there wins;
  // leave it unset for one cache directory per version.
  const dir = process.env.WEBRAIN_INSTALL_DIR
    ? path.resolve(process.env.WEBRAIN_INSTALL_DIR)
    : path.join(os.homedir(), '.cache', 'webrain', version);
  const name = process.platform === 'win32' ? 'webrain.exe' : 'webrain';
  return { dir, bin: path.join(dir, name) };
}

function checksumFor(text, asset) {
  for (const line of text.split(/\r?\n/)) {
    const [hash, name] = line.trim().split(/\s+/);
    if (hash && name && name.replace(/^\*/, '') === asset) return hash.toLowerCase();
  }
  return null;
}

function fetch(url, redirects = MAX_REDIRECTS) {
  return new Promise((resolve, reject) => {
    if (!url.startsWith('https://')) {
      reject(new Error(`refusing non-HTTPS URL: ${url}`));
      return;
    }
    const request = https.get(
      url,
      { headers: { 'user-agent': `webrain-npm/${packageVersion}` } },
      (response) => {
        const { statusCode, headers } = response;
        if (statusCode >= 300 && statusCode < 400 && headers.location) {
          response.resume();
          if (redirects <= 0) {
            reject(new Error(`too many redirects fetching ${url}`));
            return;
          }
          resolve(fetch(new URL(headers.location, url).toString(), redirects - 1));
          return;
        }
        if (statusCode !== 200) {
          response.resume();
          reject(new Error(`GET ${url} failed with HTTP ${statusCode}`));
          return;
        }
        const chunks = [];
        response.on('data', (chunk) => chunks.push(chunk));
        response.on('end', () => resolve(Buffer.concat(chunks)));
        response.on('error', reject);
      }
    );
    request.setTimeout(TIMEOUT_MS, () => {
      request.destroy(new Error(`GET ${url} timed out after ${TIMEOUT_MS / 1000}s`));
    });
    request.on('error', reject);
  });
}

async function ensureBinary(version) {
  const { dir, bin } = cachePaths(version);
  if (fs.existsSync(bin)) return bin;

  const asset = platformAsset();
  const base = `${RELEASES}/v${version}`;

  const sums = (await fetch(`${base}/checksums.txt`)).toString('utf8');
  const expected = checksumFor(sums, asset);
  if (!expected) {
    throw new Error(
      `release v${version} has no checksum for ${asset}.\n  ` +
        `See https://github.com/${REPO}/releases/tag/v${version}`
    );
  }

  console.error(`webrain: downloading ${asset} v${version}...`);
  const data = await fetch(`${base}/${asset}`);
  const actual = crypto.createHash('sha256').update(data).digest('hex');
  if (actual !== expected) {
    throw new Error(
      `SHA-256 mismatch for ${asset} (expected ${expected}, got ${actual}); nothing was installed.`
    );
  }

  fs.mkdirSync(dir, { recursive: true });
  const tmp = path.join(
    dir,
    `.${path.basename(bin)}.${process.pid}.${crypto.randomBytes(4).toString('hex')}.tmp`
  );
  try {
    fs.writeFileSync(tmp, data, { mode: 0o755 });
    if (process.platform !== 'win32') fs.chmodSync(tmp, 0o755);
    fs.renameSync(tmp, bin);
  } catch (error) {
    fs.rmSync(tmp, { force: true });
    throw new Error(`could not write ${bin}: ${error.message}`);
  }
  console.error(`webrain: verified SHA-256 and cached at ${bin}`);
  return bin;
}

function run(bin) {
  const result = spawnSync(bin, process.argv.slice(2), { stdio: 'inherit' });
  if (result.error) throw new Error(`could not run ${bin}: ${result.error.message}`);
  return typeof result.status === 'number' ? result.status : 1;
}

async function main() {
  const version = resolveVersion();
  const bin = await ensureBinary(version);
  return run(bin);
}

main()
  .then((code) => process.exit(code))
  .catch((error) => {
    console.error(`webrain: ${error.message}`);
    console.error(
      `  Install without Node:\n` +
        `    Linux/macOS: curl -fsSL ${INSTALLERS.unix} | bash\n` +
        `    Windows:     irm ${INSTALLERS.windows} | iex`
    );
    process.exit(1);
  });
