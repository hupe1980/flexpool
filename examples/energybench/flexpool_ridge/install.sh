#!/usr/bin/env bash
# Puts the flexpool binary beside forecaster.py, after checking its SHA-256. Safe to re-run.
#   bash models/flexpool_ridge/install.sh [archive.tar.gz]     (default: download the release)
set -euo pipefail

VERSION=v0.10.0
# From SHA256SUMS of the release; empty until it is out, and then nothing is installed.
SHA256_x86_64=
SHA256_aarch64=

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
