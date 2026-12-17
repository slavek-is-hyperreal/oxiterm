//! OxiIR -> Core WebAssembly code generator (Phase 8, slice 8.G).
//!
//! [`compile`] verifies the IR (with the trusted [`VerifyOptions`] and the
//! typed host boundary against the granted IDL interfaces), lowers it to Core
//! Wasm restricted to exactly the ABI feature set ([`allowed_features`]),
//! and validates its own output with `wasmparser`.
//!
//! Control flow is structured with the "Beyond Relooper" algorithm (reverse
//! postorder + dominators; irreducible CFGs are rejected with
//! [`E_IRREDUCIBLE`]). Every SSA value lives in a Wasm local; block parameters
//! are locals assigned from the operand stack (a parallel move). Compiler
//! raised traps are `global.set $oxi_trap_kind; unreachable`.
//!
//! Spec: `docs/oxiscript/{ir,abi,contracts}.md`.
#![forbid(unsafe_code)]
#![allow(
    clippy::doc_markdown,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::similar_names,
    clippy::many_single_char_names,
    clippy::wildcard_imports,
    clippy::match_same_arms,
    clippy::too_many_arguments,
    clippy::needless_pass_by_value,
    clippy::unnested_or_patterns,
    clippy::unnecessary_wraps,
    clippy::assigning_clones,
    clippy::elidable_lifetime_names,
    clippy::explicit_counter_loop,
    clippy::single_match_else,
    clippy::if_not_else,
    clippy::zero_sized_map_values,
    clippy::manual_is_multiple_of,
    clippy::needless_for_each,
    clippy::struct_excessive_bools,
    clippy::match_wildcard_for_single_variants,
    clippy::semicolon_if_nothing_returned,
    clippy::unreadable_literal,
    clippy::items_after_statements,
    clippy::manual_let_else,
    clippy::redundant_closure_for_method_calls,
    clippy::needless_range_loop,
    clippy::ptr_arg,
    clippy::type_complexity,
    clippy::inline_always,
    clippy::cast_lossless,
    clippy::uninlined_format_args,
    clippy::collapsible_else_if,
    clippy::single_match,
    clippy::bool_to_int_with_if,
    clippy::implicit_hasher,
    clippy::must_use_candidate,
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    clippy::return_self_not_must_use
)]

pub mod cost;
#[doc(hidden)]
pub mod alpha;
mod body;
mod cx;
pub mod erase;
#[cfg(feature = "ir2-diff")]
mod diffrec;
#[doc(hidden)]
pub mod frame;
mod func;
mod helpers;
mod link;
mod localalloc;
pub mod meter;
mod modlayout;
pub mod origin;
mod peephole;
mod place;
mod slotgen;
mod stubrt;
mod target;
mod wrap;

use oxiscript_abi::idl::Interface;
use oxiscript_abi::manifest::Need;
pub use oxiscript_abi::target::{Feature, Target};
use oxiscript_ir::{Module, VerifyOptions};
use std::fmt;
use wasmparser::{Validator, WasmFeatures};

pub use cx::RT_MODULE;

/// Codegen diagnostic codes (appended to `oxiscript-abi/registry/codes.txt`).
pub const E_IRREDUCIBLE: &str = "OXS-E0600";
pub const E_UNSUPPORTED: &str = "OXS-E0601";
pub const E_VERIFY: &str = "OXS-E0602";
pub const E_LIMIT: &str = "OXS-E0603";
pub const E_CONFIG: &str = "OXS-E0604";
/// A bridge import of a Rust crate the caller did not opt in to (8.N slice 2; the checker's refusal, one level down).
pub const E_RUST_OPT_IN: &str = "OXS-E0412";
/// A function whose frame (params + results + locals + deepest operand stack) is above the host limit
/// ([`oxiscript_abi::exports::MAX_FRAME_VALUES`]); the loader of `oxiscript-runtime` refuses the same module.
pub const E_FRAME: &str = "OXS-E0434";
pub const I_INTERNAL: &str = "OXS-I0002";

/// Wasm/host limits checked up front so the answer is a diagnostic, not an
/// `I0002` "invalid module": wasmparser's locals and body size limits and the
/// strict engine limits `oxiscript-runtime` applies (parameters, results,
/// functions, globals).
/// Measured: the strict wasmi engine traps StackOverflow on every call of a
/// function with >= ~17000 values and rejects >= ~32000 at load; 12000 leaves margin
/// for codegen temporaries.
pub(crate) const LIMIT_LOCALS: usize = 12_000;
pub(crate) const LIMIT_BODY_BYTES: usize = 7_000_000;
pub(crate) const LIMIT_PARAMS: usize = 32;
pub(crate) const LIMIT_FUNCS: usize = 10_000;
pub(crate) const LIMIT_GLOBALS: usize = 1_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: &'static str,
    pub message: String,
    pub func: Option<String>,
}

impl Diagnostic {
    pub(crate) fn new(code: &'static str, message: impl Into<String>, func: Option<String>) -> Self {
        Diagnostic {
            code,
            message: message.into(),
            func,
        }
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.func {
            Some(n) => write!(f, "{}: @{n}: {}", self.code, self.message),
            None => write!(f, "{}: {}", self.code, self.message),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostics(pub Vec<Diagnostic>);

impl fmt::Display for Diagnostics {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, d) in self.0.iter().enumerate() {
            if i > 0 {
                writeln!(f)?;
            }
            write!(f, "{d}")?;
        }
        Ok(())
    }
}

impl std::error::Error for Diagnostics {}

/// Where the runtime-support functions (`oxi_alloc`, `oxi_retain`, ...) come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeMode {
    /// Statically link the real `oxiscript-rc` memory runtime (reference
    /// counting, deferred destruction, cycle collector, `oxi_str_from_f64`)
    /// into one self-contained Core Wasm module.
    Linked,
    /// Embed the **test stub** runtime (bump allocator, exact counts, no cycle
    /// collector, no `f64 -> string`): small and fast for compiler unit tests.
    Stub,
    /// Import the runtime functions from the Wasm module [`RT_MODULE`]
    /// (`oxi:rt`), field = ABI export name (including `oxi_rt_init(i32, i32, i32)`).
    /// Useful for inspecting compiler-only golden dumps; not loadable on its own.
    Import,
}

#[derive(Clone, Debug)]
pub struct CompileOptions {
    /// Record the IR origins of the emitted code (`Output::origins`, [`origin`], for 8.Direct and the tests): one more pass
    /// over every function body, so off by default.
    pub record_origins: bool,
    /// Granted host interfaces (typed-boundary check and callback trampolines).
    pub interfaces: Vec<Interface>,
    /// Manifest `needs` in `oxi_init` parameter order. `None`: derived from the
    /// module's imports in order of first use.
    pub needs: Option<Vec<Need>>,
    /// Trusted verification options (only the toolchain sets these).
    pub verify: VerifyOptions,
    pub runtime: RuntimeMode,
    /// Validate the output with `wasmparser` and the exact ABI feature set.
    pub validate_output: bool,
    /// Trusted toolchain/test option: allow exports whose parameters or results
    /// are raw managed references (`ref T`, `[T]`, `str?`, closures, `ptr`) or a
    /// `str`/`[u8]` result. ABI 1.0 (abi.md 3.1/5.1) only lets the host see
    /// scalars and `str`/`[u8]` parameters, so the default rejects them (E0601).
    pub allow_raw_exports: bool,
    /// Compilation target: which Wasm features the output may use (and the
    /// validator allows). No code path emits a non-Device feature today, so
    /// every target yields the same code; only the manifest differs.
    pub target: Target,
    /// When `runtime == RuntimeMode::Linked`, link the debug build of `oxiscript-rc`
    /// (with `stale_object` trap 65 and freed-memory poisoning). Requires the
    /// `debug-runtime` Cargo feature of `oxiscript-wasm`.
    pub debug_runtime: bool,
    /// Code generator optimisation level (stage 8.Perf): 0 = the straightforward emission
    /// (reference for differential tests), 1 = local-variable peephole on every function body.
    pub opt: u8,
    /// The bundled Rust crates (`regex`, `json`, `miniz`: names without `rust:`) the program may link (8.N slice 2).
    /// Also permits `"inline"` or local crate paths (`"./crates/<name>"`).
    /// Default empty: an `oxb_*` import of a crate not listed is refused with `OXS-E0412`, whatever the
    /// checker said (the IR text path has no checker). `oxb_take` needs at least one crate.
    pub rust_crates: Vec<String>,
    /// Custom compiled 8.N user Rust runtime (`local` / `inline` crates) produced by the
    /// trusted toolchain (`oxiscript-cli`). When set and the program imports `oxb_*`,
    /// [`RuntimeMode::Linked`] links `wasm` instead of the embedded bridge blob.
    pub custom_runtime: Option<CustomRuntime>,
    /// The program's resource request (stage 8.Lim): written to the manifest as a `limits` line.
    /// `None` writes nothing, so the manifest of a program without a request is unchanged.
    pub limits: Option<oxiscript_abi::limits::LimitsRequest>,
    /// Instrument generated Wasm basic blocks with in-module fuel accounting (`oxi_budget`,
    /// `oxi_depth`, `oxi_unlimited`, stage 8.2b part 2, D-48). Default `false` (interpreter
    /// hosts use `wasmi`'s native fuel counter directly; `oxi-native --fuel-mode on`,
    /// `BuildOptions::hosting()`, and D-48 parity tests enable it explicitly).
    pub instrument_fuel: bool,
    /// Share Wasm locals between values whose live ranges are disjoint (default `true`; F1). `false` keeps one local
    /// per remaining value: only for differential tests (same results, same fuel, bigger frames).
    #[doc(hidden)]
    pub reuse_locals: bool,
    /// Which code generation pipeline: `V2` (default, stage 8.IR2 slice S3: placement and slot assignment on the
    /// emission profile, liveness, `slotcheck`) or `V1` (the byte peephole and `localalloc`, kept until the end of
    /// 8.IR2 as the reference of the differential harness).
    #[doc(hidden)]
    pub pipeline: Pipeline,
}

/// The code generation pipeline (see [`CompileOptions::pipeline`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Pipeline {
    V1,
    #[default]
    V2,
}

/// Compiled 8.N user Rust runtime (`oxiscript-rc` + `oxiscript-rtbridge` + opted-in local/inline crates)
/// supplied to [`CompileOptions::custom_runtime`] for linking via [`RuntimeMode::Linked`].
#[derive(Clone, Debug)]
pub struct CustomRuntime {
    /// Compiled `wasm32-unknown-unknown` cdylib runtime + bridge + user Rust exports.
    pub wasm: Vec<u8>,
    /// Allowed `oxb_u_*` bridge exports provided by `wasm`:
    /// `(export_symbol, expected_ir_sig, owner_crate_id)`.
    pub exports: Vec<(String, oxiscript_ir::Sig, String)>,
}

impl Default for CompileOptions {
    fn default() -> Self {
        CompileOptions {
            interfaces: Vec::new(),
            needs: None,
            verify: VerifyOptions::default(),
            runtime: RuntimeMode::Stub,
            validate_output: true,
            allow_raw_exports: false,
            target: Target::Device,
            debug_runtime: false,
            opt: std::env::var("OXI_OPT").ok().and_then(|v| v.parse().ok()).unwrap_or(0),
            rust_crates: Vec::new(),
            custom_runtime: None,
            limits: None,
            instrument_fuel: false,
            reuse_locals: true,
            pipeline: Pipeline::V2,
            record_origins: false,
        }
    }
}

/// Statistics of one compilation.
#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub functions: usize,
    pub bytes: usize,
    pub static_end: u32,
    pub placement: PlacementStats,
}

/// What the placement of values (`place_wasm`, stage 8.IR2 slices S2 and S3) did to the functions of one compilation.
/// Every function lands in exactly one of `placed`, `not_placed`, `fell_back`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlacementStats {
    /// emitted from the placement of the model (opt >= 1)
    pub placed: u64,
    /// opt 0: no placement is asked for, every value keeps its slot
    pub not_placed: u64,
    /// the emitting pass did not follow the model (a decision could not be carried out): this function was emitted
    /// with no placement, which is correct and only costs instructions
    pub fell_back: u64,
    /// locals the model could not decide as a whole (left as plain slots), summed over the functions
    pub frozen_locals: u64,
    /// rounds of the placement rules, summed over the functions
    pub rounds: u64,
}

pub struct Output {
    pub wasm: Vec<u8>,
    pub stats: Stats,
    /// IR origins of the bytes of every program function (v2 pipeline), see [`origin`].
    pub origins: Vec<origin::FuncOrigins>,
}

/// The exact Core Wasm feature set of ABI 1.0: MVP, multi-value, bulk memory,
/// sign extension, mutable globals. Everything else (`trunc_sat`, reference
/// types, tail calls, SIMD, multi-memory, memory64, ...) is off.
pub fn allowed_features() -> WasmFeatures {
    features_for(Target::Device)
}

/// The Wasm feature set of a compilation target (docs/oxiscript/abi.md 3.6).
/// Web adds SIMD128, exception handling with `exnref` (which needs the
/// reference-types *type* machinery; the generator emits no table or
/// reference instructions), tail calls and extended constants; Server adds
/// memory64 (declarable, but ABI 1.0 and the engine do not run it yet). GC, relaxed-simd and threads are in no target.
pub fn features_for(target: Target) -> WasmFeatures {
    let mut f = WasmFeatures::WASM1
        | WasmFeatures::MULTI_VALUE
        | WasmFeatures::BULK_MEMORY
        | WasmFeatures::SIGN_EXTENSION;
    for x in target.features() {
        f |= match x {
            Feature::Simd128 => WasmFeatures::SIMD,
            Feature::Exceptions => WasmFeatures::EXCEPTIONS | WasmFeatures::REFERENCE_TYPES,
            Feature::TailCall => WasmFeatures::TAIL_CALL,
            Feature::ExtendedConst => WasmFeatures::EXTENDED_CONST,
            Feature::Memory64 => WasmFeatures::MEMORY64,
        };
    }
    f
}

/// Validate `wasm` against [`allowed_features`] (the Device set).
pub fn validate(wasm: &[u8]) -> Result<(), String> {
    validate_for(wasm, Target::Device)
}

/// Validate `wasm` against the feature set of `target`.
pub fn validate_for(wasm: &[u8], target: Target) -> Result<(), String> {
    Validator::new_with_features(features_for(target))
        .validate_all(wasm)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Compile a module to Core Wasm bytes.
pub fn compile(module: &Module, opts: &CompileOptions) -> Result<Vec<u8>, Diagnostics> {
    compile_with_stats(module, opts).map(|o| o.wasm)
}

pub fn compile_with_stats(module: &Module, opts: &CompileOptions) -> Result<Output, Diagnostics> {
    // capability types are verified on the module as given and erased before layout (stage 8.IR2, S1)
    let erased = erase::erase_caps(module);
    let r = compile_with_stats_inner(module, &erased, opts);
    #[cfg(feature = "ir2-diff")]
    diffrec::record(&erased, opts, &r);
    r
}

fn compile_with_stats_inner(module: &Module, erased: &Module, opts: &CompileOptions) -> Result<Output, Diagnostics> {
    let errs = oxiscript_ir::host::verify_with_interfaces(module, opts.verify, &opts.interfaces);
    if !errs.is_empty() {
        // one diagnostic per verifier error; host-boundary codes are kept
        return Err(Diagnostics(
            errs.iter()
                .map(|e| {
                    let msg = e.to_string();
                    let code = if msg.contains("OXS-E0400") {
                        "OXS-E0400"
                    } else if msg.contains("OXS-E0401") {
                        "OXS-E0401"
                    } else if msg.contains("V-CFG-3") {
                        // reducibility is a verifier rule since 8.IR2 S3; the code of the refusal is the one the code
                        // generator always gave
                        E_IRREDUCIBLE
                    } else {
                        E_VERIFY
                    };
                    Diagnostic::new(code, msg, e.func.clone())
                })
                .collect(),
        ));
    }
    compile_inner(erased, opts).map_err(|d| Diagnostics(vec![d]))
}

/// The runtime a program is linked with: the 8.N bridge blob when it imports `oxb_*` functions.
fn select_runtime<'a>(m: &Module, opts: &'a CompileOptions) -> Result<link::RtSel<'a>, Diagnostic> {
    let bridge = m
        .imports
        .iter()
        .any(|i| i.module == cx::RT_MODULE && i.field.starts_with("oxb_"));
    if !bridge {
        return Ok(if opts.debug_runtime { link::RtSel::Debug } else { link::RtSel::Plain });
    }
    // the opt-in, re-checked on the IR: every bridge import must belong to a crate the caller allowed
    let mut core_only = true;
    for imp in m.imports.iter().filter(|i| i.module == cx::RT_MODULE && i.field.starts_with("oxb_")) {
        if let Some(krates) = oxiscript_ir::rt::bridge_crates(&imp.field) {
            if krates.is_empty() {
                if opts.rust_crates.is_empty() {
                    return Err(Diagnostic::new(E_RUST_OPT_IN, format!("import @{} needs the Rust bridge, and no Rust crate was allowed", imp.name), None));
                }
            } else {
                if !krates.iter().any(|k| opts.rust_crates.iter().any(|c| c == k)) {
                    let krate = krates[0];
                    return Err(Diagnostic::new(
                        E_RUST_OPT_IN,
                        format!("import @{} links the Rust crate `{krate}`, which this build was not allowed to link (explicit opt-in missing or Rust crates forbidden here)", imp.name),
                        None,
                    ));
                }
                if !krates.iter().any(|k| matches!(*k, "miniz" | "miniz_oxide" | "regex" | "json")) {
                    core_only = false;
                }
            }
        } else if imp.field.starts_with("oxb_u_") {
            let Some(cr) = opts.custom_runtime.as_ref() else {
                let code = if opts.rust_crates.is_empty() { E_RUST_OPT_IN } else { E_CONFIG };
                return Err(Diagnostic::new(
                    code,
                    format!("import @{} uses custom Rust bridge `{}` without a compiled custom Rust runtime", imp.name, imp.field),
                    None,
                ));
            };
            let Some((_, expected_sig, owner)) = cr.exports.iter().find(|(sym, _, _)| sym == &imp.field) else {
                return Err(Diagnostic::new(
                    E_VERIFY,
                    format!("import @{}: custom Rust runtime does not declare bridge export `{}`", imp.name, imp.field),
                    None,
                ));
            };
            if expected_sig != &imp.sig {
                return Err(Diagnostic::new(
                    E_VERIFY,
                    format!(
                        "import @{}: `{}` signature mismatch against custom Rust runtime",
                        imp.name, imp.field
                    ),
                    None,
                ));
            }
            if !opts.rust_crates.iter().any(|c| c == owner) {
                return Err(Diagnostic::new(
                    E_RUST_OPT_IN,
                    format!("import @{} links the Rust crate `{owner}`, which this build was not allowed to link (explicit opt-in missing or Rust crates forbidden here)", imp.name),
                    None,
                ));
            }
        } else if oxiscript_ir::rt::user_bridge_take_sig(&imp.field).is_some() {
            if opts.rust_crates.is_empty() {
                return Err(Diagnostic::new(E_RUST_OPT_IN, format!("import @{} needs the Rust bridge, and no Rust crate was allowed", imp.name), None));
            }
            if opts.custom_runtime.is_none() {
                return Err(Diagnostic::new(E_CONFIG, format!("import @{} needs a compiled custom Rust runtime", imp.name), None));
            }
        } else if opts.rust_crates.is_empty() {
            return Err(Diagnostic::new(E_RUST_OPT_IN, format!("import @{} needs the Rust bridge, and no Rust crate was allowed", imp.name), None));
        }
    }
    if opts.runtime != RuntimeMode::Linked {
        return Err(Diagnostic::new(E_CONFIG, "`rust:` imports need the linked runtime (`RuntimeMode::Linked`)", None));
    }
    if let Some(cr) = opts.custom_runtime.as_ref() {
        return Ok(link::RtSel::Custom(&cr.wasm));
    }
    Ok(match (core_only, opts.debug_runtime) {
        (true, false) => link::RtSel::BridgeCore,
        (true, true) => link::RtSel::BridgeCoreDebug,
        (false, false) => link::RtSel::Bridge,
        (false, true) => link::RtSel::BridgeDebug,
    })
}

/// Refuse a module with a function frame above the host limit (`OXS-E0434`), naming the function (F1).
///
/// A module built without in-module metering can still be metered later (`oxi-native --fuel-mode on` runs
/// [`meter::instrument`] on an `oxi build` artifact, which adds locals and operand stack), so a frame close to the cap is also
/// measured after instrumentation: compile success then means load success on every path.
fn check_frames(wasm: &[u8], names: &[Option<String>], metered: bool) -> Result<(), Diagnostic> {
    const NEAR_CAP: u32 = 64;
    let cap = oxiscript_abi::exports::MAX_FRAME_VALUES;
    // a module that does not validate gets its own diagnostic from the caller
    let Ok(frames) = frame::frame_values(wasm) else { return Ok(()) };
    let Some((mut i, &first_worst)) = frames.iter().enumerate().max_by_key(|(_, f)| **f) else { return Ok(()) };
    let mut worst = first_worst;
    if !metered && worst > cap.saturating_sub(NEAR_CAP) && worst <= cap {
        if let Ok(frames) = meter::instrument(wasm).map_err(|_| ()).and_then(|m| frame::frame_values(&m).map_err(|_| ())) {
            if let Some((j, &w)) = frames.iter().enumerate().max_by_key(|(_, f)| **f) {
                if w > worst {
                    (i, worst) = (j, w);
                }
            }
        }
    }
    if worst <= cap {
        return Ok(());
    }
    let name = names.get(i).and_then(|n| n.clone());
    let what = name.as_deref().map_or_else(|| format!("generated function #{i}"), |n| format!("function `{n}`"));
    let note = if metered || first_worst > cap { "" } else { " (with the counters of a fuel-metered build)" };
    Err(Diagnostic::new(
        E_FRAME,
        format!(
            "{what} needs a frame of {worst} values{note} (parameters, results, locals and the deepest operand stack); the host limit is {cap}. \
             Split it into smaller functions"
        ),
        name,
    ))
}

fn compile_inner(m: &Module, opts: &CompileOptions) -> Result<Output, Diagnostic> {
    // Sandbox boundary, independent of the IR verifier and of the runtime mode: a program may import from `oxi:rt`
    // only the allow-listed `oxb_*` bridge exports, with their exact signatures (never `oxi_free_bytes` & co).
    let allow_user_bridge = opts.custom_runtime.is_some();
    for imp in m.imports.iter().filter(|i| i.module == cx::RT_MODULE) {
        if let Some(why) = oxiscript_ir::rt::check_rt_import_with(&imp.field, &imp.sig, allow_user_bridge) {
            return Err(Diagnostic::new(E_VERIFY, format!("import @{}: {why}", imp.name), None));
        }
    }
    let uses_sched = oxiscript_ir::async_rt::module_uses_sched(m);
    if uses_sched && opts.runtime == RuntimeMode::Stub {
        return Err(Diagnostic::new(
            E_CONFIG,
            "async scheduler requires the linked or import runtime (`RuntimeMode::Stub` is not supported)",
            None,
        ));
    }
    let sel = select_runtime(m, opts)?;
    let (lay, table_base, scratch_ptr) = if opts.runtime == RuntimeMode::Linked {
        let rt = link::runtime_layout(sel)?;
        let lay = modlayout::Layout::build_at(m, rt.p_data_base, opts.opt)?;
        (lay, rt.table_len, rt.scratch_ptr)
    } else {
        let lay = modlayout::Layout::build(m, opts.opt)?;
        let sp = lay.static_end;
        (lay, 0, sp)
    };
    let static_end = lay.static_end;
    let mut cx = cx::Cx::new(m, opts, lay, table_base, scratch_ptr)?;
    cx.resolve_needs()?;
    wrap::gen_all(&mut cx)?;
    let mut functions = cx.defs.len();
    // defined functions (code-section order = definition order; the program's come first, also after linking)
    let mut fn_names: Vec<Option<String>> = vec![None; cx.defs.len()];
    for (name, &idx) in &cx.fn_idx {
        if let Some(slot) = idx.checked_sub(cx.n_imports).and_then(|i| fn_names.get_mut(i as usize)) {
            *slot = Some(name.clone());
        }
    }
    let placement = cx.placement;
    let mut cx_origins = std::mem::take(&mut cx.origins);
    let raw_wasm = cx.assemble(static_end)?;
    let custom_export_names: Vec<&str> = opts
        .custom_runtime
        .as_ref()
        .map_or_default(|cr| cr.exports.iter().map(|(s, _, _)| s.as_str()).collect());
    let wasm = if opts.runtime == RuntimeMode::Linked {
        let (merged, n_fns) = link::merge(&raw_wasm, static_end, sel, &custom_export_names)?;
        functions = n_fns;
        merged
    } else {
        raw_wasm
    };
    let wasm = if opts.instrument_fuel {
        meter::instrument(&wasm)?
    } else {
        wasm
    };
    check_frames(&wasm, &fn_names, opts.instrument_fuel)?;
    if opts.validate_output {
        validate_for(&wasm, opts.target).map_err(|e| {
            Diagnostic::new(I_INTERNAL, format!("generated module failed validation: {e}"), None)
        })?;
    }
    let bytes = wasm.len();
    Ok(Output {
        wasm,
        origins: std::mem::take(&mut cx_origins),
        stats: Stats {
            functions,
            bytes,
            static_end,
            placement,
        },
    })
}
