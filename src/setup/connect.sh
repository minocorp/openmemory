#!/bin/sh
# Connects the agents on this machine to the memory at @ADDRESS@. Nothing is installed or left running.
# `sh -s -- --remove` takes the connections away again.
set -eu

case "$(uname -s)-$(uname -m)" in
Linux-x86_64 | Linux-amd64) target=x86_64-unknown-linux-musl ;;
Linux-aarch64 | Linux-arm64) target=aarch64-unknown-linux-musl ;;
Darwin-x86_64) target=x86_64-apple-darwin ;;
Darwin-arm64 | Darwin-aarch64) target=aarch64-apple-darwin ;;
*)
  echo "openmemory: unsupported platform $(uname -s) $(uname -m)" >&2
  exit 1
  ;;
esac

base=${OPENMEMORY_DOWNLOAD_URL:-https://github.com/minocorp/openmemory/releases/download/v@VERSION@}
asset=openmemory-$target.tar.gz
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

curl -fsSL "$base/$asset" -o "$tmp/$asset"
curl -fsSL "$base/SHA256SUMS" -o "$tmp/SHA256SUMS"
if command -v sha256sum > /dev/null 2>&1; then
  sum=$(sha256sum "$tmp/$asset")
else
  sum=$(shasum -a 256 "$tmp/$asset")
fi
if [ "$(awk -v f="$asset" '$2 == f { print $1 }' "$tmp/SHA256SUMS")" != "${sum%% *}" ]; then
  echo "openmemory: checksum mismatch for $asset" >&2
  exit 1
fi
tar -xzf "$tmp/$asset" -C "$tmp" openmemory

if [ "${1:-}" = --remove ]; then
  "$tmp/openmemory" remove
else
  # printf is part of the shell, so the code is on no command line of its own.
  printf '%s' '@CODE@' | "$tmp/openmemory" connect '@ADDRESS@'
fi
