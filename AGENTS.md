# Agents

openmemory keeps what people tell their AI agents as short dated lines. One Rust program, one SQLite file.

Read before changing code:

- `docs/style/rust.md`: how the program is put together and written.
- `docs/operations.md`: how it is run, copied, restored and developed.

Rules:

- Code explains itself. Write no comments, except one short line where the code cannot say why.
- English everywhere: code, messages, commits, docs.
- Add nothing the product does not need: no speculative options, settings or abstractions. It keeps one kind of thing, runs no model and sends nothing out.
- The sentences that agents read (`src/agent/`) were tuned by trial with real agents. Change one only with a measurement that shows what it gains.
- Every change passes the checks in `.github/workflows/ci.yml` before it is done.
