# Exchange blocks, reference counting across isolates, and state hibernation (research, in progress)

Questions from the owner (2026-12-09), for [8.4a](../roadmap/oxiscript.md#s-8-4a) and [8.4](../roadmap/oxiscript.md#s-8-4):

1. How should reference counting work for exchange blocks (shared blocks with an owner state `FREE` / `OWNED(A)` / `OWNED(B)`) and for their contents, next to per-isolate non-atomic RC and the Bacon-Rajan cycle collector? Literature and existing systems.
2. How to move a block between isolates without copying on every OxiScript engine (native, browser, wasmi interpreter), keeping results and fuel deterministic.
3. If long-lived program state lives in such blocks (a recommendation, not a requirement), can a program be snapshotted and resumed ("micro saves", fast hibernation) by writing only those blocks to disk? Prior art, pitfalls, and what the language and host would need.

The research agent's report replaces this section.
