//! OxiScript native build path, stage 8.2b: a `.wasm` module (with the linked runtime) goes
//! through w2c2 to C, through the system C compiler to an executable that links the Rust host
//! library (`oxiscript-native-host`), and runs the same programs as wasmi with the same transcript.
//!
//! Per owner decision D-50, native fuel metering (`BuildOptions::fuel`, `--fuel-mode on|off`) is
//! opt-in and defaults to `off`:
//! * `fuel: off` (default): uninstrumented native code at full speed; wall-clock timeout (default
//!   60 s), linear-memory ceiling, and OS C-stack guard (exit 125) remain active; `@limits` fuel
//!   requests emit `warning[OXS-W0431]: fuel not enforced in this native build`.
//! * `fuel: on` (required for hosting and untrusted native code): D-48 in-module `oxi_budget` and
//!   512-frame `oxi_depth` metering verified via `oxiscript_wasm::meter::verify`, `@limits`
//!   enforcement, and exact 1:1 fuel parity with `wasmi` running the same metered module (`--diff`); `oxi run`
//!   counts `wasmi`'s own units since 0.0.76, so its numbers differ until per-target calibration (D-48/D-54). See `docs/stages/8.2b/implementation-slice2.md`.

#![allow(clippy::format_collect, clippy::match_same_arms, clippy::implicit_clone, clippy::map_unwrap_or, clippy::case_sensitive_file_extension_comparisons, clippy::redundant_closure_for_method_calls, clippy::used_underscore_binding, clippy::doc_markdown, clippy::needless_pass_by_value, clippy::must_use_candidate, clippy::missing_panics_doc, clippy::missing_errors_doc, clippy::similar_names, clippy::cast_possible_truncation, clippy::cast_possible_wrap, clippy::cast_sign_loss, clippy::too_many_lines)]

pub mod glue;
pub mod inspect;
pub mod micro;
pub mod run;
pub mod tool;

pub use micro::{build_micro, micro_provided_interfaces, MicroApp, MicroOptions};
pub use run::{compare, forward_signal, run_native, run_reference, Arg, Call, NativeRun, Script};
pub use tool::{build_exe, BuildOptions, NativeExe, Toolchain};
