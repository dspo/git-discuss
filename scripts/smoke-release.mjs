#!/usr/bin/env node
// Validate a release tarball exactly the way the npx launcher consumes it:
// verify the sidecar .sha256, gunzip, extract with the launcher's own tar reader,
// make the binary executable, run `--version` and compare with the package version.
//
//   node scripts/smoke-release.mjs dist/git-discuss-<triple>.tar.gz [expected-version]
//
// Only meaningful on a runner that can execute the target (native builds, or static musl on Linux).

import { createRequire } from 'node:module';
import { readFileSync, mkdtempSync, writeFileSync, chmodSync, rmSync, existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, basename } from 'node:path';
import { gunzipSync } from 'node:zlib';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';

const require = createRequire(import.meta.url);
const { extractTar } = require('../npm/lib/tar.js');
const { binaryName } = require('../npm/lib/platform.js');
const pkg = require('../npm/package.json');

const [archive, expected = pkg.version] = process.argv.slice(2);
if (!archive) {
  console.error('usage: node scripts/smoke-release.mjs <git-discuss-<triple>.tar.gz> [expected-version]');
  process.exit(2);
}
const tgz = readFileSync(archive);
const fail = (msg) => {
  console.error(`✖ ${basename(archive)}: ${msg}`);
  process.exit(1);
};

if (existsSync(`${archive}.sha256`)) {
  const want = readFileSync(`${archive}.sha256`, 'utf8').trim().split(/\s+/)[0].toLowerCase();
  const got = createHash('sha256').update(tgz).digest('hex');
  if (want !== got) fail(`checksum mismatch (sidecar ${want.slice(0, 12)}…, archive ${got.slice(0, 12)}…)`);
}

const binName = binaryName();
const entry = extractTar(gunzipSync(tgz)).find((e) => basename(e.name) === binName);
if (!entry) fail(`archive does not contain ${binName}`);

const dir = mkdtempSync(join(tmpdir(), 'git-discuss-smoke-'));
const exe = join(dir, binName);
try {
  writeFileSync(exe, entry.data, { mode: 0o755 });
  if (process.platform !== 'win32') chmodSync(exe, 0o755);
  const r = spawnSync(exe, ['--version'], { encoding: 'utf8' });
  if (r.error) fail(r.error.message);
  if (r.status !== 0) fail(`--version exited ${r.status}: ${(r.stderr || '').trim()}`);
  const out = (r.stdout || '').trim();
  if (!out.endsWith(expected)) fail(`--version printed "${out}", expected ${expected}`);
  console.log(`✓ ${basename(archive)} → ${out}`);
} finally {
  rmSync(dir, { recursive: true, force: true });
}
