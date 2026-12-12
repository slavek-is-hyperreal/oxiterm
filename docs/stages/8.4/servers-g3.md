# Stage 8.4, task G3: servers (D-64), the pieces F3 left open

Design notes (written before the code; the sections below are filled in as the steps land).

## Mechanisms chosen

1. **Naming an entry.** `@isolate` on an exported function of the entry module, or `[isolates] entries = ["name", ...]` in `oxi.toml` (single files have no manifest, so the attribute is the form that works everywhere). The checker validates the signature (exported, not generic, parameters are host interface values plus at most one trailing `i32`, result `void` or `i32`, may be `async`). The entry number is the position in source order; the compiler emits the `oxi.isolates` custom section (one name per line) and, per entry, a wrapper export with the entry's name.
2. **Child init without `main`.** The IR `main` wrapper runs `init.globals` and then the user's `main`: a child isolate that ran `oxi_init` would run the program's `main` again. A module with entries also exports `oxi_init_child` (same signature as `oxi_init`: runtime init, `init.globals`, no `main`); `Network` instantiates a child with it when it exists and falls back to `oxi_init` otherwise (hand-written fixtures).
3. **Entry gets its capabilities.** The entry wrapper takes one `i32` per `needs` line plus the `arg`; the runtime passes the child's capability handles and `arg` when the export has `needs + 1` parameters (`arg` only when it has one).
4. **Moving a connection.** `net.detach(conn)` removes the connection from the caller's table and puts it in the provider's pool (affine: the caller loses it) and answers a ticket. `iso.spawn_supervised(entry, arg = ticket)` starts a child; when the network admits the child, the entry's per-spawn provider factory claims the ticket and builds a `host:net` provider for that child that holds exactly that connection and no connect or listen grant. The child reads its handle with `net.adopted()`.
