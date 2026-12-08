'use strict';

const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const zlib = require('node:zlib');

const { extractTar } = require('./tar');

async function fetchBuffer(url) {
  const res = await fetch(url, { redirect: 'follow', headers: { 'user-agent': 'git-discuss-npm' } });
  if (!res.ok) {
    const err = new Error(`GET ${url} → HTTP ${res.status}`);
    err.status = res.status;
    throw err;
  }
  return Buffer.from(await res.arrayBuffer());
}

function sha256(buf) {
  return crypto.createHash('sha256').update(buf).digest('hex');
}

/**
 * Download `<asset>.tar.gz`, verify it against `<asset>.tar.gz.sha256` when that file exists,
 * extract the binary and move it atomically to `dest`.
 */
async function downloadBinary({ url, sha256Url, dest, binaryName, log = () => {} }) {
  const tgz = await fetchBuffer(url);
  if (sha256Url) {
    try {
      const expected = (await fetchBuffer(sha256Url)).toString('utf8').trim().split(/\s+/)[0].toLowerCase();
      const actual = sha256(tgz);
      if (expected && expected !== actual) {
        throw new Error(`checksum mismatch for ${url}\n  expected ${expected}\n  actual   ${actual}`);
      }
      log(`git-discuss: verified sha256 ${actual.slice(0, 12)}…`);
    } catch (e) {
      if (e && e.status === 404) {
        log(`git-discuss: no checksum file next to the release asset, skipping verification`);
      } else {
        throw e;
      }
    }
  }
  const entries = extractTar(zlib.gunzipSync(tgz)).filter((e) => path.basename(e.name) === binaryName);
  if (entries.length === 0) {
    throw new Error(`${url} does not contain ${binaryName}`);
  }
  const entry = entries[0];
  fs.mkdirSync(path.dirname(dest), { recursive: true });
  const tmp = `${dest}.tmp-${process.pid}-${Date.now()}`;
  fs.writeFileSync(tmp, entry.data, { mode: 0o755 });
  if (process.platform !== 'win32') fs.chmodSync(tmp, 0o755);
  fs.renameSync(tmp, dest);
  return dest;
}

module.exports = { downloadBinary, sha256 };
