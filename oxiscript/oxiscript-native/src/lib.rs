//! OxiScript native build path, stage 8.2b slice 1: a `.wasm` module (with the linked runtime) goes
//! through w2c2 to C, through the system C compiler to an executable that links the Rust host
//! library (`oxiscript-native-host`), and runs the same programs as wasmi with the same transcript.
//!
//! Slice 1 has no fuel: a runaway loop is stopped by a wall-clock timeout only (roadmap R3-166 for
//! compiler budget checks). See `docs/stages/8.2b/implementation-slice1.md`.

#![allow(clippy::format_collect, clippy::match_same_arms, clippy::implicit_clone, clippy::map_unwrap_or, clippy::case_sensitive_file_extension_comparisons, clippy::redundant_closure_for_method_calls, clippy::used_underscore_binding, clippy::doc_markdown, clippy::needless_pass_by_value, clippy::must_use_candidate, clippy::missing_panics_doc, clippy::missing_errors_doc, clippy::similar_names, clippy::cast_possible_truncation, clippy::cast_possible_wrap, clippy::cast_sign_loss, clippy::too_many_lines)]

pub mod glue;
pub mod inspect;
pub mod run;
pub mod tool;

pub use run::{compare, run_native, run_reference, Arg, Call, NativeRun, Script};
pub use tool::{build_exe, BuildOptions, NativeExe, Toolchain};
