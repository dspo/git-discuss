'use strict';

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

/**
 * Downloaded binaries live in an OS cache directory, keyed by version and platform:
 *   macOS:   ~/Library/Caches/git-discuss/<version>/<os>-<cpu>/git-discuss
 *   Linux:   ~/.cache/git-discuss/...            (honours XDG_CACHE_HOME)
 *   Windows: %LOCALAPPDATA%\git-discuss\...
 * Override with GIT_DISCUSS_CACHE_DIR.
 */
function cacheDir(env = process.env) {
  if (env.GIT_DISCUSS_CACHE_DIR) return env.GIT_DISCUSS_CACHE_DIR;
  if (process.platform === 'darwin') {
    return path.join(os.homedir(), 'Library', 'Caches', 'git-discuss');
  }
  if (process.platform === 'win32') {
    return path.join(env.LOCALAPPDATA || path.join(os.homedir(), 'AppData', 'Local'), 'git-discuss');
  }
  return path.join(env.XDG_CACHE_HOME || path.join(os.homedir(), '.cache'), 'git-discuss');
}

function cachedBinaryPath(version, key, binaryName, env = process.env) {
  return path.join(cacheDir(env), version, key, binaryName);
}

module.exports = { cacheDir, cachedBinaryPath };
