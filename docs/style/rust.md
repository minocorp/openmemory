# Rust style

rustfmt and clippy decide what they can. This file holds what they cannot: how this program is put together and written. Where it is silent, the [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/) win.

## Checks

```
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo deny check
```

- Lints stand in `Cargo.toml`. Suppress one with `#[expect(lint, reason = "...")]`, never `#[allow]`.
- The toolchain is pinned in `rust-toolchain.toml` and raised in a pull request of its own.

## Layout

- One crate. A module per domain, `src/<domain>.rs` with its parts in `src/<domain>/`, no `mod.rs`, no `utils`, `models` or `handlers`.
- One main concept per file, named after it. A file that passes 300 lines is split.
- `src/main.rs` reads the command line, sets up the process and nothing else. `src/lib.rs` declares modules and exports what `main.rs` and the tests need.
- Everything is private until another module needs it, then `pub(crate)`.

## Boundaries

- Lines leave the store only through a `View`, which knows who is asking. No handler, tool or command reads a line from the database itself.
- SQL for the memory's tables stands in `src/memory/`, SQL for signing in stands in `src/access/`, and both read `person`. Outside them only copying and restoring, and a count of the lines, reach into the database.
- What agents read and what people read are data: they stand together in `src/agent/`, `src/web/` and `src/access/pages/`, not in the store.
- Handlers extract, call one function, and turn the result into a page or an answer.

## Code

- Names are full words. A test is named after the behaviour it proves: `forgetting_takes_the_history_along`.
- Lines, saves, people and every secret have a type of their own. A secret prints as `[redacted]` and is stored as a hash.
- Illegal states cannot be written down: enums over flags, `Option` only for something that may be missing.
- Turn input into a typed value where it arrives; code behind that does not check again.
- Errors are typed with `thiserror` and lowercase, without the text of their cause. `anyhow` is for commands and startup. An error is logged or returned, never both.
- No `unwrap`, `expect` or `panic!` outside tests. Text is never cut by byte positions that did not come from the text itself.
- Database work runs in `App::run`, never on an async thread. No lock is held across an `.await`. Every request that leaves the program has a time limit.
- Nothing speculative: no option, trait or generic without a second user today.

## SQL

- Keywords in upper case, one clause a line, parameters always bound.
- `src/schema.sql` is the whole schema of a new database. A change to a released schema is a numbered step in `src/db.rs`, applied when the program opens the file.
- One write is one transaction: it is on the disk, or nothing of it happened.

## Dependencies

- Each one needs a reason in the pull request that adds it, with `default-features = false` and only the features in use.
- One crate for one job. A few lines of our own beat a crate for something small, but never for cryptography or passkeys.

## Comments

None, except one short line where the code cannot say why: a quirk of a protocol, an order that matters, a workaround. No doc comments, dividers, commented-out code or `TODO`.
