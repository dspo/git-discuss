#!/usr/bin/env node
'use strict';

// Keep npm/package.json's version in lockstep with Cargo.toml (cargo is the source of truth).

const fs = require('node:fs');
const path = require('node:path');

const repo = path.join(__dirname, '..');
const cargo = fs.readFileSync(path.join(repo, 'Cargo.toml'), 'utf8');
const m = /^version\s*=\s*"([^"]+)"/m.exec(cargo);
if (!m) throw new Error('copy-version: cannot find version in Cargo.toml');
const version = m[1];

for (const file of ['npm/package.json', 'package.json']) {
  const p = path.join(repo, file);
  const pkg = JSON.parse(fs.readFileSync(p, 'utf8'));
  if (pkg.version !== version) {
    pkg.version = version;
    fs.writeFileSync(p, JSON.stringify(pkg, null, 2) + '\n');
    console.log(`sync-version: ${file} → ${version}`);
  }
}
