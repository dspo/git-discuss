'use strict';

/**
 * Platform → Rust target triple mapping.
 *
 * Release assets are named `git-discuss-<triple>.tar.gz` and contain a single `git-discuss[.exe]`.
 */

const TARGETS = {
  'darwin-arm64': 'aarch64-apple-darwin',
  'darwin-x64': 'x86_64-apple-darwin',
  'linux-arm64': 'aarch64-unknown-linux-gnu',
  'linux-x64': 'x86_64-unknown-linux-gnu',
  'win32-x64': 'x86_64-pc-windows-msvc',
  'win32-arm64': 'aarch64-pc-windows-msvc',
};

function platformKey(platform = process.platform, cpu = process.arch) {
  return `${platform}-${cpu}`;
}

/**
 * Which libc a Linux userland runs: `musl` (Alpine, Void, busybox images) or `glibc`.
 * Node only reports `glibcVersionRuntime` on glibc builds, so its absence means musl;
 * `GIT_DISCUSS_LIBC=glibc|musl` overrides detection.
 */
function detectLibc(platform = process.platform, env = process.env, report = process.report, exists = null) {
  if (platform !== 'linux') return 'glibc';
  const forced = String(env.GIT_DISCUSS_LIBC || '').toLowerCase();
  if (forced === 'musl') return 'musl';
  if (forced === 'glibc' || forced === 'gnu') return 'glibc';
  try {
    if (report && typeof report.getReport === 'function') {
      const header = report.getReport().header || {};
      if (header.glibcVersionRuntime) return 'glibc';
    }
  } catch {
    // fall through to the filesystem probe
  }
  try {
    const fs = require('node:fs');
    const has = exists || ((p) => fs.existsSync(p));
    if (has('/etc/alpine-release')) return 'musl';
    const arch = { x64: 'x86_64', arm64: 'aarch64' }[process.arch];
    if (arch && has(`/lib/ld-musl-${arch}.so.1`)) return 'musl';
  } catch {
    // ignore
  }
  return 'glibc';
}

function targetTriple(platform = process.platform, cpu = process.arch, env = process.env) {
  const key = platformKey(platform, cpu);
  const triple = TARGETS[key];
  if (!triple) {
    throw new Error(
      `git-discuss: unsupported platform "${key}" (supported: ${Object.keys(TARGETS).join(', ')})`,
    );
  }
  if (triple.endsWith('-gnu') && detectLibc(platform, env) === 'musl') {
    return triple.replace(/-gnu$/, '-musl');
  }
  return triple;
}

function binaryName(platform = process.platform) {
  return platform === 'win32' ? 'git-discuss.exe' : 'git-discuss';
}

module.exports = { TARGETS, platformKey, targetTriple, binaryName, detectLibc };
