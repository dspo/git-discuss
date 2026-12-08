#!/usr/bin/env bash
# Build release tarballs for every supported target into dist/:
#   dist/git-discuss-<triple>.tar.gz        (contains a single `git-discuss[.exe]`)
#   dist/git-discuss-<triple>.tar.gz.sha256
#
# Usage: scripts/build-release.sh [triple ...]   (defaults to the host target)
# Cross targets need the matching rustup toolchain (`rustup target add <triple>`).
set -euo pipefail

cd "$(dirname "$0")/.."
version=$(grep -m1 '^version' Cargo.toml | sed -E 's/.*"([^"]+)".*/\1/')
mkdir -p dist

targets=("$@")
if [ ${#targets[@]} -eq 0 ]; then
  targets=("$(rustc -vV | sed -n 's/^host: //p')")
fi

for target in "${targets[@]}"; do
  ext=""
  case "$target" in *-windows-*) ext=".exe";; esac
  echo "==> building $target"
  cargo build --release --target "$target"
  staging=$(mktemp -d)
  cp "target/$target/release/git-discuss$ext" "$staging/git-discuss$ext"
  archive="dist/git-discuss-$target.tar.gz"
  tar czf "$archive" -C "$staging" "git-discuss$ext"
  rm -rf "$staging"
  (cd dist && shasum -a 256 "$(basename "$archive")" > "$(basename "$archive").sha256")
  echo "    $archive  ($(du -h "$archive" | cut -f1))  v$version"
done
