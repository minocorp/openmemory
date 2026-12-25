# Operations

openmemory is one program, `openmemory`, with one database. The README covers a personal computer. This covers settings, a server, copies, updates and development.

## Settings

Environment variables, or `NAME=value` lines in `openmemory.env` in the data folder. A variable wins over the file.

| Name | Meaning | Default |
|---|---|---|
| `OPENMEMORY_DATA` | Data folder. Only as a variable | `~/.openmemory`; `/data` in the image |
| `OPENMEMORY_LISTEN` | Address and port | `127.0.0.1:6366`; `0.0.0.0:6366` in the image |
| `OPENMEMORY_PUBLIC_URL` | The address people and agents use: `https://...`, or `http://localhost:...` | `http://localhost:6366` |
| `OPENMEMORY_COPIES` | A second place for copies: the full path of a folder, or `s3://bucket/prefix` | none |
| `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_REGION`, `AWS_ENDPOINT_URL`, ... | How to reach the bucket. `AWS_ALLOW_HTTP=true` for an endpoint without TLS | |
| `TZ` | Time zone of the dates, like `Asia/Seoul` | the machine's; UTC in the image |

## A server

Chat apps, passkeys and other people need openmemory at an HTTPS address. It speaks plain HTTP, so something in front of it does TLS. Passkeys are bound to the domain: choose it once. Whoever runs the server can read its files, and so also what other people keep under `me`.

Put [`compose.yml`](../compose.yml) in a folder with an `openmemory.env` beside it:

```
OPENMEMORY_PUBLIC_URL=https://memory.example.com
TZ=Europe/Berlin
```

```
docker compose up -d
docker compose logs openmemory
```

The log of the first start holds the one-time link that makes you the owner. The image runs as user 10001, so a folder mounted into it has to be writable for that user. Without Docker, run `openmemory serve` under your service manager with the same settings.

With [Caddy](https://caddyserver.com/) on the same host, which gets the certificate itself:

```
memory.example.com {
	reverse_proxy 127.0.0.1:6366
}
```

With [Tailscale](https://tailscale.com/kb/1242/tailscale-serve), reachable only by your own devices, so not by claude.ai or ChatGPT:

```
tailscale serve --bg 6366
```

and `OPENMEMORY_PUBLIC_URL=https://<machine>.<tailnet>.ts.net`.

Once the public address is `https`, openmemory believes `X-Forwarded-For` from this machine and from private networks, which is where such a proxy stands, so that its limits on signing in count each client by itself.

`GET /healthz` answers `ok`, and adds a sentence when copies have been failing for two days. `openmemory health` asks it, for a machine without a shell or `curl`.

## Copies

- Every day the running program writes `copies/<date>.db` in the data folder and keeps fourteen days of them.
- With `OPENMEMORY_COPIES` the same days go there as `<date>.db.gz`, and `latest.db.gz` follows every change within half a minute. A folder is created if its parent exists. When the place cannot be reached, the log says so once and it is tried again until it works.
- A second place belongs to one memory. A new, empty installation that names it sends nothing there until you restore.
- What you erase leaves `latest` at once and the dated copies within fourteen days.

Copies are not encrypted: give them a bucket or folder that only you can read. Versioning or object lock on the bucket keeps erased lines longer than fourteen days, so leave them off, and let the bucket abort unfinished multipart uploads after a day.

TLS to the bucket is checked against the certificates of the system. For a private certificate authority on Linux, point `SSL_CERT_FILE` at a file that holds its certificate; on a Mac add it to the keychain. The server must present a certificate that is not itself an authority: a self-signed one needs `-addext basicConstraints=critical,CA:FALSE`, which `openssl req -x509` does not add.

## Restore

On a new machine, with the same `OPENMEMORY_COPIES` and `AWS_*` settings:

```
~/.local/bin/openmemory restore
docker compose run --rm openmemory restore    # on a server
```

It brings back the newest copy from the second place, or else from the data folder, checks it, and says what came back and from when. `--day 2026-12-20` brings back that day.

It does not write over a memory that has lines. Stop openmemory, move `memory.db` elsewhere together with `memory.db-wal` and `memory.db-shm`, and run it again. An empty memory is set aside as `memory-before-restore-<time>.db` and replaced, also while the program runs.

## Updating

```
docker compose pull
docker compose up -d
```

`compose.yml` follows the patch releases of one minor version; change the tag to move to the next. On a computer, run the install command again.

## Where things are

In the data folder:

| | |
|---|---|
| `memory.db` (and `-wal`, `-shm`) | everything: lines, files, people, sign-ins |
| `openmemory.env` | settings, if you wrote any |
| `copies/` | the daily copies |
| `tokens/`, `claude/` | what connects the agents of this computer: their tokens and the Claude Code plugin |
| `memory-before-restore-<time>.db` | what a restore set aside |
| `openmemory.log` | the log of the program that `openmemory setup` installed on a Mac; on Linux it is `journalctl --user -u openmemory` |

## Development

```
cargo run -- serve
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo deny check
docker build -t openmemory:dev . && scripts/smoke.sh openmemory:dev
```

`rust-toolchain.toml` pins the compiler. Tests in `tests/` call the server in their own process or start the built program on ports of its own, with an in-memory S3, and leave nothing behind.

## Release

Set `version` in `Cargo.toml`, merge, and publish a GitHub release tagged `v<version>`. The workflow refuses a tag that does not match, pushes the image for amd64 and arm64 and attaches the four programs with `SHA256SUMS`, which `install.sh` downloads. Every push to `main` publishes the image tags `main` and `sha-<commit>`.
