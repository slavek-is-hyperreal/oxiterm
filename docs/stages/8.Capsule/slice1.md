# Stage 8.Capsule, slice 1: OxiCapsule from core Wasm modules

Status: slice 1 done on branch `t5-capsule` (not merged; the BAD ACTOR round follows). Roadmap: [8.Capsule](../../roadmap/oxiscript.md#s-8-capsule). Code: `oxiscript/oxiscript-capsule`, `oxiscript/oxiscript-cli/src/capsulecmd.rs`, manifest part in `oxiscript/oxiscript-cli/src/manifest.rs`. Example: `examples/capsule-c/`.

## What a capsule is in this slice

A capsule is a **core Wasm module plus its WIT file**. Each capsule instance is its own `wasmi` `Engine` and `Store`: own linear memory, own fuel, own memory cap, own wall-clock limit. Nothing is shared with the calling program or with other capsules; arguments and results are copied through the capsule's memory. A capsule that traps, runs out of fuel, memory or time, or breaks the ABI contract stops; the call returns `Err(CapsuleFailed)` to the OxiScript caller, the instance and its memory are dropped, and every further call answers `not running` until the program calls `capsuleRestart` (fresh memory and globals: nothing survives).

This slice does **not** use `oxi-bindgen`'s linking: C, C++, Rust, Zig or TinyGo code compiled to `wasm32` is used as is, using the Component Model **canonical ABI** for its exports (so toolchains that already speak it fit): flat parameters up to 16 slots, spilling to a memory tuple beyond that, results through a return pointer, `cabi_realloc` to place strings and lists, optional `cabi_post_<name>`. The export name is looked up as `<package>/<interface>#<fn>`, `<interface>#<fn>`, then `<fn>`. A module with a `start` function is refused (nothing runs before the limits apply); a WASI reactor `_initialize` runs under the capsule's fuel.

## Declaring a capsule (conscious opt-in)

```toml
[package]
name = "demo"
version = "0.1.0"
needs = ["host:log@1", "host:capsule_calc@1"]

[capsules]
calc = { wasm = "./capsules/calc.wasm", wit = "./capsules/calc.wit", limits = { fuel = 200000, memory = 2, time_ms = 1000 }, needs = [] }
```

* A capsule is declared only in `oxi.toml` (like `[rust]`); a program whose `needs` names `host:capsule_<name>` without the declaration is not run (`OXS-E0440`). The capsule reaches the program as a capability, so it is a `main` parameter (`calc: CapsuleCalc`) and can be passed on, never created.
* `limits` (all positive): `fuel` (instructions per call; default 10 000 000; max 2^40), `memory` (MiB; default 16; max 1024), `time_ms` (wall clock per call; default 5000; max 600 000), `payload` (bytes of arguments or of a result; default 1 MiB; max 16 MiB). These are the capsule's own and never the program's; the capsule's fuel is its own meter and is not charged to the program (only the runtime's flat host-call fuel is), so a capsule that spends everything cannot take the program's budget with it.
* `needs` is what the capsule itself may import. This slice grants only `"log"` (import `oxi:capsule/log` `write(level, ptr, len)`; lines are bounded, sanitised and read by the program with `capsuleLog`). A module that imports anything else (`host:fs@1`, WASI, ...) is refused when it loads (`OXS-E0442`); there is no way for a capsule to reach a host capability it was not given.
* Paths are project-relative (no `..`, no absolute path); a symlink that leads out of the project is refused. A bad table is `OXS-E0441`; a module that cannot be loaded (invalid Wasm, a missing export, a signature that does not match the WIT file, no `cabi_realloc`, too much initial memory) is `OXS-E0442`.

## Generating the OxiScript types: `oxi capsule bindgen`

`oxi capsule bindgen [DIR] [--check]` reads `[capsules]` and writes, per capsule, `capsules/<name>.oxs` (types and typed functions) and `idl/capsule_<name>.idl` (the host interface; the same six-function shape for every capsule). `--check` writes nothing and exits 1 when a file is missing or stale. The generated code imports `host:capsule_<name>` and is the only code that knows the wire format below.

| WIT | OxiScript |
|---|---|
| `bool`, `u8..u64`, `f32`, `f64`, `string` | same; `s8..s64` become `i8..i64` |
| `list<T>` | `T[]` |
| `option<T>` | `T \| null` (`option<option<T>>` is refused) |
| `result<T, E>` | `Result<T, E>` (a missing side is `bool`, always `true`) |
| `record` | `struct`; kebab-case names become camelCase, types PascalCase |
| `variant`, `enum` | discriminated union on `kind`; the payload of a case is `value` |
| `func f(..) -> T` | `function f(capsule, ..): Result<T, CapsuleFailed>` |

Plus `CapsuleFailed { kind: CapsuleFailKind; message: string }`, `capsuleRestart`, `capsuleRunning`, `capsuleLog`. Not supported (named in the error, never skipped): `char`, `tuple`, `flags`, `resource`, `use`, imports in the world, `stream`/`future`, fixed-size lists, recursive types.

Wire format between the program and the host (little-endian, driven by the WIT type, always validated by the host): `bool` one byte 0/1; integers their width; floats IEEE bits; `string` u32 length + UTF-8; `list` u32 count + elements; `record` fields in order; `variant`/`option`/`result`/`enum` a u32 case index + payload. A call sends all arguments as one record. Host statuses: `16` trap, `17` out of fuel, `18` out of memory, `19` time limit, `20` ABI contract broken, `21` not running, `22` bad call (the caller's fault: wrong argument bytes, value out of range, payload over the limit; the capsule is untouched).

## Parser

`oxiscript-capsule/src/wit.rs` is our own parser for the subset above (no `wit-parser` dependency: the build is offline, the subset is small, errors are tested). It accepts `package`, `interface`, `world` with `export`, and type names global across the file.

## Tests

* `oxiscript-capsule/tests/wit_parser.rs`: accepted subset, named refusals, positions, recursion/depth, canonical-ABI sizes and flattening.
* `oxiscript-capsule/tests/sandbox.rs`: both directions of the canonical ABI (scalars, strings, lists, records, options, variants with joined slots), trap isolation and restart, fuel, memory and time limits, two capsules from one module share nothing, a capsule cannot import what it was not given (host:fs, log without the grant), abusive modules (pointers outside memory, invalid UTF-8, misaligned lists, a lying allocator, huge lists, bad booleans) end as `Abi` failures, load-time checks, wire argument checks.
* `oxiscript-cli/tests/capsule_8capsule.rs`: the C example end to end (crash survived, restart, fuel stop), generated files current, `OXS-E0440` on `check` and `run`, `E0441/E0442`, explain texts, a capsule with default limits exhausting its fuel while the program survives.

## Not done (open)

* **Component Model binary encoding** (a `.wasm` component with embedded WIT, `wasm-tools component new`): the module here is a core module and the `.wit` file is separate. Adapting a component would mean a component parser and the full canonical-ABI type set (`char`, `tuple`, `flags`, resources).
* **Capsules on isolates and channels** (exchange blocks, Kahn rules, async calls): this slice keeps the host independent (separate `Store`, copied byte buffers) so it can sit on the isolates of 8.4a/8.4 after T3 lands; the call is synchronous and blocks the caller's turn for at most the capsule's time limit.
* **Capabilities for capsules beyond `log`**, capsule-to-capsule calls, shared memory (never planned).
* **Interpreters inside a capsule** (Lua, QuickJS, MicroPython) and **host virtual machines**: later steps of the roadmap order.
* **Automatic placement of crates with `unsafe` into capsules** (T6's audit decides; this slice only provides the capsule host).
* Determinism: a capsule's module is deterministic only if its code is; the capsule has no clock, but the wall-clock limit is not deterministic.
* Native (`oxi-native`/w2c2) and browser hosts do not run capsules; only `oxi run` registers them. `oxi test` laws do not.
* Accounting: the capsule's fuel is its own wasmi meter and is not converted into the program's fuel units (D-48/D-54 calibration is not done); the program is not charged for capsule work beyond the flat host-call fuel.

## Separating the sandbox from the capsule (owner decisions D-62, D-63)

One sandbox serves isolates and capsules, so the code is split to be movable onto the isolate of stage 8.4 step A:

* **Sandbox (to be replaced by the isolate):** `oxiscript-capsule/src/sandbox.rs` parts `engine_config`, `Ctx` (limiter), `instantiate` (own store, memory cap, fuel), `invoke` (fuel slices and the wall clock), `LowerCx`/`Lower` (memory access for placing arguments), restart. These are generic to "run foreign Wasm with limits".
* **Capsule-specific (stays):** `wit.rs` (WIT subset parser), `abi.rs` (canonical ABI lowering and lifting), `wire.rs`, `bindgen.rs` (OxiScript types), `provider.rs` (the call adapter: message in, wait, message out, failure mapped to `Err(CapsuleFailed)`), the capsule limits config and `[capsules]` in `oxi.toml`, and the import whitelist (only `log` is granted).
* Supervision is by the caller: a failure is `Err(CapsuleFailed)` and the program decides to restart or stop. A capsule is called like a function (the adapter is synchronous message plus wait). Component Model resources and hibernation of a whole capsule are later parts.

## TODO: move the capsule sandbox onto the isolate (D-63, one sandbox)

Decided by the owner (D-63): one sandbox for isolates and capsules. Status after the wave merge: **not done on purpose**; the capsule sandbox (`oxiscript-capsule/src/sandbox.rs`) still builds its own wasmi `Store` per capsule, because the isolate (`oxiscript-runtime/src/iso/`, T3) is a `Runtime` driven by the callback protocol with `host:tx` / `host:rx` capabilities, while a capsule is a plain core module called synchronously through the canonical ABI. The move, in order:

1. Give `iso::Network` an entry kind "foreign module" (no `oxi_init`, no `iso_result`; exports are called by name), so a capsule is an `EntryDef` run under the isolate's `Limits` (fuel per call, memory, wall clock), cancellation and `OXS-E0880` accounting.
2. Replace `sandbox::{engine_config, Ctx, instantiate, invoke}` by that entry; keep `LowerCx` / `Lower` (argument placement) as an adapter over the isolate's memory.
3. Carry a call as a channel message (request block in, reply block out) so a capsule call becomes awaitable (A4 `async` host operations) and `ParExecutor` can run capsules on other threads.
4. Capabilities for a capsule go through the same capability grant as an isolate (D-64), replacing the `log`-only import set.
5. Keep every test of `tests/sandbox.rs` unchanged as the acceptance gate (trap isolation and restart, fuel, memory, time, abusive modules end as `Abi` failures).

Open question for that step: fuel of a capsule in the common units (D-63) needs the calibration of 8.2b slice 2 first.
