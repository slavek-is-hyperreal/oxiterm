//! OxiScript memory runtime (Phase 8, slice 8.M): reference counting with a
//! cycle collector, the allocator, and the strings/arrays support functions of
//! the runtime export table (`docs/oxiscript/abi.md`).
//!
//! # Shape of the crate
//!
//! * [`rt`]: the algorithms (`Rt<H: Heap>`): allocation, retain/release with
//!   sticky counts, the recursion-free destruction queue, Bacon-Rajan trial
//!   deletion with a work limit, `clone`, arrays, strings.
//! * [`heap`]: the memory abstraction `Rt` is generic over.
//! * `wasm` (wasm32 only): the guest build. `#![no_std]`, raw linear memory,
//!   **dlmalloc** (MIT OR Apache-2.0, the allocator Rust's own wasm32 std
//!   uses) as the block allocator under our object header, `#[no_mangle]`
//!   exports with the exact names and signatures of `exports::EXPORTS`.
//! * `sim` (native only): a checked arena heap (also dlmalloc) so the same
//!   algorithms are unit-tested and fuzzed natively with use-after-free,
//!   double-free and out-of-bounds detection.
//!
//! # Linking model (what 8.G / 8.R must know)
//!
//! The ABI says one module = compiler output statically linked with this
//! runtime. Stable Rust cannot define or write an arbitrary Wasm *global*, so:
//!
//! * `oxi_scratch_ptr`: the exported static *is* the 4096-byte scratch buffer,
//!   so the exported global's value (an address) is exactly the ABI value.
//! * `oxi_scratch_cap`: not a global here; function `oxi_rt_scratch_cap()`
//!   returns it and the linker materialises the global (value 4096).
//! * `oxi_trap_kind`: `oxi_trap` and all runtime-raised traps call the imported
//!   function `("oxi:rt", "oxi_set_trap")(kind: i32)` before `unreachable`; the
//!   linker resolves it to a compiler-generated helper that writes the single
//!   exported mutable global `oxi_trap_kind`.
//! * `oxi_typedesc_base/count` and heap ownership: the generated `oxi_init`
//!   calls `oxi_rt_init(base, count, heap_base)` before anything else, passing
//!   the 8-aligned end of the compiler's static data so the allocator starts
//!   there (0 keeps the runtime's default `__heap_base`).
//!
//! # Extension exports (internal/diagnostic, not exported in final linked modules)
//!
//! `oxi_rt_scratch_cap() -> i32`,
//! `oxi_gc_step(budget) -> i32` (bits: 1 more work, 2 deferred candidates need
//! a full `oxi_collect_cycles` or a bigger budget; `budget == 0` does nothing
//! and returns 0), `oxi_gc_stat(key) -> i32`, `oxi_gc_config(key, value)`.
//!
//! Extension trap codes (outside `TrapKind`'s range 1..=10; proposed for
//! `trap.rs`): 64 = `oxi_rt_init` rejected the type descriptor table
//! (`bad_typedesc`), 65 = debug builds only: release/retain of a pointer that
//! is not a live object (`stale_object`).
//!
//! # Host protocol: when and how long
//!
//! The host may call `oxi_gc_step` or `oxi_collect_cycles` between *any* two
//! guest calls (never from inside a host import, per the no-re-entrancy rule).
//! The runtime keeps no state across a guest call that a collection could
//! invalidate: owned values hold counts, and trial deletion only frees objects
//! no count reaches. `oxi_gc_step(budget)` does O(`budget`) work per call (plus
//! at most one record's pointer count, because a record is destroyed
//! atomically). Measured natively (x86-64, 2-cycle garbage): mean about 0.09 us per
//! unit, p99 about 8x the mean, worst observed step 4 ms at budget 1_000 and 7 ms
//! at 10_000 (an aborted trial costs mark + undo, and allocator/page-fault
//! outliers show up): treat the budget as a bound on *work*, not a latency
//! promise, and size it from the target's own measurement. Loop
//! `while step(b) & 1 {}` only with `b > 0`. A candidate whose mark phase exceeds the budget is
//! deferred (bit 2) and skipped by later steps with the same or a smaller
//! budget, so it costs one unit per step until `oxi_collect_cycles` (unbounded,
//! call it when idle) or a larger budget examines it.
//!
//! # Memory limits
//!
//! The guest never sees a limit: `memory.grow` failure makes dlmalloc return
//! null, the runtime drains its destruction queue, retries, then traps
//! `OutOfMemory`. The *host* must therefore configure the limit; under wasmi's
//! defaults a 2 GiB `oxi_alloc_bytes` succeeds. `oxiscript-runtime` should set a
//! store limiter (`memory_size`, pages) per instance; dlmalloc grows in whole
//! pages and keeps free space, so leave headroom of a few pages above the
//! program's peak, and note that debug builds additionally keep a live-object
//! bitmap (1 bit per 8 bytes of address space) and can hit the limit sooner than
//! release builds. The pages-limit and `oxi_gc_stat(4)` (internal vector bytes)
//! together bound the runtime's own overhead.
//!
//! # Semantics beyond the ABI text
//!
//! * `release` to zero never recurses: the object joins an intrusive queue (its
//!   rc word is the link) and every `release`/`alloc` call drains at most
//!   `drain_budget` (default 256) work units; an array is resumable per
//!   element. `oxi_live_*` and `oxi_collect_cycles` drain completely.
//! * Trial deletion never runs inside `alloc`/`release`. `oxi_collect_cycles`
//!   is unbounded; `oxi_gc_step(budget)` is the bounded form (see `rt`).
//! * Colours 5 (PENDING) and 6 (ZOMBIE) are runtime-internal and appear only
//!   on dead objects.
//! * `oxi_alloc_bytes(0)` returns 0 and `oxi_free_bytes(0, _)` is a no-op.
//!
//! # What IR pass 8.L may elide (ir.md section 4) and what is guaranteed
//!
//! The runtime treats `retain`/`release` as exact, independent operations, so
//! any pair removal that keeps every object's count correct at every call
//! boundary is sound:
//!
//! * `retain x ... release x` with no `call`, `call_closure`, host call,
//!   `setfield`, `array.set`, `array.push`, `global.set`, `clone` or
//!   `release` of a possible alias between them: removable (nothing can drop
//!   the other reference meanwhile).
//! * Owned-to-borrowed handoff: passing an owned value to a borrowed
//!   parameter and releasing it afterwards may be replaced by letting the
//!   callee borrow and releasing once; the runtime only sees the final count.
//! * `clone` becomes in-place mutation only when `oxi_is_unique` is proven
//!   (rc == 1 and not sticky). A sticky object is *never* unique, so a
//!   saturated count degrades to copying, never to aliasing.
//! * Borrowed (`c = 0`) values: the runtime gives them no protection. A borrow
//!   loaded from a global/field/array element/closure environment dies when
//!   the container drops its reference, which any call or store may do; it
//!   must be `retain`ed first. Borrows from parameters stay valid for the whole
//!   call. An owned value (`c >= 1`) is protected exactly until its own release.
//! * Retain of `null` and of sticky objects is a no-op, so elision need not
//!   special-case them. **Release builds do not detect double release or
//!   release of non-objects**: a stale `release` reads whatever the allocator
//!   left in the freed header (dlmalloc's free-list words), may corrupt the
//!   allocator and usually ends in a trap; corruption stays inside the sandbox.
//!   Debug builds keep a bitmap of live object starts (one bit per 8-byte
//!   granule; statics below every heap allocation must be sticky) and trap
//!   `stale_object` (65) on retain/release of anything else; the checked native
//!   heap (`sim`) panics on any such access. The defence for shipped code is the
//!   RC-balance checker in 8.L: the compiler must emit balanced code.
//! * A retained object is recoloured black (not a candidate), so
//!   `retain`/`release` pairs elided around a still-live object cost the
//!   collector nothing; conversely, every *non-final* release of a cyclic
//!   type buffers a candidate, so removing such releases is the elision pass's
//!   main lever against collector load. Types marked `#acyclic` never buffer.
#![cfg_attr(all(target_arch = "wasm32", not(feature = "no-panic-handler")), no_std)]
#![allow(
    clippy::missing_safety_doc,
    // low-level pointer code: single-letter names (p, c, n, m, s) are the idiom here,
    // casts between u32 addresses/lengths are range-checked by the ABI
    clippy::many_single_char_names,
    clippy::too_many_lines,
    clippy::doc_markdown,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_lossless,
    clippy::similar_names,
    clippy::match_same_arms,
    clippy::must_use_candidate,
    clippy::missing_panics_doc,
    clippy::module_name_repetitions,
    clippy::needless_pass_by_value,
    clippy::struct_field_names,
    clippy::items_after_statements,
    clippy::should_implement_trait,
    clippy::inline_always,
    clippy::struct_excessive_bools
)]

pub mod heap;
pub mod rt;
pub mod sched;

#[cfg(target_arch = "wasm32")]
mod wasm;

#[cfg(not(target_arch = "wasm32"))]
pub mod sim;
#[cfg(not(target_arch = "wasm32"))]
pub mod testkit;

/// Extension exports provided by this runtime beyond `exports::EXPORTS`:
/// `(name, params, results)` with `i32` for every value.
pub const EXTENSION_EXPORTS: &[(&str, usize, usize)] = &[
    ("oxi_rt_scratch_cap", 0, 1),
    ("oxi_gc_step", 1, 1),
    ("oxi_gc_stat", 1, 1),
    ("oxi_gc_config", 2, 0),
];

/// Scheduler exports provided by this runtime for stage 8.4a (`oxi_sched_*`):
/// `(name, i32_or_i64_params, results)` checked separately from ABI 1.0 `EXPORTS`
/// so scheduler-free modules remain byte-identical.
pub const SCHED_EXPORTS: &[&str] = &[
    "oxi_sched_spawn",
    "oxi_sched_wake",
    "oxi_sched_cancel",
    "oxi_sched_cur_id",
    "oxi_sched_cur_gen",
    "oxi_sched_live_tasks",
    "oxi_sched_ready_count",
    "oxi_sched_drain",
    "oxi_sched_deinit",
];
