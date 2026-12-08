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

function targetTriple(platform = process.platform, cpu = process.arch, env = process.env) {
  const key = platformKey(platform, cpu);
  const triple = TARGETS[key];
  if (!triple) {
    throw new Error(
      `git-discuss: unsupported platform "${key}" (supported: ${Object.keys(TARGETS).join(', ')})`,
    );
  }
  if (triple.endsWith('-gnu') && String(env.GIT_DISCUSS_LIBC || '').toLowerCase() === 'musl') {
    return triple.replace(/-gnu$/, '-musl');
  }
  return triple;
}

function binaryName(platform = process.platform) {
  return platform === 'win32' ? 'git-discuss.exe' : 'git-discuss';
}

module.exports = { TARGETS, platformKey, targetTriple, binaryName };
