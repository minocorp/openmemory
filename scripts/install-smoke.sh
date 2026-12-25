#!/bin/sh
# install-smoke.sh <program>: on a fresh machine of CI, the installer brings the service and the
# agents up, the service survives a kill and an update, and `remove` leaves only the memory.
set -eu
[ -n "${CI:-}" ] || { echo "this changes the machine it runs on: only for CI" >&2; exit 1; }
program=$1
folder=$(mktemp -d)
port=8099
export OPENMEMORY_DOWNLOAD_URL="http://127.0.0.1:$port"

case "$(uname -s)-$(uname -m)" in
Darwin-arm64) target=aarch64-apple-darwin ;;
Darwin-*) target=x86_64-apple-darwin ;;
*-aarch64) target=aarch64-unknown-linux-musl ;;
*) target=x86_64-unknown-linux-musl ;;
esac
tar -czf "$folder/openmemory-$target.tar.gz" -C "$(dirname "$program")" openmemory
(cd "$folder" && shasum -a 256 openmemory-*.tar.gz > SHA256SUMS)
python3 -m http.server "$port" --directory "$folder" > /dev/null 2>&1 &
trap 'kill $!' EXIT
curl -sf --retry 20 --retry-connrefused --retry-delay 1 "$OPENMEMORY_DOWNLOAD_URL/SHA256SUMS" > /dev/null

fail() {
  echo "install-smoke: $1" >&2
  cat ~/.openmemory/openmemory.log >&2 2> /dev/null || journalctl --user -u openmemory >&2 || true
  exit 1
}
healthy() { [ "$(curl -sm2 http://localhost:6366/healthz)" = ok ]; }
await_healthy() {
  for _ in $(seq 30); do
    if healthy; then return 0; fi
    sleep 1
  done
  fail "the service does not answer"
}
knows() { grep -q openmemory "$1" || fail "$1 does not name openmemory"; }

mkdir -p ~/.codex ~/.cursor
printf '# mine\nmodel = "gpt"\n' > ~/.codex/config.toml

said=$(sh install.sh)
echo "$said"
case $said in *"Codex"*) ;; *) fail "Codex was not connected" ;; esac
healthy || fail "the service does not answer after setup"
knows ~/.codex/config.toml
knows ~/.codex/hooks.json
knows ~/.cursor/mcp.json
[ "$(find ~/.openmemory \( -perm -040 -o -perm -004 \) | wc -l)" -eq 0 ] || fail "others can read the memory"

kill -9 "$(pgrep -f 'openmemory serve')"
sleep 1
await_healthy

said=$(sh install.sh)
echo "$said"
await_healthy
case $said in *"/hooks"*) fail "asks to trust hooks that did not change" ;; esac

~/.local/bin/openmemory remove
if healthy; then fail "the service still answers"; fi
if grep -qs openmemory ~/.codex/config.toml ~/.codex/hooks.json ~/.cursor/mcp.json; then fail "an agent still names openmemory"; fi
grep -q '# mine' ~/.codex/config.toml || fail "somebody's own settings are gone"
[ -s ~/.openmemory/memory.db ] || fail "the memory is gone"
echo "install-smoke: passed"
