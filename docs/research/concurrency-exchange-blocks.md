# Exchange blocks, reference counting across isolates, and state hibernation (research for 8.4a and 8.4)

Written 2026-12-09 for the owner's three questions on [8.4a](../roadmap/oxiscript.md#s-8-4a) and [8.4](../roadmap/oxiscript.md#s-8-4). English, plain language. Format follows [oxiscript-optimization-survey.md](oxiscript-optimization-survey.md).

**Evidence tags.** `[S]` the source page was opened and read for this note (the claim is what that page says; where the page did not say something, this note does not claim it); `[U]` not verified here, cited from memory or from a record only: check before quoting; `[R]` repository fact (our own docs); `[P]` our projection or proposal, derived from our own design (D-1, D-48, P-7, ir.md section 4), never a measurement. **No literature number is used as our expected gain.** Several primary sources (papers behind paywalls or PDFs) could not be read in this session; they are tagged `[U]` and listed in section 7 as "to read first".

## 0. Summary

1. **Do not reference-count exchange blocks across isolates at all in the first design.** A block with a single owner and a move-only handle needs no count: the owner is the count. This is what Singularity, Pony `iso`, Nim `Isolated[T]` and Rust `Box` through a channel all do (section 1). Shared, immutable blocks (Pony `val`, Erlang refc binaries) need an atomic count and are a later, separate type (`Frozen`), whose count is changed only on send and drop, never on field access, and is invisible to the program.
2. **A block holds plain data and handles to other blocks only; it forms a tree** (each child has exactly one owning parent). So it is not a node of the cycle collector's graph: the collector never traces into it and a block can never be part of a cycle. A block handle inside an isolate's private heap is an ordinary managed object whose destructor frees the block if the isolate still owns it.
3. **Use-after-send is a compile-time move check** (forward dataflow, as Swift's region-based isolation does [S]) plus a **runtime owner check** at handle dereference (generation-tagged handle: stale handle traps). The second is the net for compiler bugs and for the `unsafe` escape hatches; it is the thing the BAD ACTOR gate attacks.
4. **Zero-copy is real on native (shared arena, pointer handoff), partly real in the browser (transferable `ArrayBuffer`, but a Wasm linear memory cannot be transferred out of an instance, so blocks live outside linear memory), and absent by design on wasmi (host copies, semantics stay "move").** Fuel is charged from the cost table, never from the bytes actually copied, so all engines agree (D-48).
5. **The Kahn property holds if and only if reads block, channels are single-reader single-writer, and there is no emptiness test or `select`.** Then output is schedule-independent; "parallel equals sequential" becomes "every schedule gives the same output, the same per-isolate fuel and the same deadlock/no-deadlock answer", tested by running randomised schedules. `select` is the one explicit nondeterministic construct; it needs a recorded choice log to be replayable.
6. **State blocks / hibernation: feasible, small first slice.** One host capability `host:snapshot`, one block kind `StateBlock` with a schema hash and version, atomic write (temp file, fsync, rename) and a checksum; resume checks the schema and calls a user `migrate`. Host resources (files, sockets, GPU buffers) are never in a snapshot: they are re-requested through capabilities after resume. Snapshot files are untrusted input.

---

## 1. Reference counting across isolates and for transferable blocks

### 1.1 What our own design already says

* D-1: RC with compiler elision plus a Bacon-Rajan style cycle collector; "atomics across threads mitigated by per-isolate data". [R: docs/roadmap/oxiscript.md D-1] ir.md section 4 is the RC contract (non-atomic, per isolate). The optimisation survey rejects biased RC because Core Wasm has no threads (P-7). [R]
* P-7: Core Wasm, no threads proposal, no WasmGC; wasmi interpreter live, w2c2 / Wasmtime AOT native. [R]
* So the isolate heap stays non-atomic RC. Everything below is about what may cross an isolate boundary without introducing an atomic count into ordinary code.

### 1.2 Prior art, one system at a time

| System | Mechanism | What it teaches us |
|---|---|---|
| **Singularity / Sing#** (Hunt, Larus et al., Microsoft Research) | Processes are isolated; messages go through typed channels; large data lives in an *exchange heap* and ownership of a block is transferred by the send; the compiler/verifier tracks ownership statically so the sender cannot touch it afterwards. The EuroSys 2006 paper (Fahndrich et al., "Language support for fast and reliable message-based communication in Singularity OS") says message passing is the only communication between processes and that language and verification techniques enforce communication invariants, giving efficient data exchange and low-overhead software isolation [S: abstract only; exchange heap, ownership and Sing# are not named on the page I read]. Details of exchange heap and ownership tracking: [U], see the paper. https://www.microsoft.com/en-us/research/publication/language-support-for-fast-and-reliable-message-based-communication-in-singularity-os/ | The closest ancestor of our owner state `FREE/OWNED(A)/OWNED(B)`. Blocks are unique; no count. Exchange-heap blocks contain only other exchange-heap data [U]. |
| **Pony** (Clebsch et al.) | Reference capabilities: `iso` (unique, sendable by `consume`/`recover`), `val` (immutable, shareable), `tag` (identity only, sendable). Per-actor heaps; an actor GC protocol (ORCA) counts references to objects shared across actors with messages, so no stop-the-world and no locks [U: tutorial page for capabilities returned 404; the ORCA paper PDF was fetched but not readable as text]. Tutorial: https://tutorial.ponylang.io/ ; ORCA: Clebsch and Drossopoulou, "Fully concurrent garbage collection of actors on many-core machines", OOPSLA 2013 [U]; https://www.ponylang.io/media/papers/OGC.pdf | `iso` = our unique block; `val` = our later `Frozen`. ORCA shows that counting *across* actors can be done by message, without atomics on the fast path; it is much more machinery than we need if blocks are unique. |
| **Erlang refc binaries** | Binaries above 64 bytes are refc (off-heap, shared, counted); small heap binaries are copied [S: https://www.erlang.org/doc/system/binaryhandling.html says a refc binary is stored outside all process heaps, has a reference counter, and can be referenced from several processes; heap binaries are up to 64 bytes and live on the process heap; sub-binaries reference part of another binary; the page does not state the retention consequence, which follows from the reference]. | Proof that "immutable big blob + shared count" works in production. The count is touched on send/drop, not on reads. Also a known foot-gun: a small sub-binary keeps a huge blob alive. For `Frozen`, copy slices or document the retention. |
| **Rust** | `Box<T>` moved through `mpsc` channel (ownership moves, no count); `Arc<T>` for sharing with atomic count; `Send`/`Sync` marker traits; the borrow checker rejects use after move. | The reference model for "no use after send" at compile time. Rust counts nothing for a moved Box. https://doc.rust-lang.org/std/sync/mpsc/ [U] |
| **Swift** | SE-0414 region-based isolation: a *region* is a set of non-`Sendable` values reachable only through each other; sending a value transfers its whole region; a forward dataflow analysis rejects any later use of the sender's value; regions merge on aliasing, assignment, capture [S]. https://github.com/swiftlang/swift-evolution/blob/main/proposals/0414-region-based-isolation.md | The analysis we need for "no use after send" when the block handle is aliased inside the isolate: treat a block and everything reachable from it as one region, and refuse to send a handle that may alias another live handle. |
| **Koka, Lean 4, Perceus** | RC with *uniqueness*: if the count is 1 the value is reused in place (Perceus: reuse analysis; Lean: borrowing and reset/reuse). Counts are non-atomic for thread-local data; Lean marks objects reachable from tasks as "multi-threaded" and then uses atomic ops on them [U]. Reinking et al., "Perceus: garbage free reference counting with reuse", PLDI 2021 [U], https://doi.org/10.1145/3453483.3454032 ; Ullrich and de Moura, "Counting immutable beans", IFL 2019 [U], https://arxiv.org/abs/1908.05647 . | Lean's "mark as shared when it crosses a thread" is a viable variant: pay atomics only for objects that cross. We avoid even that by not letting private-heap objects cross at all. |
| **Biased reference counting** (Choi, Shull, Torrellas, PACT 2018) | Each object has an owner thread that uses fast non-atomic ops; other threads use a slower atomic path to a second counter [U: ACM page returned 403; DOI https://doi.org/10.1145/3243176.3243195]. | Needs threads to be meaningful (P-7: not in Core Wasm); and our owner-state word is the same idea made explicit and exclusive. Rejected in the survey for the same reason. |
| **Nim ORC, `Isolated[T]`** | `Isolated[T]` is a move-only wrapper: `=copy` is a compile-time error, `isolate(value)` checks at compile time that the subgraph is isolated, `unsafeIsolate` skips the check, `extract` moves the value out [S]. https://nim-lang.org/docs/isolation.html | Same shape as our `Block<T>` handle, including an explicit unsafe escape that BAD ACTOR must cover. |
| **Browser** | `postMessage(value, [buffer])` moves an `ArrayBuffer` "in a fast and efficient zero-copy operation"; the source is *detached* (byteLength becomes 0, access throws); also transferable: `MessagePort`, `ImageBitmap`, `OffscreenCanvas`, streams, `VideoFrame` and others [S]. https://developer.mozilla.org/en-US/docs/Web/API/Web_Workers_API/Transferable_objects | Detach-on-transfer is exactly our runtime owner check, implemented by the engine. `SharedArrayBuffer` needs cross-origin isolation headers [U] and is a different model (shared, not moved). |
| **Wasm threads, multi-memory** | The threads proposal is phase 4 (standardised) [S: stated on the shared-everything-threads overview page]; shared-everything-threads "under active development, frequent significant changes" [S, same page]; multi-memory status not stated there [U] (my recollection is that it is part of Wasm 3.0; check). | P-7 refuses to depend on either; wasmi lacks threads. A design must work without them and use them only as an optimisation on engines that have them. |

### 1.3 Recommendation for OxiScript

**What counts references to a block.** Nothing, in the unique case: a `Block<T>` handle is an affine (move-only) value; owning it is owning the block. The block header holds `owner: u32` (`FREE`, or isolate id), `len`, a type tag and a generation. The owner states follow the roadmap's model: `alloc` gives `OWNED(A)`; `send(ch, b)` sets `FREE` (the block is in the channel queue, nobody may access it) and invalidates A's handle; `recv` sets `OWNED(B)` (B is the receiver; the store is a release store paired with an acquire load on engines with threads, a plain store on one core); `drop` or isolate teardown frees an `OWNED(self)` block; dropping a channel frees the blocks still queued in it (`FREE`). The owner check below therefore also traps any access while the block is `FREE`. A bounded channel of capacity `k` holds at most `k` `FREE` blocks, which bounds the memory a stalled receiver can pin.

**What is in a block.** `T` is *plain data*: integers, floats, bool, enums, fixed-size structs of those, arrays of those, and `Block<U>` handles to child blocks. No `string` with shared storage, no class, no closure, no array of managed pointers. Strings are allowed as `u8[]`-like payload (copy-in). Consequence: a block is a tree; sending a block moves its whole subtree; a child handle is only valid through its parent. Cheaper rule alternative `[P]`: flat blocks only in v1 (no child handles), trees later.

**Cycle collector.** The Bacon-Rajan collector only follows managed (RC) pointers inside one isolate heap. A block is not traced; the handle object in the heap is a leaf with a destructor. A block can never be on a cycle, and a block cannot keep an isolate-heap object alive, so collection stays per-isolate and needs no cross-isolate synchronisation. Isolate teardown frees every block with `owner == self`. A block owned by a dead isolate and never sent is freed by the same rule; a block in a channel queue when the channel is dropped is freed by the channel's destructor.

**Frozen blocks (later).** `Frozen<T>` is an immutable block with an atomic count in its header, changed only on send of a clone handle and on drop; field reads never touch it. The count never affects program-visible values, so fuel and results are unaffected. On engines with no atomics (wasmi, one core), the host does the plain increment. Pony `val` and Erlang refc binaries are the precedents [U for details].

**"No use after send", compile time.** Treat `send(ch, b)` as a consume. Forward dataflow on the IR (as in SE-0414 [S]): after the consume the variable is dead; a loop that sends in its body must re-bind; a handle stored in a field or captured by a closure is a second alias, so sending is refused unless the compiler can prove uniqueness (like Rust: a moved-out struct field is rejected unless the struct is consumed). New diagnostic codes (append-only, in codes.txt): use-after-send, send of an aliased handle, send inside a loop without rebinding.

**Runtime owner check.** Every block access goes through `(handle, generation)`; the check is `header.owner == current_isolate && header.gen == handle.gen`, otherwise trap `OXS-R...` (a trap, never a silent read). `[P]` cost: one load and two compares per access; in loops it can be hoisted per block (the owner cannot change while the isolate runs, because only this isolate can send it), so one check per block per loop. This is also why the check is cheap to keep in release builds.

**Fuel determinism (D-48).** Cost table entries `[P]`: `block.alloc(n)`: `c_a + n / 4096 * c_p` units (the term is there so one huge block is not free, and is computed from the declared length, not from time or from the engine); `send`: constant `c_s` (never proportional to bytes actually copied; a copying engine pays real time, not fuel); `recv`: constant; blocked time costs nothing. Per-isolate counters: each isolate's fuel depends only on its own instruction stream, which under the Kahn rules (section 3) depends only on its input streams, so it is schedule-independent.

**Cost estimates `[P]`.** Native: send = one store plus a queue push, tens of nanoseconds, independent of size. Frozen clone = one atomic increment. wasmi: send = host memcpy of `len` bytes, at memory-bandwidth speed (order of GB/s); a 1 MiB block costs on the order of 0.1-0.5 ms of host time and zero fuel. These are order-of-magnitude projections to be measured in 8.Perf style, not results.

### 1.4 Rejected options

* Atomic RC on every object (cost on every `retain`; survey already measures RC traffic as the dominant cost): no.
* ORCA-style cross-isolate GC protocol: solves a problem unique blocks do not have.
* Copying GC or shared heap between isolates: breaks per-isolate fuel and the cycle collector's locality.

---

## 2. Zero-copy moves per engine

| Engine | How a block lives | Move | ABI change |
|---|---|---|---|
| **Native, w2c2 C / Wasmtime AOT** `[P]` | Block memory is host-allocated (arena, outside the instance's linear memory), accessed by new IR intrinsics `block.load/store(handle, off)` lowering to `base[off]` after the owner check. | Pointer stays; `owner` word changes; sender's slot invalidated. True zero-copy. | New host-side block table; intrinsics; owner check helper. Isolates are threads, so the owner store is a release store and the receiver's load is an acquire (the happens-before edge that makes the data visible). |
| **Browser** `[P]` (design; the `ArrayBuffer` facts are [S] above) | A Wasm linear memory is a `WebAssembly.Memory` whose buffer cannot be detached and handed to another worker for one sub-range [U]. So a block cannot be a slice of linear memory and be moved. Option A: block = separate `ArrayBuffer` owned by the host, transferred with `postMessage(..., [buffer])` (zero-copy, source detached [S]); the program touches it through host import calls or copies a window into its own memory (a memcpy, cheap relative to a JS boundary). Option B: a `SharedArrayBuffer` arena (needs cross-origin isolation [U]; only worth it for big compute). | Transfer of the `ArrayBuffer`. A block that is only ever passed through and consumed by the host (image decode, `host:gpu` upload, file write) never enters Wasm memory: that is the genuine zero-copy case. | Block access by import (`oxi_block_read/write`) or window-copy intrinsic; a "block host-resident" flag so `host:` capabilities accept blocks directly. |
| **wasmi (one core, interpreter)** `[P]` | Isolates are separate instances in one `Store`, run by a cooperative scheduler on one thread. Because there is no concurrency, blocks can be plain host `Vec<u8>` and a send moves the `Vec` pointer: zero-copy on the host side as well. The cost is the access path: a program reads a block either by an import call per access (slow in an interpreter) or by copying a window into its own linear memory. | Host moves the `Vec`; no copy unless the program asks for a window. The "host may copy" escape in the roadmap is only needed if the block must live inside the receiver's linear memory. | Same intrinsics as native, lowered to imports on Core Wasm. Multi-memory (a shared exchange memory imported by all instances, valid because everything runs on one thread) would give direct loads: wasmi supports multi-memory since 0.37.0 and does not support threads [S: https://github.com/wasmi-labs/wasmi, proposal table]. Whether Core Wasm backends other than wasmi (w2c2) support it is [U]; P-7 does not require it, so it stays an optimisation. |

Design point `[P]`: **define the block ABI as intrinsics plus handle, never as linear-memory addresses**; each engine lowers them its own way. Then "semantics = move" holds everywhere and engines differ only in time. A differential test (same program, native vs wasmi vs browser worker) checks results, per-isolate fuel and trap behaviour, as D-48 already demands.

Recommended copy rule `[P]`: a message value is either (a) small plain data, copied (like Erlang small binaries [U]), or (b) a `Block`, moved. The compiler picks no representation silently: the user type says which.

---

## 3. Kahn process networks, CSP/occam, determinism, and the "parallel equals sequential" gate

### 3.1 The theorem and its conditions

* Kahn 1974, "The semantics of a simple language for parallel programming", IFIP Congress [U: original not read; bibliographic record via https://dblp.org/search?q=Kahn%20semantics%20simple%20language%20parallel%20programming]: a network of deterministic sequential processes communicating over unbounded FIFO channels is *determinate*: the history of tokens on every channel is independent of the execution order. Conditions as stated on the Wikipedia article: each channel has one reader and one writer; writes never block; reads block until a token arrives; a process may **not test a channel for emptiness**; processes are monotonic (more input can only give more output) [S]. https://en.wikipedia.org/wiki/Kahn_process_networks . The continuity/least-fixed-point formulation is Kahn's proof technique [U; not on the page I read].
* Token counts on a channel depend on the schedule; bounding them is undecidable in general [S, same page]. **Parks 1995** (thesis, "Bounded scheduling of process networks", UC Berkeley technical report UCB/ERL M95/105, https://www2.eecs.berkeley.edu/Pubs/TechRpts/1995/ERL-95-105.pdf [U]) gives the run-time algorithm: start with small capacities, make writes block when full, and when all processes are blocked and at least one is blocked on a write ("artificial deadlock") enlarge the smallest full channel; a true deadlock (all blocked on reads) stays a deadlock [S for the existence of artificial deadlock and run-time detection; the algorithm detail is [U]].

### 3.2 What breaks determinism

* **`select` / occam `ALT` / "whichever is first"**: the choice depends on timing, so it observes the schedule. This is the explicit nondeterminism the owner wants available but marked, like `+%`. Occam's `ALT` is the standard construct [U]; see Welch and Barnes, https://www.cs.kent.ac.uk/projects/ofa/kroc/ and the occam 2.1 reference manual. A *prioritised* `PRI ALT` is deterministic only with respect to which channels are ready at that instant, which is still timing [U].
* Emptiness tests, `try_recv`, timeouts and wall-clock reads: same effect. `host:` calls that return external data are nondeterministic inputs; in a deterministic network they are modelled as a source process whose output stream is the input.
* Shared mutable state outside channels (we have none across isolates by design).
* Float reductions with a schedule-dependent tree. Rayon's `reduce` docs say the order of reduction is unspecified, so the operator must be associative or results are non-deterministic, and `sum` docs say results are not fully deterministic when `+` is not truly associative, as for floating point [S: https://docs.rs/rayon/latest/rayon/iter/trait.ParallelIterator.html]. In our world: no work-stealing reductions in the language semantics; if `@parallel` loops are offered (8.4), reductions must use a fixed tree shape defined by the length, not by the thread count.
* With **bounded** channels and blocking writes the network is still determinate, and whether it deadlocks does not depend on the schedule (known result for bounded KPNs; Geilen and Basten, "Requirements on the execution of Kahn process networks", ESOP 2003, https://doi.org/10.1007/3-540-36575-3_22) [U]; but the *capacity is then part of the program's meaning* (a smaller capacity can deadlock a program that works with a larger one). So channel capacity must be declared, not tuned by the runtime, unless the runtime only grows capacities under Parks's rule and reports it.

### 3.3 Existing deterministic-parallel languages `[U unless noted]`

* **occam / occam-pi** (Welch, Barnes; Inmos transputer lineage; https://www.cs.kent.ac.uk/projects/ofa/kroc/): CSP channels, compile-time usage rules forbid two parallel branches from both writing a variable (race freedom by construction); `ALT` is the nondeterminism.
* **StreamIt** (Thies, Karczmarek, Amarasinghe, CC 2002, https://doi.org/10.1007/3-540-45937-5_14): static data rates, schedule computed at compile time; deterministic by synchronous-dataflow construction.
* **Deterministic Parallel Java** (Bocchino et al., OOPSLA 2009, https://doi.org/10.1145/1640089.1640097): region and effect annotations, checked so parallel tasks do not interfere; determinism guaranteed by the type system ("deterministic by default").
* **Rayon**: data-race freedom by Rust's types; result determinism only up to the operation's algebra, as above.
* **Pony**: no data races, but message arrival order between different senders is not fixed, so it is not deterministic in the Kahn sense (only causal ordering) [U]; see the Pony tutorial https://tutorial.ponylang.io/ .

### 3.4 What this means for the gate "parallel results identical to sequential"

`[P]` Define the gate precisely:

1. A network is **Kahn-clean** if it uses only blocking `recv`, single-reader single-writer channels, no emptiness test, no `select`, no clock, and capacities are declared. The compiler can check this syntactically (channel endpoints are affine values, so single-reader/single-writer is the same move check as blocks).
2. For a Kahn-clean network: the multiset of per-channel token histories, the output, each isolate's fuel, and the deadlock/no-deadlock outcome are identical under **every** schedule. Test: run the corpus under sequential scheduling, under N-thread scheduling, and under seeded random schedulers (random choice among runnable isolates, random preemption points at turn boundaries), compare all four quantities. A random-schedule test is the strong form; "1 thread vs 8 threads" alone can pass by luck.
3. A network with `select` is not expected to match; it must be able to **record** its choices and **replay** them (a choice log), and the gate for such programs is "replay reproduces the run exactly", plus "result equals sequential when the log is the sequential schedule's". This keeps nondeterminism observable and testable.
4. Fuel: blocked time is free; a send into a full channel that blocks is charged once, not per retry (retries are scheduler artefacts, not program steps).

---

## 4. State blocks and fast hibernation (a recommendation, not a requirement)

### 4.1 Prior art

| System | Idea | Lesson |
|---|---|---|
| **KeyKOS, EROS** (Hardy 1985; Shapiro et al., SOSP 1999, https://doi.org/10.1145/319151.319163) [U] | Orthogonal persistence: the whole system state is checkpointed periodically to disk by the kernel; capabilities persist with it. | Whole-state checkpoints work, and persistent capabilities need a stable naming scheme; but everything is in the image, including things that should not be. |
| **Grasshopper, PJama** (Dearle et al., Grasshopper OS; Atkinson and Jordan on PJama, https://www.dcs.gla.ac.uk/~malcolm/pjama.html) [U] | Persistent operating system / persistent Java. | PJama's lessons: class evolution (schema change) and unpersistable native resources are the hard part, not the writing. |
| **Smalltalk / Lisp images** (Goldberg and Robson, Smalltalk-80; SBCL `save-lisp-and-die`, https://www.sbcl.org/manual/#Saving-a-Core-Image) [U] | Save the heap as an image; restart continues. | Fast and simple; images are fragile across VM versions and can carry stale or malicious state. Handles to the outside world (files, windows) must be re-established at startup (Smalltalk "startUp" hooks). |
| **CRIU** | Freezes a running Linux process or container and checkpoints its state to disk; restores later; it "cannot (yet) save and restore every single bit of tasks' state" [S]. https://criu.org/Main_Page . External resources such as sockets and GPU/RDMA need special support [U beyond the event list]. | Process-level snapshots are heavy and OS-specific; we want language-level state. |
| **Unikernel / VM snapshots** (Firecracker, https://github.com/firecracker-microvm/firecracker/blob/main/docs/snapshotting/snapshot-support.md ; QEMU savevm) [U] | Memory plus device state saved; restore is fast with memory mapping. | Fast because they map memory pages lazily; same lesson as "map the blocks back". |
| **Wasm: Wizer** | Runs a module's initialiser, then writes global values and non-zero memory into a new module, so startup is skipped. The initialiser cannot call imports (or traps), the module cannot import globals/tables/memories, reference types are unsupported; development has moved into the Wasmtime repository [S]. https://github.com/bytecodealliance/wizer . Wasmtime's own snapshotting/"instance snapshot" work and the Wasm component-model snapshot discussions are tracked in https://github.com/bytecodealliance/wasmtime/issues (search "snapshot") [U: no specific proposal confirmed] | The cleanest precedent for "snapshot linear memory + globals": it works exactly because it forbids host state. Our `StateBlock` has the same restriction by construction. |
| **Game save systems** (practice, no single source; e.g. GDC talks) [U] | Explicit save structs with a version number, written atomically, with a migration chain. | The practical pattern: separate the *save data* (plain, versioned) from the runtime state (rebuilt on load). This is what `StateBlock` formalises. |

### 4.2 Pitfalls and how the design answers them

* **Versioning / schema evolution.** Header: magic, format version, *schema hash* (hash of the type structure of `T`), program id, user version `u32`. On mismatch the runtime calls `migrate(oldVersion, bytes) -> Result<StateBlock<T>, E>` supplied by the program; with no migrate, refuse (never reinterpret).
* **Pointers.** `StateBlock` contains no pointers: offsets and indices only (the "plain data, handles to child blocks only" rule of 1.3; child handles are serialised as indices into the snapshot). Position-independent, so it can be mapped at any address (`mmap`-style resume on native).
* **Host resource handles** (files, sockets, GPU buffers, timers). Never stored. The program stores a *description* (a path, a URL, a texture id name) and re-opens through its capabilities in a `resume` hook. A handle value found in a block is rejected at compile time (handles are not plain data).
* **Capability re-granting.** Resume does not restore authority. The program starts as a fresh `main(log, state, ...)` with the capabilities the host grants *now* (policy may have changed); `needs` in oxi.toml still applies. The snapshot records which capabilities were used, only as information for a mismatch warning.
* **Security of snapshot files.** Treat as untrusted input: length and bounds validation against the schema, enums range-checked, no code and no pointers in the file, so a hostile file can only produce wrong *data*, which the program's own validation must handle (a `validate` hook). Optional MAC or signature by the host key to detect tampering/rollback; encryption is the host's concern.  Rollback (an old file replacing a new one) is a policy question, listed in section 6.
* **Determinism.** Snapshot only at a quiescent point (between turns/pumps, all isolates blocked or idle), so it cuts the schedule at a defined state. Do not snapshot fuel counters as program state: a resumed run gets a fresh budget. A Kahn-clean network resumed from a snapshot yields the same continuation output as the uninterrupted run, which is a testable gate (save at step k, resume, compare with the uninterrupted run).
* **Atomicity and crash safety.** Write to a temporary file, fsync, rename over the old one, fsync the directory; keep the previous file as fallback; per-block CRC. Partial writes then never produce a half state.
* **Cost.** A "micro save" is O(size of state blocks), not O(heap). Blocks that were not mutated since the last save can be skipped with a dirty flag per block `[P]`.

### 4.3 What the language, std and host ABI need

* Language: `StateBlock<T>` type (a `Block<T>` with the extra restriction that `T` is relocatable plain data and has a stable schema); `T` gets an automatically derived `schemaHash`. No new syntax in the first slice.
* std: `std/state` with `save(name, block)`, `load<T>(name, migrate)`, and `Snapshot` header accessors.
* Host: capability `host:snapshot@1` (IDL in `oxiscript-abi/idl/`): `write(name, bytes) -> Result<(), i32>`, `read(name) -> Result<Block, i32>`, `list()`, `delete(name)`; the host chooses the directory, quota, retention and policy; the program never sees paths. Browser: IndexedDB or OPFS [U]; native: file; micro: flash partition.
* Engines: plain data blocks are already contiguous bytes, so native resume can `mmap` and wasmi/browser copy into a host buffer.

### 4.4 Minimal first slice `[P]`

1. Only flat `StateBlock<T>` (no child handles), `T` = fixed-size plain struct or array of them.
2. Capability `host:snapshot` with `write`/`read` of one named slot; native file backend and an in-memory backend for tests.
3. Header with magic, version, schema hash, CRC; atomic write; `migrate` callback optional.
4. Gate: (a) save/resume round trip on three example programs (game save, editor document, session table); (b) a fuzzed corrupted-file corpus never crashes or reads out of bounds; (c) save at step k and resume equals uninterrupted run; (d) a handle in a `T` is a compile error.
5. Explicitly out of the slice: multi-isolate snapshots, child handles, `Frozen`, incremental/dirty saves, browser backend.

---

## 5. Recommended direction

1. Ship `Block<T>` as unique, move-only, owner-checked, plain-data (flat first, tree later); no cross-isolate reference counting; the cycle collector ignores blocks.
2. Define the block ABI as intrinsics plus handle (not addresses) so native is zero-copy, the browser transfers host-side buffers, and wasmi moves host buffers with copy-in/out of windows; fuel from the cost table only.
3. Make Kahn-cleanness a compiler-checked property of a network (affine single-reader/single-writer endpoints, blocking `recv`, declared capacities); `select` and clocks are explicit and loggable; gate with randomised schedules.
4. `StateBlock` as a restriction of `Block`, `host:snapshot`, atomic write, schema hash, user `migrate`; hibernation falls out for programs that follow it.

## 6. Open questions for the owner

1. First version: flat blocks only, or trees with child handles from the start?
2. Do we want `Frozen<T>` (shared immutable, atomic count) in 8.4, or only after measuring real use (broadcast of read-only assets)?
3. Channel capacity: declared by the programmer (part of program meaning) or grown by the runtime under Parks's rule with a report?
4. `select`: replayable choice log required whenever it is used, or only in a debug profile?
5. Browser: is cross-origin isolation (needed for `SharedArrayBuffer`) acceptable for the OxiUI pages, or do we stay on transferable buffers?
6. Snapshot rollback and tampering: MAC by a host key by default, or only on request?
7. Should the compiler refuse programs whose long-lived state is not in `StateBlock` from running under a "hibernation" profile, or only warn?

## 7. Sources, and what to read first

Opened and read for this note `[S]`: MDN transferable objects; Wizer README; Wikipedia Kahn process networks; Swift SE-0414; Nim `isolation`; CRIU front page; Microsoft Research abstract of the Singularity EuroSys 2006 paper; shared-everything-threads overview. Not read `[U]`, to read before quoting: Fahndrich et al. EuroSys 2006 full paper; Hunt and Larus, "Singularity: rethinking the software stack" (OSR 2007); Clebsch and Drossopoulou OOPSLA 2013 (ORCA); Choi et al. PACT 2018; Reinking et al. PLDI 2021 (Perceus); Kahn 1974; Parks 1995 thesis; Bocchino et al. OOPSLA 2009 (DPJ); Thies et al. CC 2002 (StreamIt); Shapiro et al. on EROS; Erlang binary handling page; Wasm 3.0 multi-memory status; wasmi multi-memory support.
