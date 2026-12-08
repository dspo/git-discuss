# git-discuss (npm launcher)

`npx @dspo/git-discuss` runs the native `git-discuss` binary (Rust) without any setup:
on first run the launcher downloads the release tarball for your platform into a
cache directory, verifies its SHA-256 and executes it. See the repository
[README](https://github.com/dspo/git-discuss#readme) for the full manual.

```
npx @dspo/git-discuss init
npx @dspo/git-discuss add src/pay.rs:18 --agent security --severity blocking --body "…"
npx @dspo/git-discuss list
```

## Where the binary comes from

Resolution order:

1. `$GIT_DISCUSS_BINARY` — explicit path, never downloaded.
2. `@dspo/git-discuss-<os>-<cpu>` platform package, when installed (optionalDependencies).
3. `bin/git-discuss-<os>-<cpu>` inside this package (what `npm run build` produces in a checkout)
   or `target/release/git-discuss` when running from a cargo checkout.
4. Cache: `~/Library/Caches/git-discuss/<version>/<os>-<cpu>/` (macOS), `~/.cache/git-discuss/…`
   (Linux, honours `XDG_CACHE_HOME`), `%LOCALAPPDATA%\git-discuss\…` (Windows). Override with
   `GIT_DISCUSS_CACHE_DIR`.
5. Download from `https://github.com/dspo/git-discuss/releases/download/v<version>/git-discuss-<triple>.tar.gz`
   (override the base with `GIT_DISCUSS_DOWNLOAD_BASE`), verify against `…tar.gz.sha256`, cache, run.

Environment variables: `GIT_DISCUSS_LIBC=musl` selects the musl build on Linux.
Everything else (`GIT_DISCUSS_LANG`, `GIT_DISCUSS_SKIP`, `NO_COLOR`, …) is passed through to the binary.

Git hooks installed by `git discuss init` embed the absolute path of the native binary, so
commits never wait for Node.
