'use strict';

const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const http = require('node:http');
const crypto = require('node:crypto');
const zlib = require('node:zlib');
const { execFileSync, spawnSync } = require('node:child_process');

const platform = require('../lib/platform');
const { extractTar } = require('../lib/tar');
const run = require('../lib/run');
const { downloadBinary } = require('../lib/download');

const pkgDir = path.join(__dirname, '..');
const repoRoot = path.join(pkgDir, '..');
const launcher = path.join(pkgDir, 'bin', 'git-discuss.js');
const isWindows = process.platform === 'win32';
const hasTar = !isWindows && spawnSync('tar', ['--version']).status === 0;

function tmpDir() {
  return fs.mkdtempSync(path.join(os.tmpdir(), 'git-discuss-npm-'));
}

function cargoBinary() {
  for (const p of [path.join(repoRoot, 'target', 'debug', platform.binaryName()), path.join(repoRoot, 'target', 'release', platform.binaryName())]) {
    if (fs.existsSync(p)) return p;
  }
  return null;
}

/** Build `<dir>/<name>.tar.gz` with the system tar from a directory of files. */
function makeTarGz(files, out) {
  const src = tmpDir();
  for (const [name, content] of Object.entries(files)) {
    const p = path.join(src, name);
    fs.mkdirSync(path.dirname(p), { recursive: true });
    fs.writeFileSync(p, content, { mode: 0o755 });
  }
  execFileSync('tar', ['czf', out, '-C', src, '.']);
  return fs.readFileSync(out);
}

function serve(routes) {
  const server = http.createServer((req, res) => {
    const hit = routes[req.url];
    if (!hit) {
      res.writeHead(404).end('not found');
      return;
    }
    res.writeHead(200, { 'content-type': 'application/octet-stream' });
    res.end(hit);
  });
  return new Promise((resolve) => server.listen(0, '127.0.0.1', () => resolve({ server, base: `http://127.0.0.1:${server.address().port}` })));
}

test('platform mapping covers the supported matrix', () => {
  assert.equal(platform.targetTriple('darwin', 'arm64'), 'aarch64-apple-darwin');
  assert.equal(platform.targetTriple('darwin', 'x64'), 'x86_64-apple-darwin');
  assert.equal(platform.targetTriple('linux', 'x64'), 'x86_64-unknown-linux-gnu');
  assert.equal(platform.targetTriple('linux', 'arm64'), 'aarch64-unknown-linux-gnu');
  assert.equal(platform.targetTriple('win32', 'x64'), 'x86_64-pc-windows-msvc');
  assert.equal(platform.targetTriple('linux', 'x64', { GIT_DISCUSS_LIBC: 'musl' }), 'x86_64-unknown-linux-musl');
  assert.throws(() => platform.targetTriple('freebsd', 'x64'), /unsupported platform/);
  assert.equal(platform.binaryName('win32'), 'git-discuss.exe');
  assert.equal(platform.binaryName('darwin'), 'git-discuss');
});

test('extractTar reads ustar archives written by tar (incl. nested dirs)', { skip: !hasTar }, () => {
  const tgz = makeTarGz(
    { 'dist/git-discuss': '#!/bin/sh\necho real\n', 'dist/README.txt': 'hi\n' },
    path.join(tmpDir(), 'a.tar.gz'),
  );
  const entries = extractTar(zlib.gunzipSync(tgz));
  const bin = entries.find((e) => path.basename(e.name) === 'git-discuss');
  assert.ok(bin, 'binary entry present');
  assert.equal(bin.data.toString(), '#!/bin/sh\necho real\n');
  assert.equal(bin.mode & 0o777, 0o755);
  assert.ok(entries.some((e) => e.name.endsWith('README.txt')));
});

test('extractTar handles GNU long names and pax path records', () => {
  // Build a tiny archive by hand: one pax header with a long path + the file it describes.
  const longName = 'dist/' + 'x'.repeat(150) + '/git-discuss';
  const header = (name, size, type) => {
    const b = Buffer.alloc(512);
    b.write(name, 0, 100, 'utf8');
    b.write('0000755\0', 100);
    b.write(size.toString(8).padStart(11, '0') + '\0', 124);
    b.write(type, 156);
    b.write('ustar\0', 257);
    b.write('00', 263);
    return b;
  };
  const pax = `${String(longName.length + 6).padStart(2, '0')} path=${longName}\n`;
  const paxData = Buffer.from(pax);
  const file = Buffer.from('#!/bin/sh\necho pax\n');
  const chunks = [
    header('pax-header', paxData.length, 'x'),
    paxData,
    Buffer.alloc(512 - paxData.length),
    header('truncated-name', file.length, '0'),
    file,
    Buffer.alloc(512 - file.length),
    Buffer.alloc(1024),
  ];
  const entries = extractTar(Buffer.concat(chunks));
  assert.equal(entries.length, 1);
  assert.equal(entries[0].name, longName);
  assert.equal(entries[0].data.toString(), '#!/bin/sh\necho pax\n');
});

test('musl is detected automatically on Linux (Alpine), overridable via GIT_DISCUSS_LIBC', () => {
  const glibcReport = { getReport: () => ({ header: { glibcVersionRuntime: '2.36' } }) };
  const muslReport = { getReport: () => ({ header: {} }) };
  const noFiles = () => false;
  const alpine = (p) => p === '/etc/alpine-release';
  // the filesystem probe is injected, so the result never depends on the host running the test
  assert.equal(platform.detectLibc('linux', {}, glibcReport, noFiles), 'glibc');
  assert.equal(platform.detectLibc('linux', {}, muslReport, noFiles), 'glibc', 'no glibc info, probe misses → glibc');
  assert.equal(platform.detectLibc('linux', {}, muslReport, alpine), 'musl', 'Alpine probe hit → musl');
  const muslLd = { x64: '/lib/ld-musl-x86_64.so.1', arm64: '/lib/ld-musl-aarch64.so.1' }[process.arch];
  if (muslLd) {
    assert.equal(platform.detectLibc('linux', {}, muslReport, (p) => p === muslLd), 'musl', 'ld-musl probe for the host arch → musl');
  }
  assert.equal(platform.detectLibc('linux', {}, muslReport, (p) => p === '/lib/ld-musl-sparc.so.1'), 'glibc', 'wrong arch → glibc');
  assert.equal(platform.detectLibc('linux', { GIT_DISCUSS_LIBC: 'musl' }, glibcReport), 'musl');
  assert.equal(platform.detectLibc('linux', { GIT_DISCUSS_LIBC: 'glibc' }, muslReport), 'glibc');
  assert.equal(platform.detectLibc('darwin', { GIT_DISCUSS_LIBC: 'musl' }), 'glibc', 'non-linux never musl');
  assert.equal(platform.targetTriple('linux', 'x64', { GIT_DISCUSS_LIBC: 'musl' }), 'x86_64-unknown-linux-musl');
  assert.equal(platform.targetTriple('linux', 'arm64', { GIT_DISCUSS_LIBC: 'musl' }), 'aarch64-unknown-linux-musl');
});

test('candidatePaths prefers GIT_DISCUSS_BINARY, then local bin, then cache', () => {
  const env = { GIT_DISCUSS_BINARY: '/custom/gd', GIT_DISCUSS_CACHE_DIR: '/cache/root' };
  const cands = run.candidatePaths(env);
  assert.equal(cands[0].path, '/custom/gd');
  assert.equal(cands[0].source, 'GIT_DISCUSS_BINARY');
  const local = cands.find((c) => c.source === 'npm/bin');
  assert.equal(local.path, path.join(pkgDir, 'bin', `git-discuss-${platform.platformKey()}${isWindows ? '.exe' : ''}`));
  const cache = cands[cands.length - 1];
  assert.equal(cache.source, 'cache');
  assert.ok(cache.path.startsWith(path.join('/cache/root', require('../package.json').version)));
});

test('platform companion package name follows the package scope', () => {
  assert.equal(run.platformPackageName('darwin-arm64', '@dspo/git-discuss'), '@dspo/git-discuss-darwin-arm64');
  assert.equal(run.platformPackageName('linux-x64', 'git-discuss'), 'git-discuss-linux-x64');
  const key = platform.platformKey();
  assert.equal(run.platformPackageName(key), `@dspo/git-discuss-${key}`);
  const sources = run.candidatePaths({}).map((c) => c.source);
  assert.ok(sources.includes('npm/bin') && sources.includes('cache'), sources.join(', '));
});

test('downloadBase honours env overrides', () => {
  assert.equal(run.downloadBase({}), run.DEFAULT_BASE);
  assert.equal(run.downloadBase({ GIT_DISCUSS_DOWNLOAD_BASE: 'https://example.com/x/' }), 'https://example.com/x');
  assert.equal(run.downloadBase({ npm_config_git_discuss_download_base: 'https://example.com/y' }), 'https://example.com/y');
});

test('downloadBinary fetches, verifies sha256 and installs an executable', { skip: isWindows || !hasTar }, async () => {
  const tgz = makeTarGz({ 'git-discuss': '#!/bin/sh\necho stub-binary "$@"\n' }, path.join(tmpDir(), 'b.tar.gz'));
  const sum = crypto.createHash('sha256').update(tgz).digest('hex');
  const { server, base } = await serve({ '/git-discuss-0.0.0-test.tar.gz': tgz, '/git-discuss-0.0.0-test.tar.gz.sha256': `${sum}  git-discuss-0.0.0-test.tar.gz\n` });
  try {
    const dest = path.join(tmpDir(), 'cache', 'git-discuss');
    await downloadBinary({ url: `${base}/git-discuss-0.0.0-test.tar.gz`, sha256Url: `${base}/git-discuss-0.0.0-test.tar.gz.sha256`, dest, binaryName: 'git-discuss' });
    assert.equal(execFileSync(dest, ['a', 'b']).toString(), 'stub-binary a b\n');
  } finally {
    server.close();
  }
});

test('downloadBinary rejects a checksum mismatch and leaves nothing behind', { skip: isWindows || !hasTar }, async () => {
  const tgz = makeTarGz({ 'git-discuss': '#!/bin/sh\necho evil\n' }, path.join(tmpDir(), 'c.tar.gz'));
  const { server, base } = await serve({ '/a.tar.gz': tgz, '/a.tar.gz.sha256': `${'0'.repeat(64)}  a.tar.gz\n` });
  try {
    const dest = path.join(tmpDir(), 'cache', 'git-discuss');
    await assert.rejects(
      downloadBinary({ url: `${base}/a.tar.gz`, sha256Url: `${base}/a.tar.gz.sha256`, dest, binaryName: 'git-discuss' }),
      /checksum mismatch/,
    );
    assert.equal(fs.existsSync(dest), false);
  } finally {
    server.close();
  }
});

test('downloadBinary proceeds when the checksum file is missing (404)', { skip: isWindows || !hasTar }, async () => {
  const tgz = makeTarGz({ 'git-discuss': '#!/bin/sh\necho nou\n' }, path.join(tmpDir(), 'd.tar.gz'));
  const { server, base } = await serve({ '/d.tar.gz': tgz });
  try {
    const dest = path.join(tmpDir(), 'cache', 'git-discuss');
    await downloadBinary({ url: `${base}/d.tar.gz`, sha256Url: `${base}/d.tar.gz.sha256`, dest, binaryName: 'git-discuss' });
    assert.equal(fs.existsSync(dest), true);
  } finally {
    server.close();
  }
});

test('ensureBinary downloads into the cache on first run and reuses it afterwards', { skip: isWindows || !hasTar }, async () => {
  const tgz = makeTarGz({ 'git-discuss': '#!/bin/sh\necho from-cache\n' }, path.join(tmpDir(), 'e.tar.gz'));
  const { server, base } = await serve({ [`/v${require('../package.json').version}/git-discuss-${platform.targetTriple()}.tar.gz`]: tgz });
  const cache = tmpDir();
  const logs = [];
  try {
    const env = { GIT_DISCUSS_CACHE_DIR: cache, GIT_DISCUSS_DOWNLOAD_BASE: base };
    // make sure no local build is picked up: resolve against a copy of the candidate list
    const localBin = path.join(pkgDir, 'bin', `git-discuss-${platform.platformKey()}`);
    const saved = fs.existsSync(localBin) ? fs.readFileSync(localBin) : null;
    if (saved) fs.unlinkSync(localBin);
    try {
      const first = await run.ensureBinary({ env, log: (m) => logs.push(m) });
      assert.equal(first.source, 'cache');
      assert.ok(logs.some((m) => /downloading/.test(m)), logs.join('\n'));
      assert.equal(execFileSync(first.path).toString(), 'from-cache\n');
      const second = await run.ensureBinary({ env, log: (m) => logs.push(m) });
      assert.equal(second.path, first.path);
      assert.equal(logs.filter((m) => /downloading/.test(m)).length, 1, 'second run must hit the cache');
    } finally {
      if (saved) fs.writeFileSync(localBin, saved, { mode: 0o755 });
    }
  } finally {
    server.close();
  }
});

test('launcher forwards arguments and exit codes to the native binary', { skip: !cargoBinary() }, () => {
  const env = { ...process.env, GIT_DISCUSS_BINARY: cargoBinary(), GIT_DISCUSS_LANG: 'en' };
  const v = spawnSync(process.execPath, [launcher, '--version'], { env, encoding: 'utf8' });
  assert.equal(v.status, 0, v.stderr);
  assert.match(v.stdout, /^git-discuss \d+\.\d+\.\d+/);
  // outside a repository the binary exits 2 — the launcher must propagate it
  const outside = spawnSync(process.execPath, [launcher, 'list'], { env: { ...env, GIT_DISCUSS_BINARY: cargoBinary() }, cwd: os.tmpdir(), encoding: 'utf8' });
  assert.equal(outside.status, 2, outside.stderr);
  assert.match(outside.stderr, /not a git repository/);
  // stdin passthrough
  const body = spawnSync(process.execPath, [launcher, 'add', 'x:1', '--agent', 'a', '--body-file', '-'], {
    env,
    input: 'from stdin',
    cwd: path.dirname(cargoBinary()),
    encoding: 'utf8',
  });
  assert.equal(body.status, 2);
});

test('npx end-to-end: npm pack → install → npx git-discuss', { skip: !cargoBinary() || isWindows }, () => {
  const work = tmpDir();
  const packOut = execFileSync('npm', ['pack', pkgDir, '--pack-destination', work, '--json'], { encoding: 'utf8', env: { ...process.env, npm_config_cache: path.join(work, '.npm') } });
  const tarball = path.join(work, JSON.parse(packOut)[0].filename);
  const project = path.join(work, 'project');
  fs.mkdirSync(project);
  fs.writeFileSync(path.join(project, 'package.json'), JSON.stringify({ name: 'p', private: true }));
  execFileSync('npm', ['install', '--no-audit', '--no-fund', '--loglevel=error', tarball], { cwd: project, encoding: 'utf8', env: { ...process.env, npm_config_cache: path.join(work, '.npm') } });
  const env = { ...process.env, GIT_DISCUSS_BINARY: cargoBinary(), npm_config_cache: path.join(work, '.npm'), GIT_DISCUSS_LANG: 'en' };
  // git finds `git-discuss` on PATH → `git discuss` works through the shim
  const repo = path.join(work, 'repo');
  fs.mkdirSync(repo);
  execFileSync('git', ['init', '-q'], { cwd: repo });
  const init = spawnSync('git', ['discuss', 'init'], { cwd: repo, encoding: 'utf8', env: { ...env, PATH: `${path.join(project, 'node_modules', '.bin')}${path.delimiter}${process.env.PATH}` } });
  assert.equal(init.status, 0, init.stderr);
  assert.match(init.stdout, /hooks pre-commit, post-commit, pre-merge-commit/);
  const version = spawnSync('npx', ['--no-install', 'git-discuss', '--version'], { cwd: project, encoding: 'utf8', env });
  assert.equal(version.status, 0, version.stderr);
  assert.match(version.stdout, /^git-discuss \d+\.\d+\.\d+/);
});
