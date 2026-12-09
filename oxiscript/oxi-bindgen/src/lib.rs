//! PyO3-style proc-macro bindings and Wasm ABI runtime glue for OxiScript (`rust:*`).
//!
//! # Borrow safety across OxiScript callbacks
//!
//! Views into OxiScript linear memory ([`OxiStr`], [`OxiBytes`], [`OxiSlice`]) borrow
//! `&'a Oxi<'_>`, whereas calling back into an OxiScript closure ([`OxiFn::call`])
//! requires `&mut Oxi<'_>`. Rust's borrow checker therefore rejects holding any
//! borrowed view across a callback invocation (where OxiScript code could allocate,
//! mutate, or collect cycles).

#![allow(
    clippy::doc_markdown,
    clippy::missing_safety_doc,
    clippy::cast_possible_wrap,
    clippy::single_match_else,
    clippy::match_wild_err_arm,
    clippy::manual_assert,
    clippy::elidable_lifetime_names,
    clippy::type_complexity,
    clippy::items_after_statements
)]
#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

pub use oxi_bindgen_macros::{export, module};

#[cfg(feature = "schema")]
pub use oxi_bindgen_schema as schema;

#[doc(hidden)]
pub mod __private {
    pub use alloc::string::String;
    pub use alloc::vec::Vec;
}

pub mod alloc_glue;
pub mod callback;
pub mod cap;
pub mod handle;
pub mod meta;
pub mod rt;
pub mod wire;

pub use alloc_glue::OxiAlloc;
pub use callback::OxiFn;
pub use cap::{Oxi, OxiBytes, OxiSlice, OxiStr};
pub use handle::{HandleTable, OxiHandle};
pub use wire::{OxiWire, WireReader, WireWriter};
