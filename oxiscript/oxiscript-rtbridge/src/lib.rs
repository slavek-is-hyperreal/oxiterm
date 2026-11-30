//! OxiScript runtime plus linked Rust libraries (stage 8.N, slice 1).
//!
//! This crate is the **guest side** of `import { f } from "rust:<crate>"`. Built for
//! `wasm32-unknown-unknown` as a `cdylib` it is the memory runtime (`oxiscript-rc`, which
//! provides every ABI export, the allocator and the panic handler) **plus** the bindings of
//! the selected Rust crates, in one Wasm module. `oxiscript-wasm` links the compiled program
//! with that module exactly as it links the plain runtime (8.M-link): the bindings are
//! reached through the same `oxi:rt` import mechanism and none of them is exported by the
//! final module. See `docs/stages/8.N/implementation-slice1.md`.
//!
//! # Binding format (slice 1, hand-written "oxi-bindgen-lite")
//!
//! One binding = three small things that must agree (a test checks it):
//!
//! 1. a pure Rust function over Rust types (`miniz::zlib_compress(&[u8], i32) -> Vec<u8>`),
//!    which is also what the native differential tests call;
//! 2. an `extern "C"` export `oxb_<crate>_<fn>` (wasm32 only) generated from a signature
//!    by [`bind!`](crate::bind): numbers are plain Wasm values, `string`/`u8[]` arrive as
//!    `(ptr, len)` pointing at the program's own bytes (borrowed, never freed here), the
//!    result is one `i32` following the *result protocol* below;
//! 3. the bundled OxiScript shim `oxiscript/oxiscript-check/rustlib/<crate>.oxs` which
//!    declares the export with `@extern("oxb_<crate>_<fn>")` and wraps it in the
//!    `Result<T, string>` the program sees.
//!
//! # Result protocol
//!
//! A binding returns an `i32` `r`. `r >= 0`: success; for bindings that produce bytes `r` is
//! their length and the bytes are *pending* (kept in this module) until the shim calls
//! `oxb_take(out_ptr, out_len)` with a buffer of exactly `r` bytes it allocated in
//! OxiScript; a scalar result (for example a bool) is `r` itself and nothing is pending.
//! `r == NONE` (`i32::MIN`): "no value" (`T | null`). Any other `r < 0`: error, the UTF-8
//! message of length `-(r + 1)` is pending and fetched the same way. Pending bytes never
//! survive past `oxb_take` and never accumulate: the next result replaces them.
//!
//! # Allocator
//!
//! `#[global_allocator]` is [`glue::OxiAlloc`], which calls the runtime's own
//! `oxi_alloc_bytes` / `oxi_free_bytes`: one heap, one allocator (no `dlmalloc` of Rust's
//! `std`: this crate and every bridged crate are `no_std` + `alloc`, a `std` dependency would
//! clash with the runtime's `#[panic_handler]` at link time).
//!
//! # Panics
//!
//! The runtime's `#[panic_handler]` stores trap kind 10 (`panic`) in `oxi_trap_kind` and
//! executes `unreachable`: a Rust panic anywhere in a bridged crate is a deterministic trap
//! of the instance with that reason, never undefined behaviour.
#![cfg_attr(target_arch = "wasm32", no_std)]
#![allow(
    clippy::missing_safety_doc,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

extern crate alloc;
// Keep the runtime linked: its `#[no_mangle]` exports are the ABI of the module.
#[allow(unused_extern_crates)]
extern crate oxiscript_rc;

pub mod glue;

#[cfg(feature = "json")]
pub mod json;
#[cfg(feature = "miniz")]
pub mod miniz;
#[cfg(feature = "regex")]
pub mod rx;

#[cfg(feature = "selftest")]
pub mod selftest;

/// Result code for "no value".
pub const NONE: i32 = i32::MIN;
