# OxiScript ABI

Status: contract of slice 8.C (2026-11-25), ABI version **1.0**. Rust constants and parsers: `oxiscript/oxiscript-abi` (`layout.rs`, `exports.rs`, `idl.rs`, `manifest.rs`, `trap.rs`, `codes.rs`, `registry/codes.txt`, `idl/*.idl`). This document is the human spec; where the two disagree the Rust constants win and this file is a bug.

Scope: how OxiScript values sit in Wasm linear memory, what a conforming `.wasm` module exports and imports, how a host declares capabilities (IDL), and how diagnostics are identified. By default (target `device`, section 3.6) everything is **Core WebAssembly** (MVP + multi-value + bulk-memory + sign-extension + exported mutable globals, needed for `oxi_trap_kind`; non-trapping float-to-int `trunc_sat` is **not** allowed, so codegen must emit trapping or explicit-saturating sequences): no GC, threads, exception-handling or reference-types proposals. Additional opt-in target features (`web`, `server`) are specified in section 3.6. The host enforces exactly this set (plus whatever the *targets* `web` and `server` add, section 3.6, when it is configured for them) and also refuses a start section, imported memories/tables/globals/tags (`OXS-E0405`), a second memory, memory64, table64 and shared memories (8.R, `OXS-E0408`).

One module = compiler output **statically linked** with the runtime-support code (slice 8.M). "Runtime exports" below are functions of that one module.

---

## 1. Memory

* wasm32, one linear memory exported as `memory`, little endian. Initial size = static data + stack + a minimum heap; no maximum declared (the host/engine limits growth; growth failure is `out_of_memory`).
* Address `0` is null. Bytes `[0, 1024)` are never allocated or mapped. Static data (string constants, type descriptors, immortal objects) follows, then the (reserved) shadow stack region, then the heap. All allocations are 8-aligned.
* The runtime also owns a **scratch region** (>= 4096 bytes, 8-aligned, never moves) exported as `oxi_scratch_ptr`/`oxi_scratch_cap`: the one region the host may write without having been handed an address, and only while the guest is not running (before it calls a guest entry point, 5.4). Apart from the scratch region the host writes into guest memory **only** into out-buffers the guest explicitly passed it for that call (5.2); any other write is a host bug and the sandbox must not allow it.

## 2. Object layout

Every managed object is `[header: 8 bytes][payload]`. **An object pointer points at the payload**; the header is at `ptr - 8`. Total object size is a multiple of 8.

```
ptr-8  u32 rc      reference count (non-atomic; one instance = one thread)
ptr-4  u32 meta    bits 0..23 type id | bits 24..26 colour | bit 27 buffered | bits 28..31 reserved (0)
ptr+0  payload
```

* **rc**: values `>= 0x8000_0000` are *sticky*: `retain`/`release` leave them alone and the object is never freed. Static objects (string constants) are created sticky; a count that would overflow becomes sticky (a deterministic leak, never a wraparound). Null (`0`) is accepted by `retain`/`release` and ignored.
* **colour** (cycle collector, Bacon-Rajan): 0 black, 1 gray, 2 white, 3 purple (candidate root), 4 green (cannot be part of a cycle: never buffered or traced). `buffered` marks membership in the candidate-roots buffer. New objects get the colour from their type descriptor (`green` if the type is `acyclic`, else `black`).
* **type id**: 24 bits. `0` invalid, `1` string, `2..15` reserved for built-ins, user types from `16`. The id indexes the **type descriptor table**.

### 2.1 Type descriptors

The exported immutable globals `oxi_typedesc_base` (address) and `oxi_typedesc_count` locate a table of 16-byte entries indexed by type id (entry 0 is zero):

```
word0  size_or_elem   record / closure / union variant: payload size (rounded to 8)
                      array: element size in bytes; string: 0
word1  kind (bits 0..7) | flags (8..15) | ptr_count (16..31)
word2  ptr_map_addr   address of ptr_count u32 offsets; 0 when none
word3  reserved (0)
```
Kinds: 1 struct, 2 union variant, 3 closure, 4 string, 5 array. Flag bit 0: `acyclic`. The **pointer map** lists the payload offsets of managed-reference slots; for arrays it lists the slots *inside one element* (so arrays of inline records, and later device buffers and SIMD element types, need no new mechanism). The runtime uses the descriptor to release children, trace for cycles, size allocations and `oxi_clone`.

### 2.2 Value representation

| Language type | Representation |
|---|---|
| `bool`, `i8..i32`, `u8..u32` | Wasm `i32`, always canonical (sign/zero-extended); in memory 1/2/4 bytes |
| `i64`, `u64` | `i64`; 8 bytes |
| `f32`, `f64` | `f32`, `f64`; 4/8 bytes; NaN rules in `ir.md` section 6 |
| `enum` (C-like) | its integer representation type |
| `string`, arrays, structs, classes, unions, closures | `i32` object pointer (managed); `T \| null` of these: same, null = 0 |
| `T \| null` for scalar `T` | boxed: a generated one-field struct (null = 0); a later scalar-replacement pass may unbox |
| `Result<T,E>` | union, tag 0 `ok`, tag 1 `err` |

### 2.3 Payloads

Field layout is **declaration order, natural alignment** (`layout::layout_fields(prefix, fields)`): offsets start at `prefix` and each field is aligned to its own size (1/2/4/8; managed refs 4), the payload size is rounded up to 8. This one function is used by the compiler and the runtime tests.

* **Struct / class**: prefix 0, fields in order.
* **String** (immutable): `u32 byte_len`, `u32 reserved (0)`, then the UTF-8 bytes, then one `0` byte not counted in `byte_len` (valid UTF-8 by construction; validated at the host boundary). Data pointer for `(ptr, len)` flattening: `ptr + 8`.
* **Array**: `u32 len`, `u32 cap`, `u32 data` (payload 12 bytes). `data` points to a separate header-less 8-aligned block of `cap * elem_size` bytes from `oxi_alloc_bytes`, owned by the array. Elements are stored back to back at natural size (scalars, 4-byte references, or reserved inline records). `len <= 2^31 - 1`; indexes are `i32` and bounds-checked.
* **Closure**: `u32 table_index` (index into the module's function table), `u32 reserved`, captures from offset 8 (record layout with prefix 8). The function at `table_index` takes the closure object itself as its first parameter (the environment) followed by the declared parameters. A plain function used as a value is a closure with no captures.
* **Union variant**: `u32 tag` at offset 0 (the variant's declaration index; **the TypeScript-style discriminant field `kind` is not stored**, it is derived from the tag: reading `s.kind` yields the literal belonging to the tag, see `grammar.md` 2.5), fields from offset 4 (record layout, prefix 4; an `f64` field lands at offset 8). The **header type id names the variant** (each variant has its own descriptor), so freeing and tracing need no tag dispatch; the static type of a union value is the union.

## 3. Module conventions

### 3.1 Exports (fixed table: `exports::EXPORTS`)

Compiler-provided:
* `memory`
* `oxi_abi_version` (global i32): `major << 16 | minor`. A host accepts the same major and a module minor `<=` its own.
* `oxi_trap_kind` (mutable global i32): code of the last trap, 0 if none (see 3.4).
* `oxi_typedesc_base`, `oxi_typedesc_count` (globals i32).
* `oxi_init(cap_0, ..., cap_n-1)`: exactly once per instance. Calls `oxi_rt_init(oxi_typedesc_base, oxi_typedesc_count, heap_base)` first (passing the 8-aligned end of static data so the runtime's allocator starts after all static data), then runs module initialisers (module-level `let`), then calls the exported source function `main`, passing the same capability handles as its arguments in the same order (the language defines `main`'s parameters as exactly the capability types, one `needs` line each; see `grammar.md` 2.1). A module without `main` has no `needs` and `oxi_init` takes no parameters. No results.
* `oxi_deinit()`: drops module-level state so leak checks can assert `oxi_live_objects() == 0`.
* `oxi_tick(now_ms: i64) -> i64`: run due timers/animation callbacks; returns the next deadline in milliseconds or `-1` (matches OxiUI's `next_deadline` step API). The host owns the clock (no ambient time).
* `cb:<module>@<version>.<Interface>.<Callback>(closure, flattened params...) -> flattened result`: one trampoline per IDL `callback` the module can receive (5.4).
* User `@host export function`s of the entry module (plain `export` is module visibility only and exports nothing to the host) under their own names (or `@export_name`), with ABI-flattened signatures per 5.1. Names starting with `oxi_`, `__oxi_` or `cb:`, the name `memory` and the linker's layout symbols `__heap_base` / `__data_end` are reserved (the IR verifier rejects them outside the trusted runtime module), and exported names must be unique. **The host-to-guest data rule applies to user exports too:** an exported function receives `str`/`bytes` parameters through the same scratch delivery, so it has at most one `str`/`bytes` parameter of at most `HOST_PAYLOAD_MAX` bytes; the checker (8.T) rejects `@host` functions violating it.

Runtime-provided (names and signatures are `exports::EXPORTS`; semantics in its `doc` fields): `oxi_rt_init(typedesc_base, typedesc_count, heap_base)`, `oxi_alloc(type_id)`, `oxi_alloc_bytes(size)`, `oxi_free_bytes(ptr, size)`, `oxi_retain`, `oxi_release`, `oxi_clone`, `oxi_is_unique`, `oxi_collect_cycles`, `oxi_live_bytes`, `oxi_live_objects`, `oxi_str_new/concat/eq/cmp/slice/from_i64/from_f64`, `oxi_array_new`, `oxi_array_grow`, `oxi_trap`, `oxi_scratch_ptr`, `oxi_scratch_cap`.
* **`oxi_rt_init`**: validates and installs the type descriptor table and sets the allocator's starting heap address (`heap_base`, the 8-aligned end of static data). In linked modules, `oxi_rt_init` refuses any `heap_base < static_end` (including `0`, the runtime's own `__heap_base`, or any address inside program static data), any misaligned address, or any address beyond current linear memory size by trapping with runtime-extension code `64` (`T_BAD_TYPEDESC`). Calling `oxi_rt_init` again with valid arguments is a harmless no-op once the heap has been used; before the first allocation the latest valid call wins, so an early call by a host cannot make the program run with the host's table (the program's own `oxi_init` installs its own). In linked modules the allocator's floor is patched at link time to the end of the program's static data, so even an allocation made before `oxi_init` (a misbehaving host) lands above static data.
* **Memory reclamation & OOM recovery**: `oxi_release` at count 0 frees leaf/small objects directly and drains deeper graphs iteratively with a bounded amount of work per call (deferred destruction queue) so a long list drop cannot stall a frame. Before trapping `out_of_memory`, the runtime drains the deferred destruction queue and runs a *bounded* cycle collection (`Rt::oom_collect`: `oxi_gc_step`-style steps of 2,048 work units, growing 4x up to 8,192 per step, stopping as soon as the requested size (at least 64 KiB) has been returned to the heap, with at most 8,192 work units per allocation attempt, retried with a doubled target while it keeps freeing memory) and then retries the allocation. The first trial of such a collection examines at most 32 candidates (the batch then doubles after every cheap trial), so that the outcome does not depend on how many candidates the program buffered, and a slab allocation that finds only unaligned free chunks looks through up to 64 of them for an aligned one before giving up (8.Perf.2b). A work unit is one object or one pointer-slot visit of the collector, so an attempt costs at most about 8,192 x 561 = 4.6M fuel with the release runtime (8,192 x 1,042 = 8.5M with the debug runtime), always under the default `fuel_per_call` of 10M, and typically far less. A garbage subgraph larger than the attempt budget is **not** reclaimed in-call: the allocation traps `out_of_memory` (a clean, recoverable-by-restart trap) instead of running the call out of fuel half-way through a trial (`fixes_link2::bounded_oom_recovery_ends_in_out_of_memory_not_out_of_fuel`: 652,000 live purple nodes at 245 pages, then an allocating call ends in `out_of_memory` after 6.6M fuel, its own allocation work included). The host's incremental housekeeping between calls (section 4) and `oxi_collect_cycles` (unbounded, used by `deinit` and explicit `collect_cycles()`) reclaim such graphs.
* **Small-object pool**: blocks of 8..=256 bytes come from per-size-class slabs (one 4,096-byte, 4,096-aligned `dlmalloc` block each, 24-byte header: free list, `used` count, links of the class's partial-slab list). A slab that becomes completely free is returned to `dlmalloc` (one empty slab per class is kept as a reserve), so memory freed in one size class is reusable by every other size and by large blocks. The debug runtime additionally quarantines freed small blocks (FIFO, 64 entries) so a stale pointer cannot alias a new object of the same size.
* **Fuel layout rule (runtime authors)**: wasmi charges the fuel of every instruction of a function body up front on entry, up to the next `loop`/`if`/`else`, whichever branch then runs. Hot runtime entry points (`oxi_release`, `oxi_retain`, `oxi_alloc`) are therefore thin dispatchers and each path (unique record, shared object, string, array, destruction queue) is its own small non-inlined function; code a path never executes must not sit in the entry function. Measured on `bad_actor_link2`: moving the record/string/array freeing code out of the `rc > 1` path of `oxi_release` halved the fuel of every shared release.
* **Optional collector exports** (`exports::COLLECT_STEP`, `exports::COLLECT_STAT`; not part of the fixed table, absent from the Stub runtime): `oxi_collect_step(units) -> bits` is the runtime's bounded incremental collection step (`oxi_gc_step`: bit 0 = more work, bit 1 = candidates remain that exceeded this step's budget; `units == 0` does nothing) and `oxi_collect_stat(key)` its counters (0 pending destruction queue length, 1 candidates, 5 collection wanted). They have type `(i32) -> i32`; the host loader accepts them and `Runtime::call_export` refuses them like every `oxi_` name.
* **Float-to-text formatting**: `oxi_str_from_f64` formats IEEE-754 `f64` values and the compiler-internal helper `oxi_str_from_f32` formats IEEE-754 `f32` values as shortest round-trip decimal text for each type's own precision (matching Rust's `core::fmt::Debug` with a trailing `.0` stripped for integral values: positional for magnitudes in `[1e-4, 1e16)` and zero, scientific `1e16`, `1e21`, `1e-5`, `5e-324`, `1.7976931348623157e308` outside it (no `+` and no padding in the exponent): `1.0` -> `"1"`, `0.0` -> `"0"`, `-0.0` -> `"-0"`, `0.1` -> `"0.1"`, `0.1f32` -> `"0.1"`, `16777216.0f32` -> `"16777216"`, `3.4028235e38f32` -> `"3.4028235e38"`, `1e21` -> `"1e21"`, `1e15` -> `"1000000000000000"`), `"NaN"` for any NaN (payload/sign unobservable), and `"Infinity"` / `"-Infinity"` for infinities. `${x}` and `x.toString()` call the same function, so they never differ.

### 3.1.1 Static linking contract (program + runtime)

When the compiler links the program module with the runtime-support Wasm module (`oxiscript-rc`) into one Core Wasm module:
* The runtime module's own stack, static data, BSS and scratch buffer (`oxi_scratch_ptr`) occupy the low region `[0, runtime_heap_base)`. The compiler places the program's static data (string constants, pointer maps, type descriptor table) starting at the 16-aligned end of the runtime's static region and passes the 8-aligned end (`static_end`) as `heap_base` to `oxi_rt_init`. The linker wraps `oxi_rt_init` with a guard that traps (`64`) on any `heap_base < static_end`.
* The runtime module imports one internal function `("oxi:rt", "oxi_set_trap")(kind: i32)` which the linker resolves to a compiler-generated helper that executes `global.set $oxi_trap_kind`. No `oxi:rt` imports remain in the final linked module, and `oxi_trap_kind` is the single trap channel read by the host for both compiler-raised and runtime-raised traps.
* **Default fuel budget (`Limits::default().fuel_per_call = 10_000_000`)**: with the linked runtime's size-class small-object pool (`8..=256` bytes), 10M fuel per guest entry buys roughly 15,000 small class/struct allocations and releases (~620–640 fuel/iter), ~5,000 integer template interpolations (~2,000 fuel/iter), ~8,400 four-element array pushes (~1,190 fuel/iter), or ~200,000 empty loop iterations (~49 fuel/iter). The budget resets on every guest entry (`oxi_init`, `call_export`, `oxi_tick`, callback).

### 3.2 Imports

All imports are host capability functions (5) and nothing else: the runtime support is internal. The import module name is `host:<name>@<version>` (for example `host:log@1`); the import field is the IDL function name. A module that imports anything not listed in its manifest, or a version the host does not provide, is rejected at link time (`OXS-E0400`). There is no WASI, no `env`, no clock, no randomness: those are capabilities if a host offers them (`host:clock@1` and `host:fs@1` for `oxi run`, 5.9; `host:proc@1` and `host:net@1`, 5.10).

### 3.3 The manifest (custom section `oxi.manifest`)

Text, read before instantiation (`manifest::Manifest`): `abi 1.0`, `edition 2026`, `profile default|realtime|safety|kernel` (accepted in the manifest; profile restrictions are not yet enforced by the checker until stage 8.2c), `target device|web|server` (optional, absent = `device`) and `features <name> ...` (optional: the Wasm features beyond the Device set the module needs, each allowed by its target), and one `needs host:state@1 State` line per required capability, which fixes the order of `oxi_init`'s parameters. Unknown directives are an error, so an old host refuses a newer module instead of misrunning it. An optional `limits fuel=<n|unlimited> pump_fuel=<n> memory=<MiB>` line is the program's resource *request* (3.7); it is written only when the program made one, keys in that order, canonical decimals, `unlimited` only for `fuel` and not together with `pump_fuel`, at most one line (violations: `OXS-E0402`). Further rules: the printer omits `target`/`features` for a device module with no features, so the manifest of such a module is byte-identical to the one before targets existed; `features` is sorted and without duplicates; a feature its target does not allow is a manifest error (`OXS-E0402`); numbers are canonical decimals (no `+`, no leading zeros); `profile` is one of `default|realtime|safety|kernel`; a module needs at most one version of each capability module and one interface name per capability; `needs` lines are limited to `MAX_NEEDS = 32` (the parameter count of `oxi_init`); module names are `host:<identifier>` with a non-empty identifier.

### 3.7 Resource requests and the host limits policy (stage 8.Lim, D-44)

A program may state what it needs: `[limits]` in `oxi.toml` or `@limits(...)` on `main` (`grammar.md` section 4) become the manifest's `limits` line (3.3). It is a request, never a grant: the loader (`load::check`, after the ABI check and before any import is linked or `oxi_init` runs) compares it with the host's `LimitsPolicy` and decides on every build (`new`, `reload`, `restart`; a reload with a bigger request is judged like a fresh load and the old instance stays on refusal).

| Policy field | Meaning |
|---|---|
| `max_fuel_per_call`, `max_pump_fuel`, `max_memory_pages` | the maxima; by default equal to the host's own `Limits`, so a program may ask for less than the host default, never for more |
| `allow_unlimited` | a `fuel: "unlimited"` request may be granted; off by default, and impossible without a clock |
| `mode` | for a request above a maximum (or unlimited when it cannot be granted): `Refuse` (default; `OXS-E0432` naming the requested and the allowed value), `Grant` (the maximum, silently) or `GrantLess` (the maximum plus `OXS-W0430`) |

Whatever the mode, the granted value is never above the maximum. Without a request nothing changes. The decision is exposed as `Runtime::limits()` (effective limits) and `Runtime::limit_notices()` (the warning, and the start-up notice when fuel is unlimited).

**Unlimited fuel** (`Limits::unlimited_fuel`, set by the operator, or granted to a request by the policy) means no call ever runs out of fuel. It is never the default and never in a shared host (the playground and OxiUI page scripts have no clock and a policy that forbids it). Wasm cannot be interrupted without the engine counting instructions, so the engine keeps counting, only to tick the wall clock every 2 million instructions: the wall-clock limit of one call (`call_wall_micros`, forced to `unlimited_wall_micros`, 60 s by default, when it is 0) and the memory limit always stay, and a host with no clock refuses to build such an instance (`OXS-E0432`). Embedding hosts print `Runtime::limit_notices()` at start-up. `oxi run`: `--fuel N` is the budget and also the most a program may request; `--fuel unlimited` switches the budget off for the run; `--allow-unlimited` lets a program's own request be granted; `--limits-mode`, `--max-memory MIB` (the operator's memory maximum, also lowering the memory of programs that ask for nothing), `--time-limit SECONDS`. A finite budget of 2^50 or more is treated as unlimited (clock, forced wall cap, notice).

**Native builds** (8.2b) ignore resource requests until slice 2 (the D-48 budget counters): they have no fuel, and their loader preflight and the wasmi reference runner of the differential tests set `HostOptions::ignore_limit_requests`, under which the host's own limits apply unchanged (no refusal, no notice; the `limits` line is still parsed strictly).

### 3.4 Traps

A trap executes Wasm `unreachable` after `oxi_trap(kind)` stored the code in `oxi_trap_kind` (codes in `trap::TrapKind`: 1 unreachable, 2 overflow, 3 div_by_zero, 4 bounds, 5 bad_cast, 6 null_deref, 7 out_of_memory, 8 assert, 9 bad_utf8, 10 panic). After a trap the instance must not be called again (only discarded): instance swap on reload and a fresh `oxi_init` are the recovery path. Fuel exhaustion and memory limit are engine traps (the host knows them); they leave `oxi_trap_kind` at 0.

### 3.5 Versioning

* **ABI version** (`oxi_abi_version`): minor bumps only add (new exports, new descriptor kinds, new flag bits, new reserved-word uses); anything that changes the meaning of an existing layout or signature is a major bump.
* **Capability versions** are part of the import module name; a host can offer `host:state@1` and `host:state@2` side by side.
* **Text/IR versions** are separate (`oxiir 1`, `oxi-manifest 1`).
* **Reason codes** are never reused (section 6).

### 3.6 Compilation targets and host `max_target`

A **target** is a build setting, not a language construct and not a profile: it selects which Wasm features the code generator *may* emit and the host *must* provide. The language and its semantics are identical on every target and no code path emits a new feature, so all targets produce the same code; only the manifest differs (`target`/`features` lines, 3.3). Spec of the sets: `oxiscript_abi::target`.

| target | features beyond the Device base set |
|---|---|
| `device` (default) | none: MVP + multi-value + bulk-memory + sign-extension + mutable globals |
| `web` | `simd128`, `exceptions` (exnref), `tail-call`, `extended-const` |
| `server` | `web` plus `memory64` |

Targets are ordered `device < web < server`; each set contains the previous one. (Per owner decisions D-27/D-28, stage 8.2b will split a lower `micro` target for microcontrollers, where output always compiles to native firmware through w2c2 + the board C compiler rather than an on-device wasmi interpreter; `device` covers small Linux machines and the default Core Wasm baseline.) GC, relaxed-SIMD, threads, `trunc_sat`, wide-arithmetic, custom page sizes and reference-types instructions are in **no** target. `multi-memory` is in no target either: ABI 1.0 has exactly one linear memory (section 1), so the feature was removed until an ABI bump (BAD ACTOR F2); `features multi-memory` is an unknown feature (`OXS-E0402`). `memory64` is *declarable* on `server`, but ABI 1.0 requires a 32-bit memory and the engine has it off, so a module using it is refused (`OXS-E0411` when it declares it, `OXS-E0408` when it does not): it needs an ABI bump too. Adding Wasm exception handling (`exceptions` / `exnref`, stage 8.6, decision D-24) is an **opt-in ABI minor bump** (`oxi_abi_version` minor increments for modules that declare `features exceptions`; EH-free modules remain ABI 1.0).

**Host side.** `HostOptions::max_target` (default `device`) is the largest target the host runs. A host *provides* a feature when `max_target` allows it **and** its engine has it (`load::ENGINE_FEATURES` = `tail-call`, `extended-const`: the wasmi build has no exception handling, and SIMD/memory64 are switched off). `Host::with_options` switches every other proposal off explicitly (`wasm_simd`, `wasm_relaxed_simd`, `wasm_memory64`, `wasm_multi_memory`, reference types, ...), whatever the wasmi Cargo features or their defaults are after feature unification.

**`OXS-E0411` (module needs more than this host provides).** Raised before the engine sees the module when the manifest names a target above `max_target`, declares a feature that `max_target` does not allow or the engine lacks, or declares features but the code uses more than it declared (the manifest lies: a `device` module containing `return_call` is refused even by a `web` host).

**The fail-closed rule.** The bytes of every module are validated (all proposals known to the validator) against *Device base + declared features*, whatever the manifest says (a missing or unreadable manifest counts as Device with no features; `check` then reports it as `E0402`). A module that needs anything else is refused by the host itself, `E0411` if the host could run it with its full set, otherwise `E0408`; it is never passed on with "the engine will refuse it". Before and independently of the engine the host also scans the module: a non-function import (memory, table, global, tag: `E0405`), memory64, table64 or shared memories (`E0408`). The manifest section is size-checked (`MAX_MANIFEST_BYTES`, 4096) before it is parsed, and manifest tokens are separated by ASCII space or tab only.

## 4. Instance lifecycle and reload

`instantiate` -> `oxi_init(caps...)` -> events (`cb:` callbacks, user exports, `oxi_tick`) -> `oxi_deinit`. **Hot reload** builds a *new* instance and swaps atomically: module-local state (module-level `let`, closures, caches) resets; state that must survive lives in the host's `state` capability (schema-versioned, see the IDL example). The old instance's callbacks registered with the host are dropped by the host when the old instance is discarded.

**Host-driven cycle collection policy (incremental, never charged to the guest call).** After a successful `call_export`, `tick` or non-empty `pump` turn, `oxiscript-runtime` looks at the collector's counters through `oxi_collect_stat` (one tiny call) and collects when the candidate buffer has reached the collector threshold (1,024 candidates), when linear memory grew by more than 4 pages since the last pass, or under memory pressure (>= 50% of `max_memory_pages`) with candidates or pending destruction work. Before that decision, a turn that left work in the deferred destruction queue has it drained with `oxi_collect_step` calls sized to the queue (`max(64, pending)` units, doubling) from the same housekeeping budget, without touching the collection policy (8.Perf.2b, BA-P2b-01: the next guest call does not pay for a previous call's destruction; how much of the queue a call drains itself depends on how many `release` calls it makes, which the optimiser changes). The work is done with `oxi_collect_step(units)`, **never** with the unbounded `oxi_collect_cycles`, and never with `oxi_live_objects`/`oxi_live_bytes` (which drain without bound). Rules:
* **Budgeted by work, not by live objects.** A step is bounded in collector work units (object and edge visits), so a 130,000-edge array costs what it really costs. The host plans `GC_FUEL_PER_UNIT = 700` fuel per unit (measured worst case of the release runtime 560, of the debug runtime 1,042; `fixes_link2::collector_step_fuel_per_unit_stays_under_the_backstop`) and gives each step a fuel limit of 4x the plan plus a fixed 10,000 as a backstop only: the unit bound, not fuel, ends a step, so a step is never cut off in the middle of a trial (which would leave the collector inconsistent). A debug-runtime pass can overshoot its nominal budget by about 1.5x; a release-runtime pass cannot.
* **Per-turn housekeeping budget** `pump_fuel.max(fuel_per_call)` (30M by default), separate from the guest's `fuel_per_call` (`last_fuel_used` is untouched). A turn uses far less in practice (it stops when the collector is idle). When the budget runs out mid-collection the pass stops cleanly and resumes on the next turn (the collector keeps its sweep position).
* **Escalation.** Steps start at 4,096 units. A step that burned most of its budget without shrinking the candidate buffer met a candidate whose reachable subgraph is bigger than the step; the host retries with 4x bigger steps up to `budget / GC_FUEL_PER_UNIT` units. If even a full-budget step cannot take the candidates (a huge live graph kept purple), the host **backs off**: it leaves them alone for 64 turns, doubling to at most 1,024 turns while passes stay unproductive, unless memory pressure or growth asks again. Such candidates are reclaimed by out-of-memory recovery (bounded, see 3.1), `collect_cycles()` or `deinit()`.
* `Runtime::collect_step(units)` exposes one step to embedders and `Runtime::collector_stats()` the accounting (steps, fuel, worst fuel per unit).
This keeps long-running instances from leaking cyclic garbage to `out_of_memory` for any live-set size (the previous `live_objects * 1000 <= budget` guard switched collection off for good above 30,000 live objects and could turn a successful call into `OutOfFuel`). `deinit()` runs `oxi_deinit()`, then `oxi_collect_cycles()`, then `oxi_live_objects()`.

## 5. Host interface definition language (IDL)

A capability is an **interface**; scripts see it as an opaque type (`import { Log } from "host:log"`) and receive an instance as a parameter of their entry point (**capabilities are values, there is no ambient authority**). The IDL is a small text format (`idl.rs` has the parser and the EBNF in its module docs):

```
// idl/log.idl
interface Log "host:log" @1 {
    fn write(level: u8, msg: str);
}
// idl/state.idl
interface State "host:state" @1 {
    handle Slot;
    callback OnChange(slot: Slot, key: str);
    fn open(key: str) -> result<Slot>;
    fn get_i64(slot: Slot) -> result<i64>;
    fn set_i64(slot: Slot, value: i64) -> result<void>;
    fn read_str(slot: Slot) -> result<str>;
    fn write_str(slot: Slot, value: str) -> result<void>;
    fn watch(slot: Slot, cb: OnChange);
}
```

Types: `bool i8 u8 i16 u16 i32 u32 i64 u64 f32 f64 str bytes`, `handle` types (host-managed opaque ids, generational, validated by the host on every call), and `callback` types (parameters only). `result<T>` is the fallible return form.

### 5.1 Mapping to plain Wasm imports

Import module `host:<name>@<version>`, field = function name. **Every function receives the instance's capability handle as an implicit first `i32` parameter** (`self`): the host validates it on each call, so a capability cannot be forged and revocation is a host decision.

| IDL | Wasm parameter(s) |
|---|---|
| `bool`, `i8..i32`, `u8..u32` | `i32` (canonical) |
| `i64`/`u64`, `f32`, `f64` | `i64`, `f32`, `f64` |
| `str`, `bytes` | `(ptr: i32, len: i32)`, **borrowed for the duration of the call**; `str` is UTF-8 |
| handle `H` | `i32` |
| callback `C` | `i32` closure pointer, ownership passes to the host (it holds one reference until it drops the registration) |

Results: none = `()`; `-> T` (primitive or handle) = `(T)`; `result<void>` = `(i32 status)`; `result<T>` = `(i32 status, T)` using Core Wasm **multi-value**; `result<str|bytes>` = `(i32 status, i32 len)` plus two **extra trailing parameters** `(out_ptr: i32, out_cap: i32)`. A plain `-> str` is not allowed. Status codes: `0` ok, `1` buffer too small, `2` denied (bad/revoked capability or handle), `16+` host-defined; a failed call returns a zero value, except that for `result<str|bytes>` status `1` carries the required length in `len` (5.2). The language lowers `result<T>` to the language-level `Result<T, i32>` (the `err` payload is the status); status `1` is consumed by the generated retry loop and never reaches the program.

**Functions without a status channel** (`-> void`, `-> T`) cannot report denial or revocation: if the capability handle or a handle argument is invalid, the host **traps the instance** (an engine trap; `oxi_trap_kind` stays 0). Interfaces whose operations can legitimately fail or be revoked therefore declare them `result<...>`.

**IR view of an import.** `oxiscript-ir` declares imports with the *typed boundary* so untrusted IR never handles raw addresses: `str` is `str` (borrowed, flattened by codegen to `(ptr, len)`), `bytes` and the out-buffer are `[u8]` (borrowed, flattened to `(ptr, len)`, where `len` is the array length = `out_cap`), a callback is `fn(...) -> R` and is **consumed** by the call (the host keeps the reference), handles and numbers are scalars, and results are flat scalars (multi-value). After an out-buffer call the guest builds the string with `str.from_utf8 buf, len`.

### 5.2 Out-buffer protocol for returned strings and bytes

The guest allocates a `[u8]` buffer, passes its `(out_ptr, out_cap)`, the host writes up to `out_cap` bytes into that buffer **and nowhere else** and returns `len` (status `0`). If `len > out_cap` the host returns status `1` and the required `len` **without side effects**; the guest retries with a larger buffer. A host function returning `str`/`bytes` must therefore be idempotent up to its commit point (it may be called twice). Returned `result<str|bytes>` payloads are capped by the host's configured payload limit (`Limits::max_host_payload`, default 64 KiB in `oxiscript-runtime`; contrast with host-to-guest bulk parameters in section 5.4, which pass through the scratch region and are capped at `HOST_PAYLOAD_MAX = 4096`).

### 5.3 No re-entrancy (MVP rule)

While a host import runs the host **must not call into the instance** (no exports, not even `oxi_alloc`). All data flows through the arguments, the results and the out-buffers above; host-to-guest *calls* (callbacks) happen only when the guest is not running. This keeps wasmi/WAMR/wasm2c identical, removes a class of sandbox and aliasing bugs, and means the guest allocator is never entered from the host side. Consequently the host cannot call `oxi_release` on a callback closure from inside an import; it queues the release and performs it at its next quiescent point (between events).

### 5.4 Callbacks (host to guest)

For each IDL `callback C(params)` the module exports `cb:<module>@<version>.<Interface>.<C>(closure: i32, flattened params) -> flattened result` (for example `cb:host:state@1.State.OnChange`; module and version are part of the name so two interfaces or two versions of one capability never collide). The result is none or a primitive. **Delivery of bulk data:** a callback has **at most one** `str`/`bytes` parameter (the IDL parser rejects more); it arrives as `(ptr, len)` into the **scratch region**: the host writes the bytes at `oxi_scratch_ptr` before calling (`len <= HOST_PAYLOAD_MAX = 4096 <= oxi_scratch_cap`); the guest copies if it keeps them. A host that has more data must not deliver it (it fails or splits the originating operation itself); there is no chunking protocol in ABI 1.0. The `cb:` trampoline is generated by the code generator: it builds a `str`/`[u8]` from the scratch bytes (`oxi_str_new`) and `call_indirect`s through the closure's table index.

**Passing a callback to the host.** The IR passes an owned closure as a `fn(...)` argument of the import; that argument is consumed and the Wasm argument is the closure pointer (an `i32` the module itself never forges: it only ever comes from a consumed `fn` value). The host later drops its registration by queueing `oxi_release(closure)` for its next quiescent point (5.3); the balance rule is: one `fn` argument consumed = one reference owned by the host = one `oxi_release` by the host. The closure was passed to the host by a previous call (`watch(slot, cb)`); the trampoline performs the `call_indirect` through the closure's table index.

### 5.5 Built-in `host:ui@1` interface

OxiUI pages (`<script lang="oxs">`) expose `interface Ui "host:ui" @1` (`oxiscript-abi/idl/ui.idl`) as the page script capability:

```
interface Ui "host:ui" @1 {
    handle Timer;
    callback OnAction(action: str);
    callback OnTimer(timer: Timer, now_ms: i64);
    callback OnChange(key: str);

    fn get_i64(key: str) -> result<i64>;
    fn set_i64(key: str, value: i64) -> result<void>;
    fn get_bool(key: str) -> result<bool>;
    fn set_bool(key: str, value: bool) -> result<void>;
    fn get_str(key: str) -> result<str>;
    fn set_str(key: str, value: str) -> result<void>;
    fn request_render();
    fn on_action(action: str, cb: OnAction) -> result<void>;
    fn watch(key: str) -> result<void>;
    fn on_change(key: str, cb: OnChange) -> result<void>;
    fn set_timeout(ms: u32, cb: OnTimer) -> result<Timer>;
    fn set_interval(ms: u32, cb: OnTimer) -> result<Timer>;
    fn cancel_timer(timer: Timer) -> result<void>;
}
```

* **Page-scoped state (`get_*` / `set_*`) and explicit visibility (`state-keys` / `watch` / `on_change`)**: Keys are isolated per logical page; `_`-prefixed session metadata keys (`_username`, `_is_web`, `_app_token`, etc.) are always forbidden and return status `2` (`STATUS_DENIED`) on `get_*`, `set_*`, `watch`, and `on_change` (and are ignored if listed in `<script state-keys="...">`). External `StateManager` keys (written by App Server patches, built-in `event-htmx` actions, or DOM `<input bind-value>` elements) are **not** implicitly mirrored to the script; a script may only access external/shared keys that are either:
  1. **Granted by the page** via `<script lang="oxs" state-keys="k1, k2">` (alias `keys="..."`), which caps **both** reads/subscriptions (`get_*`, `watch`, `on_change`) and **writes** (`set_*`) to at most those keys (`STATUS_DENIED` = `2` outside the list, logged on the host; secure default); or
  2. **Declared by the script** via `ui.watch(key)` or `ui.on_change(key, cb)` when the page omits `state-keys` (in which case `set_*` may write any valid non-`_` key).
  Script-written keys (`ui.set_*`) are flushed outbound to `StateManager` for THTML `bind-state` / `bind-show` / `<for>` rendering and survive hot reload, without granting inbound visibility into external keys the script did not declare or receive. Page navigation clears only keys whose last writer in `StateManager` was the script, preserving keys updated by the App Server or `event-htmx`.
* **Host-defined status codes**: `16` = key not set, `17` = type mismatch (stored as a different scalar type), `18` = host limit reached (too many keys, timers, actions, or watchers, or string payload too large).
* **Actions (`on_action` and `@host export`)**: A THTML element's `event-htmx="<name>"` dispatches to any registered `ui.on_action(name, cb)` callback and/or matching `@host export function <name>(...)` on the page script (`()` or `(arg: str)`).
* **External change notifications (`on_change`)**: `ui.on_change(key, cb)` subscribes `cb` to external mutations of `key` from App Server patches (`AppResponse` / `PushPatch`), `event-htmx` actions (`set:` / `inc:` / `dec:` / `toggle:` / `clear:`), DOM `<input>` typing, or `drag-state-x`/`y` updates. It never fires when the script itself writes `key` via `ui.set_*`. Pending `OnChange` callbacks are delivered deterministically between turns in `EventLoop::tick` / `LocalSession::pump` (alongside timers, before due timers at the same timestamp). Re-registering `on_change` for the same key replaces the previous closure and queues it for `oxi_release`.
* **Concurrent write ordering rule**: **Last write in the defined event order wins.** Within each driver step (`EventLoop::run` or `LocalSession::pump`), queued input events (`KeyPress`, `PointerEvent`, `MouseEvent`, `AppResponse`, `PushPatch`) run first in queue order via `handle_event`, followed by `tick(now)` which delivers queued `OnChange` callbacks and due timers. Script turns flush only keys written during that turn (`dirty_keys`) to `StateManager`, never clobbering untouched keys, and external mutations mirror only changed visible keys into `PageStateStore` without marking them script-dirty. Both server-driven and browser-local modes execute the exact same sequence.
* **Timers (`set_timeout`, `set_interval`, `cancel_timer`)**: Driven monotonically by the host clock (`EventLoop::tick` / `oxi_tick(now_ms)`), using bounded opaque generational `Timer` handles. Nested `set_timeout` re-arms (`nesting >= 1`) and `oxi_tick` next-deadline returns are clamped to a minimum `4 ms` delay (browser-style) and ticks enforce per-turn fuel/callback budgets so self-re-arming timers cannot spin the session loop. Overdue `set_interval` ticks coalesce (at most one pending `OnTimer` per interval; skipped ticks are dropped), user `OnAction` callbacks take priority over timers in a separate bounded queue, and `cancel_timer` immediately purges any queued `OnTimer` for that timer so a cancelled timer never fires.
* **Hot reload**: On page/script reload the runtime compiles the new script, swaps the Wasm `Instance` atomically (dropping old closures, watchers, and timers via `oxi_release` / handle invalidation) while keeping host-managed page state. If compilation or instantiation fails, the previous instance keeps running and a diagnostic block is rendered on the page.

### 5.6 Built-in `host:storage@1` interface

Per-app key/value strings for page scripts (`oxiscript-abi/idl/storage.idl`, stage U.ChatDemo, [D-41](../roadmap/oxiscript.md#d-41)):

```
interface Storage "host:storage" @1 {
    fn get(key: str) -> result<str>;
    fn set(key: str, value: str) -> result<void>;
    fn remove(key: str) -> result<void>;
    fn persistent() -> bool;
}
```

* **Where it exists.** Only in the **browser local mode**, backed by the browser's `localStorage` under the prefix `oxiterm.oxs.<app>:`. In server-driven and SSH sessions the capability is registered but has no backend: every call answers status `19` (unavailable); nothing is ever stored on the server (do not use it for secrets there, there is no such storage). A page asks for it with `<script lang="oxs" caps="ui,storage">`; the default capability set of a page stays `ui` + `log`.
* **A dead page script fails closed (BAD ACTOR 2026-11-30, S-08).** A page that declares a `<script lang="oxs">` whose script is not live (trapped, or never loaded) handles no non-navigation action at all: the actions are swallowed, the diagnostic banner stays (D-40), and nothing falls through to the App Server path with the bound page state. A page without a script is unaffected.
* **Namespacing.** `<app>` is the logical page id without `.thtml` and without a `_mobile` suffix (`demos/chat` and `demos/chat_mobile` share one namespace), every other byte outside `[A-Za-z0-9_/-]` escaped as `~XX` (hex), so two page ids never share a namespace (`my.chat` is `my~2echat`, `my_chat` stays). The namespace cannot contain `:`, so prefixes never overlap and a script cannot name a key outside its own namespace (including the engine's `oxiterm_app_token`).
* **Caps.** Key 1..=128 bytes, no control characters (status `17`); value at most 16 KiB; at most 64 keys and 64 KiB (keys + values) per app (status `18`); a refusal by the browser (quota) is `18`, a failing store `19`. Status `16` = key not stored.
* **Browser failures never crash a page.** Every `localStorage` call is wrapped; when it cannot be used at all (private window, blocked site data) the session falls back to memory (works until the tab closes) and `persistent()` returns `false` so the page can say so.

### 5.7 Built-in `host:http@1` interface

Allowlisted HTTPS requests for page scripts (`oxiscript-abi/idl/http.idl`, stage U.ChatDemo, D-41; the operator allowlist foreseen in [D-39](../roadmap/oxiscript.md#d-39)):

```
interface Http "host:http" @1 {
    handle Request;
    callback OnEvent(req: Request, kind: i32, status: i32);
    fn request(method: str, url: str, headers: str, body: str, stream: bool, cb: OnEvent) -> result<Request>;
    fn read(req: Request, offset: i32) -> result<str>;
    fn cancel(req: Request) -> result<void>;
}
```

* **Where it exists.** Browser local mode only (the browser's `fetch` does the work; the core only queues requests and receives events). Server-driven / SSH: every call answers status `19`. There is no operator opt-in for streamed mode: the key would pass through the server, so the page is told "unavailable" and shows a notice.
* **The allowlist (three layers).** (1) The core: `request` accepts a URL only if its **origin** (scheme, host, port) is on the effective list, which is the **operator's list** (`OXITERM_HTTP_ALLOW`, comma separated) **intersected with the page's** `<script http-hosts="a.example, b.example:8443">`. A page with no `http-hosts` reaches nothing. Entries are exact `host`, `host:port` or `https://host[:port]`; the default port is 443. Refused: `http` (except the test-only loopback flag), wildcards, IP literals (decimal, hex, short forms, IPv6), single-label names, trailing dots, userinfo, non-ASCII hosts (IDN must be given as `xn--` punycode, compared byte for byte after ASCII lower-casing), other ports, control characters, spaces, backslashes, `#` and `%` in the authority; the URL handed to the browser is rebuilt from the parsed parts. (2) The page's CSP `connect-src` is `'self'` plus exactly the operator list. (3) The browser bridge re-checks the origin, uses `redirect: "manual"` (a redirect is error `4`, never followed), `credentials: "omit"`, `referrerPolicy: "no-referrer"`, `cache: "no-store"`.
* **Request rules.** Methods `GET POST PUT PATCH DELETE`; `headers` is `"Name: value"` lines (at most 16, ASCII, no CR/LF/control, no duplicates; `Host`, `Cookie`, `Origin`, `Referer`, `Content-Length`, `Proxy-*`, `Sec-*`, `Access-Control-*`, method overrides and other forbidden names are refused); body at most 64 KiB (a `GET` has none). `request` statuses: `16` bad request, `17` host not allowed, `18` limit (4 in flight; 30 requests per 60 s; body size), `19` unavailable.
* **Events (deterministic, between turns, like timers).** `OnEvent(req, kind, status)`: kind `1` response head (`status` = HTTP status; a 3xx is never delivered, it becomes error `4`), `2` body bytes available, `3` end, `4` error (`status`: `1` network, `2` timeout (120 s total, measured by the host clock), `3` response over 512 KiB, `4` redirect refused, `6` bad response). `3` and `4` are the last event; the closure is released once. Several chunks that arrive before the script runs are coalesced into one kind `2` event. Events are delivered by `tick` (and wake the loop: `next_deadline` returns "now" while one is queued).
* **Reading the body.** Callbacks carry at most 4 KiB, so the body is pulled: `read(req, offset)` returns the body from byte `offset` (at most 32 KiB, ending on a character boundary; empty when nothing is there yet). It is a pure function of the body received so far (the out-buffer protocol may call a host function twice), so a script advances `offset` by the bytes it got. An offset inside a character or past the end is status `16`.
* **Streaming.** `stream = true` delivers the body as it arrives (the browser decodes UTF-8 incrementally, so a character is never split between chunks); `false` delivers it once, whole.
* **Lifecycle.** Request ids are per instance and generational; a reload or navigation drops the instance, the in-flight fetches are aborted and late answers are ignored. `cancel(req)` aborts the fetch and releases the closure.

### 5.8 Built-in `host:canvas@1` interface

Immediate-mode 2D drawing (`oxiscript-abi/idl/canvas.idl`, stage 8.Draw, D-43). One pixel surface owned by the host; the program only draws on it. This interface adds no reason codes: a bad draw argument (NaN, huge, over a cap) is clamped or dropped and counted, never trapped; a flood ends through the existing fuel and pixel budgets (the usual out-of-fuel stop); a page without the `canvas` capability is refused at load with `OXS-E0400` (test `a_page_without_the_canvas_cap_is_refused`); a playground program that asks for unlimited fuel is refused with `OXS-E0432` (test `canvas_session_obeys_the_limits_policy`).

```
interface Canvas "host:canvas" @1 {
    callback OnFrame(frame: i64);
    fn width() -> i32;   fn height() -> i32;
    fn rgb(r: u8, g: u8, b: u8) -> u32;
    fn clear(color: u32);
    fn pixel(x: f64, y: f64, color: u32);
    fn line(x0: f64, y0: f64, x1: f64, y1: f64, color: u32);
    fn rect(x: f64, y: f64, w: f64, h: f64, color: u32, fill: bool);
    fn circle(cx: f64, cy: f64, r: f64, color: u32, fill: bool);
    fn text(x: f64, y: f64, s: str, color: u32, scale: i32);
    fn dropped() -> i32;
    fn on_frame(cb: OnFrame);
}
```

* **Same program, same pixels.** One integer-only rasteriser (crate `oxiscript-canvas`) serves every host that draws pixels: the playground worker, `oxi run`, the OxiUI core on the server and in the browser's local mode. Coordinates (`f64`; an `i32` widens at a call) are rounded once to whole pixels (`floor(v + 0.5)`) and clamped to +-65536; after that everything is integer (Bresenham lines, row-span circles with an integer square root, scaled bitmap glyphs). Colours are opaque `0xRRGGBB` (the top byte is ignored), there is no anti-aliasing, and the font is the bundled 8x16 bitmap atlas baked from `NotoSansMono-Regular.ttf` (`tools/gen_font.py`; Latin, Latin-1, Latin Extended-A with the Polish letters; any other code point and every control character draws one fixed replacement box). The goldens (`oxiscript-playground/tests/golden_draw/`) are FNV-1a hashes of the buffer plus viewable thumbnails; the same hash is checked in the playground's real wasm32 runner.
* **Nothing fails, nothing traps.** A call that is over a budget, has a NaN coordinate or is otherwise unusable is dropped and counted (`dropped()` is a deterministic count). Limits: canvas at most 640 x 640 and 307200 pixels; per frame (one guest entry: `main` or one callback) at most 4096 calls and 16 x the canvas area in pixels charged (a full-canvas `clear` costs its area, a line its length, a rectangle its visible area); `text` draws at most 256 characters, scale 1 to 8, nothing beyond the canvas edge. The pixel cost is also charged as guest fuel (one unit per 4 pixels), so a flood is slow in fuel as well as capped. There are no host errors and no way to reach anything but the canvas itself. `text` draws pixels only: it never reaches a terminal, an accessibility mirror or a log.
* **Frames.** `on_frame(cb)` registers the frame callback (a new call replaces the old one). The host delivers `OnFrame(frame)` as its own guest entry, `frame` counting from 0: the only clock a deterministic program should use (a program that reads the wall clock for physics draws different pictures on different hosts). Page hosts drive it from the controller tick (about 30 frames per second); the playground steps it from `requestAnimationFrame` (30 per second), `oxi run --frames N` delivers N frames back to back. A page may use `host:ui@1` timers instead (8.S1); the canvas itself needs no timer.
* **Size comes from the host.** The playground uses 320 x 200. A page gets it from its element: `<canvas width="320" height="200" alt="...">` (pixels; default 160 x 100, clamped like the rule above). The cell box is the usual `style="width: 64; height: 25;"` of an image, defaulting to one column per 4 pixels. A program reads `width()` / `height()` and never sets them. At most one `<canvas>` per page (a second is a parse error, and a `<for>` template may not repeat it): it is the canvas of the page's one script, which must ask for it with `caps="canvas"` (the default capability set of a page stays `ui` + `log`; capabilities are asked for, never taken). The surface is the session's own; another page gets a fresh black one. `src="canvas:"` on any other element is refused (`canvas:` is a reserved scheme). A page with more than one `<script lang="oxs">` is refused with `OXS-E0433`.
* **Terminals and cell clients.** The core rasterises; clients get cells. The buffer is reduced with a documented integer box filter, `cols x 2*rows` pixels, each the rounded mean of its source rectangle `[floor(i*w/out_w), max(.., floor((i+1)*w/out_w)))` (nearest neighbour when upscaling), and printed as half blocks (U+2580/2584/2588, foreground = upper pixel, background = lower). Archaic levels A1-A5 show the node's text fallback instead of a picture (`docs/archaic.md`): a `[canvas: alt]` label (the element's `alt`, default `drawing`) in printable ASCII, cut to the box; the teletype (A5) prints the same label line. Braille output is not provided in this slice. Browsers in this slice receive the same cells (the display-list path); the pixel-exact path to a browser `<canvas>` waits for the stream protocol (U.Stream, O-26), which will carry the buffer as a stream.
* **Isolation.** The surface belongs to one session (one controller, one provider); frames the renderer reads are keyed by the session scope like the media playback state; another session never sees them.
* **Examples.** `sites/oxiscript/examples/{turtle,ball,pong}.oxs` (Pong plays itself: input is course work, 8.W2d) and the page `examples/canvas-ball.thtml`.

### 5.9 Native-only `host:clock@1` and `host:fs@1` (stage 8.IO slice 1)

Two interfaces that exist only where an operator runs a program on a machine: `oxi run` (crate `oxiscript-hostio`, linked by nothing else). The playground, the browser bundles and OxiUI page scripts have no provider for them and no way to add one: a program that imports them is a compile error there (unknown module) and a hand-built module is rejected by the runtime with `OXS-E0400` (tests `the_playground_does_not_compile_host_fs_or_host_clock`, `a_compiled_program_that_imports_the_fs_is_rejected_by_the_playground_runtime`, `page_scripts_never_get_fs_or_clock_whatever_caps_say`; the manifest scan `only_the_oxi_cli_depends_on_the_hostio_crate` fails if any other crate links the capabilities). `oxi test` laws run with `Grants::none()`: they never receive either. The IDL files are `oxiscript-abi/idl/clock.idl` and `fs.idl` (statuses and limits are documented there). No new reason codes: an ungranted capability is the existing `OXS-E0400` (compile time in a project: `needs`; run time: the host provides no such module).

**`host:clock@1`** gives `now(): i64` (wall-clock milliseconds since 1970-01-01T00:00:00Z) and `monotonic(): u64` (nanoseconds on a stopwatch that never goes back; the origin is arbitrary, use differences). With `std/date`: `fromEpochMs(clock.now())`. `oxi run` always provides it. **A program that reads the clock is not reproducible**: differential tests, laws and graded lessons must treat a reading as an outside input (like `host:budget`, D-55); the canvas frame number stays the deterministic clock for drawing.

**`host:fs@1`** is a set of directory handles, one per grant of the operator: `oxi run --allow-fs=DIR` (repeatable up to 16 times; `DIR:ro` for read-only, `NAME=DIR[:ro]` to name it; `--fs-max-file-mib N`, default 64). The program asks `fs.root_count()`, `fs.root_name(i)` and `fs.root(i)` for the handle (`Dir`) and then gives every operation a `Dir` and a RELATIVE path. A grant comes only from the operator's command line: `oxi.toml` `needs` says the program wants `host:fs@1` (and without it `oxi check` reports `OXS-E0400`), but there is no manifest key that names a directory. Operations: `read` / `read_str` (ranged, at most 64 KiB per call), `write_file` (atomic create or replace) / `append`, `kind`, `size`, `exists`, `list` (sorted pages), `mkdir`, `remove` (a file, a symlink, an empty directory).

* **Path rules**, refused with status 17 before any system call: absolute paths, empty components (`a//b`, a trailing `/`), `.` and `..`, NUL, backslash, a path over 4096 bytes, a name over 255 bytes, more than 64 components. `""` names the granted directory itself for `kind`, `exists` and `list` only.
* **Resolution** never gives the operating system a path string. The grant is a directory descriptor opened when `oxi run` starts (the operator's own symlinks are followed once, `/` is refused); every component is then opened with `openat(parent, name, O_NOFOLLOW | O_DIRECTORY)` one level at a time, so a symlink anywhere on the path, also one swapped in a microsecond ago by another process, is refused by the kernel at the moment of use (status 19), whatever was checked before. The last component is `fstatat`-ed without following, opened with `O_NOFOLLOW | O_NONBLOCK | O_NOCTTY`, `fstat`-ed again and must be a regular file with the same device and inode; devices, FIFOs and sockets are never opened for I/O (a FIFO cannot block the program). The interface has no way to create a symlink, a hard link or a rename, so a program cannot build an escape. `write_file` writes a temporary file in the same directory (`.oxs-tmp-*`, created with a mode never wider than the file it replaces) and renames it over the name: a hard link already in the grant is replaced, not written through; `append` refuses a file with more than one name (status 19). procfs is refused wherever it is met (the grant, every directory on the path, an opened file): `/proc/<pid>/mem` and `environ` are regular files there, and reading them would show the memory of `oxi` itself. `remove` of a symlink removes the link. `list` shows a symlink as kind `l` and never follows it.
* **Grants that overlap.** A read-only grant at or below a read-write grant is writable through the read-write one; `oxi run` prints a `warning:` for it at start (compared as canonical paths: a bind mount of the same directory elsewhere is not seen). The default name of a grant is the last component of the directory as the operator wrote it, never of the directory a symlink leads to (`root` for `.` or `..`; two grants with one name are refused, so give such grants a `NAME=`).
* **Not covered** (the operator's side): a hard link that already exists inside a grant and points at a file outside it is the same file for `read` (not for `append`, above); a mount point below a grant is crossed (except procfs), so sysfs, debugfs or a cgroup mount granted read-write can change the kernel's settings as far as the operator's own rights reach; a device node swapped in by ANOTHER process between the check and the open of the last component is opened once (`O_NONBLOCK | O_NOCTTY`, then refused), and opening some devices has side effects; `write_file` onto the name of a FIFO, socket or device replaces that entry (it stays inside the grant); a `.oxs-tmp-*` file is left behind if `oxi` is killed in the middle of a `write_file`; a directory of the grant that another process moves out of the grant while a call holds its descriptor is used for the rest of that call; a call blocked in the kernel (a hung network or FUSE file system) is not interrupted by the time limit, which is checked between host calls; the millisecond budget of D-50 for host calls is not built yet (calls are charged fuel, below). Only Unix: on other systems `--allow-fs` is refused.
* **Limits and fuel.** Each path call is charged the flat host-call fuel, 400 more, the bytes moved (like every payload) and 4 per directory entry scanned. Per guest entry: at most 8192 path calls and 64 MiB moved; per run 256 MiB written, where every new file or directory (a `write_file` or `append` that creates the file, a `mkdir` that makes one) counts 4 KiB more (replacing or growing a file does not), so a run creates at most 65536 entries; a listing refused for too many entries is still charged for the entries it scanned; at most 100000 entries per listed directory; a file over the size limit is not read or grown (status 22). The grants are printed on stderr at start (`note: host:fs granted: data (read-only)`).
* Statuses (host codes): 16 not found, 17 bad path, 18 denied (read-only grant or the operating system), 19 refused (symlink, special file, wrong kind), 20 exists, 21 directory not empty, 22 limit, 23 I/O error, 24 not UTF-8, 25 bad argument or no such root. A forged or stale `Dir` is status 2.

Compatibility: `host:datastream` (D-58) will be a separate interface with its own grants (configured sources and sinks by name, never a path); nothing here is reused or blocked by it. The old `blink` template declared its own placeholder `host:clock@1` (`sleep_ms`); it is now `host:delay@1`, because `host:clock@1` is this interface.

### 5.10 Native-only `host:proc@1` and `host:net@1` (stage 8.IO slice 2)

Two more interfaces of the crate `oxiscript-hostio`, with the same rules as 5.9: only `oxi run` provides them, only when the operator grants them on the command line (never from `oxi.toml`, `needs` only declares the request), never in the playground, the browser bundles, OxiUI page scripts or `oxi test` laws (tests scan the dependency graph and try every spelling of `caps`). A program that imports one without its grant is rejected at run time with `OXS-E0400` and a message that names the flags. No new reason code: ungranted is `OXS-E0400`, and the host statuses below are not reason codes. IDL: `oxiscript/oxiscript-abi/idl/proc.idl`, `net.idl` (the comments there are the reference for every status).

**`host:proc@1`.** `oxi run --allow-proc=PROGRAM[,PROGRAM]` (repeatable, at most 16), `--proc-timeout=SECONDS` (default 10, at most 600), `--proc-max-output-kib=KIB` (default 1024 per stream), `--proc-env=NAME[,NAME]`. Each PROGRAM must be an ABSOLUTE path (a bare name is refused: nothing is looked up in `PATH`) to an executable regular file. At start it is resolved once (symlinks followed), the canonical file is remembered with its device and inode, and the start notice shows `name -> path`. The program sees only the name as typed and picks a program by INDEX (`program_count`, `program_name`, `command(index)`); it can never name a path. Arguments are a list built one `arg` call at a time (no shell, no splitting, no expansion; NUL refused; at most 256 arguments, 4096 bytes each, 128 KiB in all), `stdin` adds bytes (at most 1 MiB), `run(cmd, timeout_ms)` runs the child to completion and consumes the `Cmd`; results come from the `Run` handle (`exit_code`, `outcome` 0 exited / 1 signal / 2 timed out, `truncated`, `stdout_size`/`stderr_size`, ranged `stdout`/`stderr`) and must be `release`d. At every launch the file is checked again (same device and inode, same size, modification and change time, still executable); a replaced file or one changed in place is status 19 and is not run. The child gets an EMPTY environment (only the variables named by `--proc-env`, copied from the operator's environment), stdin from the program or `/dev/null`, captured stdout and stderr (kept up to the cap, the rest dropped while the child keeps running), no inherited descriptors (before every launch the host marks every descriptor of its own from 3 up close-on-exec, including ones `oxi` inherited from whatever started it; this is the one audited `unsafe` block of `oxiscript-hostio`, BA-IO2-02, `--allow-proc` is refused at start, and a run with status 18, when the descriptors cannot be listed), the operator's working directory, argv[0] = the name the operator typed, and its own process group, which is killed on the time limit and when the child exits, while the exited child is still unreaped so its group id cannot belong to anyone else (so a background process cannot outlive the run or hold the pipes open); after the run the host stops reading and writing the pipes (its threads wait with `poll`), so a descendant that escaped the group gets EPIPE. Limits: 8 live commands and 8 live results, 8 runs per guest entry and 256 per `oxi run`, 4096 calls per entry (`release` and `discard` are never refused); a run is charged 100000 fuel plus the bytes of arguments, stdin and output, refused calls are charged too. The operator is warned (start-up `warning:`) when a program is a shell, interpreter, loader or launcher (`sh`, `env`, `python*`, `find`, `xargs`, `sed`, `ld-linux*`, `oxi` itself by device and inode, ...: it runs whatever the program asks), when it opens network connections of its own (`curl`, `nc`, ...: past `--allow-net`), when it is set-user-ID or set-group-ID, when `--proc-env` names `LD_*`/`DYLD_*`, and when a program lies inside a read-write `--allow-fs` grant (the program could rewrite it; the launch check catches a replacement and an in-place change, but not a change between the check and `exec`). Residue, the operator's side: the child is NOT confined (it has the operator's rights); between the launch check and `exec` another process with write access to the file's directory can still swap it (no `fexecve` without unsafe code); a descendant that leaves the process group (`setsid`, or `setpgid` into another group of the session) survives; if `oxi` itself is killed (Ctrl-C, SIGTERM) a running child's group is not killed (no parent-death signal without `pre_exec`); the child shares the operator's controlling terminal; Unix only. Statuses: 16 bad argument, 17 limit, 18 cannot start, 19 changed.

**`host:net@1`.** Two kinds of grant, both exact: `--allow-net=HOST:PORT[,..]` (outgoing; `HOST` is a plain name, an IPv4 address or a bracketed IPv6 address) and `--allow-listen=IP:PORT[,..]` (an IP literal; a non-loopback address prints a warning). The program never supplies a host, address or port: it picks a grant by index (`connect_count`/`connect_name`, `listen_count`/`listen_name`, `connect(i, timeout_ms)`, `listen(i)`), so it cannot cause a name lookup (a lookup leaks data), cannot reach any other port, and cannot move a name. A name in `--allow-net` is resolved ONCE, when `oxi run` starts; only those addresses are ever connected to (DNS rebinding changes nothing), and after `connect` the peer address is compared with them again (IPv4-mapped IPv6 addresses count as the IPv4 address). Port 0 is not a grant. `accept(l, timeout_ms)`, `local_port`, `recv(conn, max, timeout_ms)` (0 bytes = the peer closed) then `chunk(conn)` (the bytes of the last `recv`; **a call returning `bytes` may be repeated by the generated retry loop when the guest buffer was too small, so the destructive read is a separate call from the copy**), `write(conn, data, timeout_ms)` (all of it or an error), `close`, `close_listener`. Every waiting call takes 1 to 30000 ms and answers status 18 on a timeout without side effects; a `write` cut part way shuts the connection down and answers 19 (a retry would send the first part twice). Limits: 16 open connections and 4 listeners (one listener per grant at a time, freed on close or when the instance is dropped), 64 KiB per call; every call is charged fuel and every byte one unit of fuel. The budgets protect the hosts the program connects to: 4096 calls and 16 MiB per guest entry, 1024 connections and 1 GiB per run apply to `connect` and the connections it made. A listener and its accepted connections are bounded by fuel, timeouts and the 16 open connections only, so clients cannot use up a budget that stops a server (BA-IO2-01); `close`/`close_listener` are never refused. A server loop inside `main` is one turn, bound by the fuel and time limit of that call (`oxi run --fuel N`; the example uses 2000000000). An `--allow-net` name that resolves to loopback, a private or link-local network or an unspecified address is warned about at start (the answer comes from the name's DNS). Residue: blocked time is not yet a separate budget (D-50, 8.Lim2; the wall-clock limit of `--fuel unlimited` is noticed only when a blocked call returns, so one call can overrun `--time-limit` by up to its own timeout: 30 s for `host:net`, `--proc-timeout` for `host:proc`, `bad_actor_release070.rs` `rel70_02_*`); an accepted client can be anyone who reaches the granted address; an `--allow-net` name that resolves to several addresses grants all of them (the start notice lists them). Statuses: 16 bad argument, 17 refused (connection refused or peer not allowed), 18 timed out, 19 closed or reset, 20 limit, 21 I/O error.

Example: `examples/oxs-counter-server.oxs`, the "counter" App Server in OxiScript (`POST /events`, Bearer token read through `host:fs` from a read-only grant, one counter per session, constant-time token comparison over the expected token, size, read-count and whole-request time limits on every request). Tested through the real binary in `oxiscript/oxiscript-cli/tests/io_8io_slice2.rs`.

### 5.11 `host:timer@1` and guest async scheduler support (stage 8.4a step A1)

* **Guest task scheduler (`oxiscript-rc` `sched`):** fixed 1,024-slot task table (`MAX_ASYNC_TASKS = 1024`, full traps `out_of_memory`), generational slot tokens (`gen >= 1`, stale/unknown `oxi_sched_wake` and `oxi_sched_cancel` are silent no-ops), deterministic FIFO ready queue drained up to `MAX_POLLS_PER_TURN = 64` at the end of `oxi_init`, `cb:` callback trampolines, user exports, and `oxi_tick(now_ms)` (returning `now_ms` if ready tasks remain after 64 polls, or the `#tick` return / `-1` when idle). `oxi_sched_spawn(poll, cancel)` returns `u64` packing `(gen << 32) | id` and consumes one owned reference each to `poll` and `cancel`; task retirement (`poll` returning non-zero, `oxi_sched_cancel`, or `oxi_sched_deinit`) invokes `cancel` at most once cleanly outside scheduler borrows and calls `oxi_release` on both closures. Modules not importing `oxi:rt` scheduler primitives or `#async_poll` emit zero extra imports or wrappers.
* **Awaitable `host:timer@1` (`oxiscript-abi/idl/timer.idl`):** handle `Op`, callback `Done(op: Op, status: i32, value: i32)`, `sleep_begin(ms: u32, cb: Done) -> result<Op>`, and idempotent `op_cancel(op: Op) -> result<void>` (`status 0` when active/already fired/already cancelled, `2` denied for unknown handles, `18` when `max_pending_ops` is exceeded). Backed by a deterministic `VirtualClock` in `oxiscript-runtime` tests (time advances monotonically to `next_deadline_ms()` only when all tasks are parked and no releases/callbacks remain; same-deadline ties break deterministically by creation sequence) and by real monotonic time in `oxi run`. Unavailable in the playground and OxiUI page scripts (refused with `OXS-E0302`/`OXS-E0400`).

## 6. Reason codes

Every diagnostic, placement report entry and law outcome has a stable code `OXS-<class><4 digits>`: `E` error, `W` warning, `P` placement/performance note, `L` law outcome, `I` internal error (class/severity pairing is enforced). The registry is the text file `oxiscript-abi/registry/codes.txt` (parsed by `codes::parse_registry`; format and number ranges in `codes.rs` docs):

```
code OXS-E0101
severity error
phase check
title Switch is not exhaustive
message `switch` over `{ty}` does not handle: {missing}
fix Add the missing cases or a `default`.
```

Rules: codes are **append-only** (never renumbered, never reused, never changing meaning); messages use `{name}` placeholders filled by the emitter (`codes::render`); each slice adds codes in its own range; `P` codes carry `assertable yes|no` (yes = a semantic fact `@expect` may assert and that only gets stronger within an edition; no = a heuristic choice that is reported but never assertable). The placement report (`placement.json`, slice 8.S4) and the LSP use exactly these ids, so a report from one compiler version diffs cleanly against another. The registry is data, so `llms.txt`/model-oriented docs can be generated from it.

## Linked Rust crates and the opt-in (8.N slices 2–3b)

The `oxi:rt` imports of a program are limited to the allow-listed `oxb_*` bridge exports (`oxiscript-ir` `rt.rs` / `rt_bridge_gen.rs`). Slice 2 adds a second gate under the checker: `oxiscript_wasm::CompileOptions::rust_crates` lists the crates (`regex`, `json`, `miniz`, ..., `"inline"`, or `"./crates/<name>"`) the caller allowed, and an `oxb_*` import of a crate not listed (or `oxb_take` with an empty list) is refused with `OXS-E0412`, so IR text, which has no checker, cannot bypass the opt-in. `oxiscript_lower::Options::rust` (a `RustPolicy`, default: nothing allowed; this is the brief's `allow_rust_crates`) feeds both. Slice 3a adds `VerifyOptions::allow_user_bridge` (`oxb_take_{i32,i64,f32,f64}` and `oxb_u_*`) and `oxiscript_wasm::CompileOptions::custom_runtime: Option<CustomRuntime>` for trusted toolchains (`oxi`) supplying a compiled `wasm32-unknown-unknown` `cdylib` built from local crates and inline `#![forbid(unsafe_code)]` Rust functions. Slice 3b (`oxi-bindgen`) generates all 125 `oxb_*` bridge exports (`oxiscript_rtbridge_core.wasm` `no_std` for `miniz`/`regex`/`json` and `oxiscript_rtbridge.wasm` for all 15 bound modules), handle classes with `deinit`, wire serialization over `u8[]`, OxiScript closure callbacks via `call_indirect`, and Core Wasm `trunc_sat` polyfills (applied uniformly to both embedded and `CustomRuntime` blobs) so strict ABI 1.0 validation stays unchanged.
