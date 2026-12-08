'use strict';

/**
 * Launcher logic. Resolution order for the native binary:
 *   1. $GIT_DISCUSS_BINARY
 *   2. platform package `@git-discuss/<os>-<cpu>` (optionalDependencies, when published)
 *   3. `bin/git-discuss-<os>-<cpu>` next to this package (what `npm run build` produces in the repo)
 *      or `target/release/git-discuss` when running from a cargo checkout
 *   4. the cache directory (`lib/cache.js`)
 *   5. first run: download the release tarball into the cache, verify, then run it
 */

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const { platformKey, targetTriple, binaryName } = require('./platform');
const { cachedBinaryPath } = require('./cache');
const { downloadBinary } = require('./download');

const pkg = require('../package.json');
const DEFAULT_BASE = 'https://github.com/dspo/git-discuss/releases/download';

function isExecutableFile(p) {
  try {
    fs.accessSync(p, fs.constants.X_OK);
    return fs.statSync(p).isFile();
  } catch {
    return false;
  }
}

/** Name of the per-platform companion package: `@dspo/git-discuss` → `@dspo/git-discuss-darwin-arm64`. */
function platformPackageName(key, name = pkg.name) {
  if (name.startsWith('@')) {
    const [scope, base] = name.split('/');
    return `${scope}/${base}-${key}`;
  }
  return `${name}-${key}`;
}

/** All places the binary may already be, in priority order. */
function candidatePaths(env = process.env) {
  const key = platformKey();
  const bin = binaryName();
  const ext = bin.endsWith('.exe') ? '.exe' : '';
  const list = [];
  if (env.GIT_DISCUSS_BINARY) {
    list.push({ path: env.GIT_DISCUSS_BINARY, source: 'GIT_DISCUSS_BINARY' });
  }
  const platformPkg = platformPackageName(key);
  try {
    list.push({ path: require.resolve(`${platformPkg}/${bin}`), source: platformPkg });
  } catch {
    // not installed — fine
  }
  list.push({
    path: path.join(__dirname, '..', 'bin', `git-discuss-${key}${ext}`),
    source: 'npm/bin',
  });
  list.push({
    path: path.join(__dirname, '..', '..', '..', 'target', 'release', bin),
    source: 'target/release',
  });
  list.push({ path: cachedBinaryPath(pkg.version, key, bin, env), source: 'cache' });
  return list;
}

function downloadBase(env = process.env) {
  const base = env.GIT_DISCUSS_DOWNLOAD_BASE || env.npm_config_git_discuss_download_base || DEFAULT_BASE;
  return String(base).replace(/\/+$/, '');
}

async function ensureBinary({ log = console.error, env = process.env } = {}) {
  const candidates = candidatePaths(env);
  for (const c of candidates) {
    if (isExecutableFile(c.path)) return c;
  }
  const target = targetTriple(undefined, undefined, env);
  const asset = `git-discuss-${target}.tar.gz`;
  const base = downloadBase(env);
  const cache = candidates[candidates.length - 1];
  log(`git-discuss: first run — downloading ${asset} (v${pkg.version}) from ${base}`);
  await downloadBinary({
    url: `${base}/v${pkg.version}/${asset}`,
    sha256Url: `${base}/v${pkg.version}/${asset}.sha256`,
    dest: cache.path,
    binaryName: binaryName(),
    log,
  });
  return cache;
}

async function main(argv, opts = {}) {
  const found = await ensureBinary(opts);
  const result = spawnSync(found.path, argv, { stdio: 'inherit', env: process.env });
  if (result.error) {
    console.error(`git-discuss: cannot execute ${found.path}: ${result.error.message}`);
    process.exit(1);
  }
  if (result.signal) {
    const signo = os.constants.signals[result.signal] ?? 1;
    process.exit(128 + signo);
  }
  process.exit(result.status == null ? 1 : result.status);
}

module.exports = { main, ensureBinary, candidatePaths, downloadBase, platformPackageName, DEFAULT_BASE };
