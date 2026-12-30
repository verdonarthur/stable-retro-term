#!/usr/bin/env bash
# Install the prebuilt `dist` pinned in tools.toml on a GitHub Actions x86_64 Linux runner.
# install-action does not support cargo-dist. Update `sha256` together with `dist` in tools.toml.
set -euo pipefail

sha256=7fee44ff3ff71ed0064b32d4ec62fee6b58bd37c5887b12a86aedddc5af0c7b5
target=cargo-dist-x86_64-unknown-linux-gnu
root="$(cd "$(dirname "$0")/.." && pwd)"
version="$(sed -n 's/^dist = "\(.*\)"$/\1/p' "$root/tools.toml")"

# Download outside the checkout: the release gate refuses a dirty worktree.
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
curl -fsSL -o "$work/$target.tar.xz" \
  "https://github.com/axodotdev/cargo-dist/releases/download/v${version}/$target.tar.xz"
echo "$sha256  $work/$target.tar.xz" | sha256sum -c -

mkdir -p "$HOME/.local/bin"
tar -xJf "$work/$target.tar.xz" -C "$HOME/.local/bin" --strip-components=1 "$target/dist"
echo "$HOME/.local/bin" >> "$GITHUB_PATH"
