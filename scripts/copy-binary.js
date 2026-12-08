#!/usr/bin/env node
'use strict';

// Copy the cargo release binary next to the npm launcher so `npx git-discuss` (and the JS tests)
// use the local build instead of downloading: npm/bin/git-discuss-<os>-<cpu>[.exe]

const fs = require('node:fs');
const path = require('node:path');

const repo = path.join(__dirname, '..');
const { platformKey, binaryName } = require(path.join(repo, 'npm', 'lib', 'platform.js'));

const src = path.join(repo, 'target', 'release', binaryName());
const isWindows = process.platform === "win32";
const key = platformKey();
const dest = path.join(repo, 'npm', 'bin', `git-discuss-${key}${isWindows ? '.exe' : ''}`);

if (!fs.existsSync(src)) {
  console.error(`copy-binary: ${src} not found — run \`cargo build --release\` first`);
  process.exit(1);
}
fs.mkdirSync(path.dirname(dest), { recursive: true });
for (const f of fs.readdirSync(path.dirname(dest))) {
  if (f.startsWith('git-discuss-')) fs.unlinkSync(path.join(path.dirname(dest), f));
}
fs.copyFileSync(src, dest);
fs.chmodSync(dest, 0o755);
const mb = (fs.statSync(dest).size / 1024 / 1024).toFixed(2);
console.log(`copy-binary: target/release/${binaryName()} → ${path.relative(repo, dest)} (${mb} MB)`);
