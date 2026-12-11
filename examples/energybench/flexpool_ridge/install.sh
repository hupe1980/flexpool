#!/usr/bin/env bash
# Puts the flexpool binary beside forecaster.py, after checking its SHA-256. Safe to re-run.
#   bash models/flexpool_ridge/install.sh [archive.tar.gz]     (default: download the release)
set -euo pipefail

VERSION=v0.10.0
# From the release's SHA256SUMS. Without a pin nothing is installed.
SHA256_x86_64=11457a8ea851b963c3af5fb25a19b45d62bffbd5b7814f4dd593a49ade90c9b4
SHA256_aarch64=8bc6db17208d7ca445af7180c3705e554e5685acab2a53120c68d1150498f62d

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
arch=$(uname -m)
case "$arch" in
  x86_64) sha=$SHA256_x86_64 ;;
  aarch64) sha=$SHA256_aarch64 ;;
  *) echo "no flexpool binary for $arch" >&2; exit 1 ;;
esac
[ -n "$sha" ] || { echo "no SHA-256 is pinned for flexpool $VERSION on $arch: refusing to install" >&2; exit 1; }

name="flexpool-$VERSION-$arch-unknown-linux-gnu"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
if [ $# -gt 0 ]; then
  cp -- "$1" "$tmp/a.tar.gz"
else
  curl -fsSL --proto '=https' -o "$tmp/a.tar.gz" \
    "https://github.com/hupe1980/flexpool/releases/download/$VERSION/$name.tar.gz"
fi
echo "$sha  $tmp/a.tar.gz" | sha256sum -c --quiet - >&2 || { echo "the archive is not the pinned one: refusing to install" >&2; exit 1; }
tar -xzf "$tmp/a.tar.gz" -C "$tmp" "$name/flexpool"
mkdir -p "$here/bin"
install -m 0755 "$tmp/$name/flexpool" "$here/bin/flexpool"
"$here/bin/flexpool" version
