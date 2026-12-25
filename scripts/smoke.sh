#!/bin/sh
# smoke.sh <image>: a new server starts, prints its first link, is healthy, is killed and is
# brought back from the copies on a second machine.
set -eu
image=$1
name=smoke-$$
trap 'docker rm -f "$name" > /dev/null 2>&1; docker volume rm "$name" "$name-new" "$name-copies" > /dev/null 2>&1 || true' EXIT

await() {
  for _ in $(seq 60); do
    if "$@" > /dev/null 2>&1; then return 0; fi
    sleep 1
  done
  docker logs "$name" >&2
  echo "smoke: gave up waiting for: $*" >&2
  exit 1
}

# The second place is a volume of its own, owned like /data.
for volume in "$name" "$name-copies"; do
  docker run --rm -v "$volume:/data" "$image" health > /dev/null 2>&1 || true
done

serve() {
  docker run -d --name "$name" -v "$name:/data" -v "$name-copies:/copies" \
    -e OPENMEMORY_COPIES=/copies/memory "$image" > /dev/null
}

healthy() { [ "$(docker inspect -f '{{.State.Health.Status}}' "$name")" = healthy ]; }
linked() { docker logs "$name" 2>&1 | grep -Eq 'http://localhost:6366/[a-z]'; }
# Something to lose: a sign-in and a line, saved as an agent does it.
python() {
  docker run --rm --network "container:$name" --user 10001:10001 -v "$name:/data" \
    python:3-alpine python -c "$1"
}
copied() {
  docker run --rm -v "$name-copies:/copies" alpine test -s /copies/memory/latest.db.gz
}

# A folder that belongs to somebody else, as on a cluster, is no reason not to start.
docker run -d --name "$name" --tmpfs /data:mode=1777 "$image" > /dev/null
await healthy
docker rm -f "$name" > /dev/null

serve
await healthy
await linked

python '
import base64, hashlib, json, sqlite3, urllib.request
token = "token-of-the-smoke-test"
digest = base64.urlsafe_b64encode(hashlib.sha256(token.encode()).digest()).decode().rstrip("=")
db = sqlite3.connect("/data/memory.db", timeout=5)
person = db.execute("INSERT INTO person (name, handle, owner) VALUES (\"Sam\", \"smoke\", 0)").lastrowid
db.execute("INSERT INTO connection (person, agent, place, token_hash, made_at) VALUES (?, \"smoke\", \"ci\", ?, \"2026-01-01T00:00:00Z\")", (person, digest))
db.commit()
line = {"subject": "Acme", "label": "fee", "text": "38 EUR"}
call = {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "remember", "arguments": {"lines": [line]}}}
request = urllib.request.Request("http://localhost:6366/mcp", json.dumps(call).encode(), {"Authorization": "Bearer " + token, "Content-Type": "application/json", "Accept": "application/json, text/event-stream"})
answer = urllib.request.urlopen(request).read().decode()
assert "Saved #1" in answer, answer
'
await copied

docker kill "$name" > /dev/null
docker rm "$name" > /dev/null
said=$(docker run --rm -v "$name-new:/data" -v "$name-copies:/copies" \
  -e OPENMEMORY_COPIES=/copies/memory "$image" restore)
echo "$said"
case $said in "Brought back 1 lines"*) ;; *) exit 1 ;; esac
echo "smoke: passed"
