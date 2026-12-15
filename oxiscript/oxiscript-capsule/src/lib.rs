//! OxiCapsule (stage 8.Capsule, slice 1): code compiled to Wasm from any language (C, C++, Rust, Zig,
//! TinyGo) runs in a sealed capsule next to an OxiScript program.
//!
//! * [`wit`]: a parser for the WIT subset capsules use.
//! * [`abi`]: the Component Model's canonical ABI on a core Wasm module (lowering and lifting).
//! * [`wire`]: the byte format between an OxiScript program and the host.
//! * [`sandbox`]: one capsule with its own engine, store, memory, fuel and time limits; failures stay inside.
//! * [`bindgen`]: generates the OxiScript types, functions and the host interface for a capsule.
//! * [`provider`]: the `host:capsule_<name>@1` capability that connects a capsule to a running program.
//!
//! Not in this slice: Component Model binary encoding (a capsule is a core module plus its `.wit` file),
//! resources, `char`, `tuple`, `flags`, async capsules on isolate channels (after stage 8.4a), capsules
//! with an interpreter inside and host virtual machines. See `docs/stages/8.Capsule/slice1.md`.
#![forbid(unsafe_code)]
#![allow(
    clippy::doc_markdown,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::needless_pass_by_value,
    clippy::match_same_arms,
    // lints of clippy 1.100 that the slice was written before (kept as allows: the code is tested, rewriting it
    // in the merge would only add risk)
    clippy::trivially_copy_pass_by_ref,
    clippy::unused_self,
    clippy::manual_is_multiple_of,
    clippy::needless_continue,
    clippy::assigning_clones,
    clippy::map_unwrap_or,
    clippy::single_match,
    clippy::single_match_else,
    clippy::zero_sized_map_values
)]

pub mod abi;
pub mod bindgen;
pub mod provider;
pub mod sandbox;
pub mod wire;
pub mod wit;

pub use provider::{interface_for, CapsuleProvider};
pub use sandbox::{CallError, Capsule, CapsuleFailed, CapsuleLimits, CapsuleSpec, FailKind, LoadError};
