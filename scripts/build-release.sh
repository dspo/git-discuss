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

# Linux targets: prefer `cargo zigbuild` when available — it links against an old glibc
# baseline (2.17) so the gnu build runs on CentOS 7 / Ubuntu 18.04 / Debian 10 and later,
# and it is the only way to cross-compile aarch64/musl from macOS without extra toolchains.
build() {
  local target="$1"
  case "$target" in
    *-linux-*)
      if cargo zigbuild --help >/dev/null 2>&1; then
        if [[ "$target" == *-gnu ]]; then
          cargo zigbuild --release --target "$target" --glibc 2.17
        else
          cargo zigbuild --release --target "$target"
        fi
        return
      fi
      ;;
  esac
  cargo build --release --target "$target"
}

for target in "${targets[@]}"; do
  ext=""
  case "$target" in *-windows-*) ext=".exe";; esac
  echo "==> building $target"
  build "$target"
  staging=$(mktemp -d)
  cp "target/$target/release/git-discuss$ext" "$staging/git-discuss$ext"
  archive="dist/git-discuss-$target.tar.gz"
  tar czf "$archive" -C "$staging" "git-discuss$ext"
  rm -rf "$staging"
  base="$(basename "$archive")"
  if command -v sha256sum >/dev/null 2>&1; then sum=(sha256sum); else sum=(shasum -a 256); fi
  (cd dist && "${sum[@]}" "$base" > "$base.sha256")
  echo "    $archive  ($(du -h "$archive" | cut -f1))  v$version"
done
