#!/usr/bin/env bash
# Builds the complete offline package for Linux x86-64: package.sh <kuma-dash program> <output folder>
# Needs internet, git, npm, curl and cargo. The target machine needs none of them.
set -euo pipefail
KUMA_VERSION=2.5.13
NODE_VERSION=22.24.0
program=$(realpath "$1"); here=$(cd "$(dirname "$0")" && pwd)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$here/Cargo.toml" | head -n 1)
mkdir -p "$2"; dist=$(realpath "$2"); out=$dist/kuma-dash-$version-amd64.tar.gz
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
pkg=$work/kuma-dash; mkdir -p "$pkg"

cp "$program" "$pkg/kuma-dash"
cp -r "$here"/{install.sh,README.md,docs,templates,systemd} "$pkg/"
echo "$version" > "$pkg/VERSION"
(cd "$here" && cargo metadata --locked --format-version 1) > "$dist/cargo.json"
cargo build -q --locked --manifest-path "$here/ci/Cargo.toml"
{
  "$here/ci/target/debug/appliance-ci" notices "$dist/cargo.json"
  printf '\n\nFonts in the web page:\n\n'; cat "$here/static/fonts/LICENSE"
} > "$pkg/THIRD-PARTY-NOTICES.txt"

git -c advice.detachedHead=false clone -q --depth 1 -b "$KUMA_VERSION" https://github.com/louislam/uptime-kuma "$pkg/uptime-kuma"
cd "$pkg/uptime-kuma"
npm ci --omit dev --no-audit --no-fund --loglevel error
curl -sSfL "https://github.com/louislam/uptime-kuma/releases/download/$KUMA_VERSION/dist.tar.gz" | tar xz
rm -rf .git .github
find node_modules/oracledb/build -name '*.node' ! -name '*linux-x64*' -delete # other systems
# Node.js itself, as published on the npm registry.
cd "$work"
tar xzf "$(npm pack --silent "node-linux-x64@$NODE_VERSION")"
install -D -m 755 package/bin/node "$pkg/uptime-kuma/node/bin/node"
cp package/LICENSE "$pkg/uptime-kuma/node/"
echo "$KUMA_VERSION" > "$pkg/uptime-kuma/VERSION"

cd "$pkg"
find . -type f ! -name SHA256SUMS -print0 | sort -z | xargs -0 sha256sum > SHA256SUMS
tar --owner=0 --group=0 -czf "$out" -C "$work" kuma-dash
ls -l "$out"
