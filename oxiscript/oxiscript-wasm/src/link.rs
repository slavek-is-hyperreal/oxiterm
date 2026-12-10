//! Static Core WebAssembly linker: merges a compiler-generated program module
//! (which imports runtime functions from `oxi:rt`) with the embedded
//! `oxiscript-rc` memory runtime into ONE self-contained Core Wasm module.
//!
//! Pure Rust on `wasmparser` + `wasm-encoder` (no external tools), so it runs
//! identically in the CLI (`oxi build`/`oxi run`) and in the browser playground
//! compiled to `wasm32-unknown-unknown`.
//!
//! # Layout invariant
//! * Runtime (`oxiscript-rc`) keeps its original low addresses `[0, rt_heap_base)`
//!   (shadow stack, `.rodata`/`.data`/`.bss`, `oxi_scratch_ptr`) and its original
//!   function-table slots `[0, rt_table_len)`.
//! * Compiler places the program's static data starting at `p_data_base =
//!   align16(rt_heap_base)` and its closure table indices starting at `rt_table_len`.
//! * `oxi_init` calls `oxi_rt_init(typedesc_base, typedesc_count, static_end)`
//!   so the runtime's allocator starts right after all static data.
//! * The runtime's single import `("oxi:rt", "oxi_set_trap")` is resolved to the
//!   compiler's internal helper that writes the single exported mutable global
//!   `oxi_trap_kind`. No `oxi:rt` imports remain in the merged module.

use crate::cx::RT_MODULE;
#[cfg(not(feature = "debug-runtime"))]
use crate::E_CONFIG;
use crate::{Diagnostic, E_LIMIT, I_INTERNAL};
use oxiscript_abi::exports::{self, ExportKind as AbiKind, Provider};
use oxiscript_abi::layout::RESERVED_LOW_BYTES;
use oxiscript_abi::manifest::MANIFEST_SECTION;
use std::borrow::Cow;
use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::OnceLock;
use wasm_encoder::reencode::{self, Reencode};
use wasm_encoder::{
    BlockType, CodeSection, ConstExpr, CustomSection, DataCountSection, DataSection,
    ElementSection, ElementSegment, Elements, EntityType, ExportKind, ExportSection, Function,
    FunctionSection, GlobalSection, GlobalType, ImportSection, Instruction, MemorySection,
    MemoryType, Module, RefType, TableSection, TableType, TypeSection, ValType,
};
use wasmparser::{
    CompositeInnerType, DataKind, ElementItems, ElementKind, ExternalKind, FunctionBody, Operator,
    Parser, Payload, TypeRef,
};

/// Embedded `oxiscript-rc` compiled to `wasm32-unknown-unknown` (`--release`)
/// with the exact ABI 1.0 Core Wasm feature set by `build.rs`.
pub(crate) const RUNTIME_WASM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/oxiscript_rc.wasm"));

/// Embedded debug build of `oxiscript-rc` (`debug_assertions` enabled: `stale_object`
/// trap 65 + 0xDD freed-memory poisoning), built only when the `debug-runtime`
/// Cargo feature is active.
#[cfg(feature = "debug-runtime")]
pub(crate) const RUNTIME_WASM_DEBUG: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/oxiscript_rc_debug.wasm"));

/// Embedded 8.N compact core bridge blob (`miniz`, `regex`, `json`; `no_std`, <= 8 pages).
#[cfg(feature = "rust-bridge")]
pub(crate) const RUNTIME_WASM_BRIDGE_CORE: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/oxiscript_rtbridge_core.wasm"));

/// Debug build of the compact core bridge blob.
#[cfg(all(feature = "rust-bridge", feature = "debug-runtime"))]
pub(crate) const RUNTIME_WASM_BRIDGE_CORE_DEBUG: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/oxiscript_rtbridge_core_debug.wasm"));

/// Embedded 8.N full bridge blob (`oxiscript-rtbridge`, feature `full` = all 15 bound modules).
#[cfg(feature = "rust-bridge")]
pub(crate) const RUNTIME_WASM_BRIDGE: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/oxiscript_rtbridge.wasm"));

/// Debug build of the full bridge blob (`debug_assertions`: stale-object trap 65, `0xDD` poisoning).
#[cfg(all(feature = "rust-bridge", feature = "debug-runtime"))]
pub(crate) const RUNTIME_WASM_BRIDGE_DEBUG: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/oxiscript_rtbridge_debug.wasm"));

/// Which embedded or custom runtime a program is linked with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RtSel<'a> {
    Plain,
    Debug,
    /// Compact core bridge (`miniz`, `regex`, `json`; `no_std`).
    BridgeCore,
    /// Debug build of the compact core bridge.
    BridgeCoreDebug,
    /// Full bridge blob with all 15 bound Rust modules.
    Bridge,
    /// Full bridge blob built with debug assertions.
    BridgeDebug,
    /// A compiled custom runtime (8.N local/inline Rust crates + `oxiscript-rc` + `oxiscript-rtbridge`).
    Custom(&'a [u8]),
}

/// Temporary export emitted by the compiler in `RuntimeMode::Linked` so the
/// merger can wire the runtime's `("oxi:rt", "oxi_set_trap")` import to it;
/// stripped from the final merged export section.
pub(crate) const SET_TRAP_EXPORT: &str = "__oxi_set_trap";

/// Layout facts extracted once from [`RUNTIME_WASM`] so the compiler can place
/// its static data and closure table entries without overlap.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RuntimeLayout {
    /// 16-aligned base address for the program's static data (`>= __heap_base`).
    pub p_data_base: u32,
    /// Number of function table slots reserved for the runtime (`0..table_len`).
    pub table_len: u32,
    /// Address of the runtime's `oxi_scratch_ptr` static buffer.
    pub scratch_ptr: u32,
}

struct ParsedModule<'a> {
    types: Vec<(Vec<ValType>, Vec<ValType>)>,
    func_imports: Vec<(String, String, u32)>,
    def_func_types: Vec<u32>,
    bodies: Vec<FunctionBody<'a>>,
    table_len: u32,
    mem_min_pages: u64,
    globals: Vec<(GlobalType, wasmparser::ConstExpr<'a>)>,
    exports: Vec<(String, ExternalKind, u32)>,
    active_elems: Vec<(i32, Vec<u32>)>,
    data_segments: Vec<(Option<i32>, &'a [u8])>,
    has_data_count: bool,
    custom_sections: Vec<(&'a str, &'a [u8])>,
}

fn err(msg: impl Into<String>) -> Diagnostic {
    Diagnostic::new(I_INTERNAL, msg, None)
}

fn conv_val_type(vt: wasmparser::ValType) -> Result<ValType, Diagnostic> {
    match vt {
        wasmparser::ValType::I32 => Ok(ValType::I32),
        wasmparser::ValType::I64 => Ok(ValType::I64),
        wasmparser::ValType::F32 => Ok(ValType::F32),
        wasmparser::ValType::F64 => Ok(ValType::F64),
        other => Err(err(format!("linker: unsupported value type {other:?}"))),
    }
}

fn eval_const_i32(expr: &wasmparser::ConstExpr<'_>) -> Result<i32, Diagnostic> {
    let mut r = expr.get_operators_reader();
    let op = r
        .read()
        .map_err(|e| err(format!("linker: bad const expr: {e}")))?;
    let val = match op {
        Operator::I32Const { value } => value,
        other => return Err(err(format!("linker: expected i32.const, got {other:?}"))),
    };
    let end = r
        .read()
        .map_err(|e| err(format!("linker: bad const expr end: {e}")))?;
    if !matches!(end, Operator::End) {
        return Err(err(format!("linker: expected end in const expr, got {end:?}")));
    }
    Ok(val)
}

fn parse_module(bytes: &[u8]) -> Result<ParsedModule<'_>, Diagnostic> {
    let mut m = ParsedModule {
        types: Vec::new(),
        func_imports: Vec::new(),
        def_func_types: Vec::new(),
        bodies: Vec::new(),
        table_len: 0,
        mem_min_pages: 0,
        globals: Vec::new(),
        exports: Vec::new(),
        active_elems: Vec::new(),
        data_segments: Vec::new(),
        has_data_count: false,
        custom_sections: Vec::new(),
    };
    let mut tables_seen = 0u32;
    let mut mems_seen = 0u32;

    for payload in Parser::new(0).parse_all(bytes) {
        let payload = payload.map_err(|e| err(format!("linker: wasm parse error: {e}")))?;
        match payload {
            Payload::Version { .. } | Payload::End(_) => {}
            Payload::TypeSection(r) => {
                for rec in r {
                    let rec = rec.map_err(|e| err(format!("linker: type section: {e}")))?;
                    for sub in rec.into_types() {
                        match sub.composite_type.inner {
                            CompositeInnerType::Func(ft) => {
                                let p: Vec<ValType> = ft
                                    .params()
                                    .iter()
                                    .map(|t| conv_val_type(*t))
                                    .collect::<Result<_, _>>()?;
                                let res: Vec<ValType> = ft
                                    .results()
                                    .iter()
                                    .map(|t| conv_val_type(*t))
                                    .collect::<Result<_, _>>()?;
                                m.types.push((p, res));
                            }
                            other => {
                                return Err(err(format!("linker: non-function type {other:?}")));
                            }
                        }
                    }
                }
            }
            Payload::ImportSection(r) => {
                for imp in r.into_imports() {
                    let imp = imp.map_err(|e| err(format!("linker: import section: {e}")))?;
                    match imp.ty {
                        TypeRef::Func(ti) => {
                            m.func_imports
                                .push((imp.module.to_string(), imp.name.to_string(), ti));
                        }
                        other => {
                            return Err(err(format!(
                                "linker: non-function import `{}`.`{}` ({other:?})",
                                imp.module, imp.name
                            )));
                        }
                    }
                }
            }
            Payload::FunctionSection(r) => {
                for f in r {
                    m.def_func_types
                        .push(f.map_err(|e| err(format!("linker: function section: {e}")))?);
                }
            }
            Payload::TableSection(r) => {
                for t in r {
                    let t = t.map_err(|e| err(format!("linker: table section: {e}")))?;
                    tables_seen += 1;
                    if tables_seen > 1 || t.ty.table64 || t.ty.shared {
                        return Err(err("linker: unsupported table configuration"));
                    }
                    m.table_len = u32::try_from(t.ty.initial)
                        .map_err(|_| err("linker: table size overflows u32"))?;
                }
            }
            Payload::MemorySection(r) => {
                for mem in r {
                    let mem = mem.map_err(|e| err(format!("linker: memory section: {e}")))?;
                    mems_seen += 1;
                    if mems_seen > 1 || mem.memory64 || mem.shared {
                        return Err(err("linker: unsupported memory configuration"));
                    }
                    m.mem_min_pages = mem.initial;
                }
            }
            Payload::GlobalSection(r) => {
                for g in r {
                    let g = g.map_err(|e| err(format!("linker: global section: {e}")))?;
                    let gt = GlobalType {
                        val_type: conv_val_type(g.ty.content_type)?,
                        mutable: g.ty.mutable,
                        shared: g.ty.shared,
                    };
                    m.globals.push((gt, g.init_expr));
                }
            }
            Payload::ExportSection(r) => {
                for e in r {
                    let e = e.map_err(|e| err(format!("linker: export section: {e}")))?;
                    m.exports.push((e.name.to_string(), e.kind, e.index));
                }
            }
            Payload::StartSection { .. } => {
                return Err(err("linker: start section is forbidden by ABI 1.0"));
            }
            Payload::ElementSection(r) => {
                for elem in r {
                    let elem = elem.map_err(|e| err(format!("linker: element section: {e}")))?;
                    let off = match elem.kind {
                        ElementKind::Active {
                            table_index,
                            offset_expr,
                        } => {
                            if table_index.unwrap_or(0) != 0 {
                                return Err(err("linker: element targets non-zero table"));
                            }
                            eval_const_i32(&offset_expr)?
                        }
                        _ => return Err(err("linker: non-active element segment unsupported")),
                    };
                    let mut funcs = Vec::new();
                    match elem.items {
                        ElementItems::Functions(fr) => {
                            for f in fr {
                                funcs.push(f.map_err(|e| err(format!("linker: elem func: {e}")))?);
                            }
                        }
                        ElementItems::Expressions(_, er) => {
                            for e in er {
                                let ce = e.map_err(|e| err(format!("linker: elem expr: {e}")))?;
                                let mut rdr = ce.get_operators_reader();
                                match rdr
                                    .read()
                                    .map_err(|e| err(format!("linker: elem expr op: {e}")))?
                                {
                                    Operator::RefFunc { function_index } => {
                                        funcs.push(function_index);
                                    }
                                    other => {
                                        return Err(err(format!(
                                            "linker: unsupported elem expr {other:?}"
                                        )));
                                    }
                                }
                            }
                        }
                    }
                    m.active_elems.push((off, funcs));
                }
            }
            Payload::DataCountSection { .. } => {
                m.has_data_count = true;
            }
            Payload::CodeSectionStart { .. } => {}
            Payload::CodeSectionEntry(body) => {
                m.bodies.push(body);
            }
            Payload::DataSection(r) => {
                for seg in r {
                    let seg = seg.map_err(|e| err(format!("linker: data section: {e}")))?;
                    let off = match seg.kind {
                        DataKind::Active {
                            memory_index,
                            offset_expr,
                        } => {
                            if memory_index != 0 {
                                return Err(err("linker: data segment targets non-zero memory"));
                            }
                            Some(eval_const_i32(&offset_expr)?)
                        }
                        DataKind::Passive => None,
                    };
                    m.data_segments.push((off, seg.data));
                }
            }
            Payload::CustomSection(r) => {
                m.custom_sections.push((r.name(), r.data()));
            }
            other => {
                return Err(err(format!("linker: unexpected Wasm section {other:?}")));
            }
        }
    }
    if m.def_func_types.len() != m.bodies.len() {
        return Err(err("linker: function/code section length mismatch"));
    }
    Ok(m)
}

struct PreparsedBody<'a> {
    locals: Vec<(u32, ValType)>,
    ops: Vec<Operator<'a>>,
}

struct CachedRuntime<'a> {
    parsed: ParsedModule<'a>,
    bodies: Vec<PreparsedBody<'a>>,
    layout: RuntimeLayout,
}

fn inspect_runtime_bytes(wasm: &[u8]) -> Result<CachedRuntime<'_>, String> {
    // `libcore` / `libstd` in modern Rust toolchains may emit reference-types-encoded
    // element/table metadata or `trunc_sat` float-to-int conversions; the merger
    // normalizes sections and lowers any `trunc_sat` instructions into explicit core Wasm
    // helper functions, then `compile_inner` validates the final merged module with
    // strict `allowed_features()`.
    let rt_feats = crate::allowed_features()
        | wasmparser::WasmFeatures::REFERENCE_TYPES
        | wasmparser::WasmFeatures::SATURATING_FLOAT_TO_INT;
    wasmparser::Validator::new_with_features(rt_feats)
        .validate_all(wasm)
        .map_err(|e| format!("embedded runtime failed validation: {e}"))?;
    let mut r = parse_module(wasm).map_err(|d| d.message)?;
    if r.func_imports.len() != 1
        || r.func_imports[0].0 != RT_MODULE
        || r.func_imports[0].1 != "oxi_set_trap"
    {
        return Err(format!(
            "embedded runtime must import only (`{RT_MODULE}`, `oxi_set_trap`), got {:?}",
            r.func_imports
        ));
    }
    let trap_ty = &r.types[r.func_imports[0].2 as usize];
    if trap_ty.0 != [ValType::I32] || !trap_ty.1.is_empty() {
        return Err(format!("embedded runtime `oxi_set_trap` has unexpected type {trap_ty:?}"));
    }

    let global_i32 = |name: &str| -> Result<u32, String> {
        let (_, _, idx) = r
            .exports
            .iter()
            .find(|(n, k, _)| n == name && *k == ExternalKind::Global)
            .ok_or_else(|| format!("embedded runtime missing global export `{name}`"))?;
        let (_, expr) = r
            .globals
            .get(*idx as usize)
            .ok_or_else(|| format!("embedded runtime global `{name}` index out of range"))?;
        let v = eval_const_i32(expr).map_err(|d| d.message)?;
        u32::try_from(v).map_err(|_| format!("embedded runtime global `{name}` is negative: {v}"))
    };

    let rt_heap_base = global_i32("__heap_base")?;
    let scratch_ptr = global_i32(exports::SCRATCH_PTR)?;
    if scratch_ptr < RESERVED_LOW_BYTES
        || scratch_ptr % 8 != 0
        || u64::from(scratch_ptr) + u64::from(exports::SCRATCH_MIN_CAP) > u64::from(rt_heap_base)
    {
        return Err(format!(
            "embedded runtime scratch ({scratch_ptr:#x}) invalid for __heap_base ({rt_heap_base:#x})"
        ));
    }
    for (off, data) in &r.data_segments {
        if let Some(o) = off {
            let start = u32::try_from(*o).map_err(|_| "negative runtime data offset".to_string())?;
            let end = u64::from(start) + data.len() as u64;
            if end > u64::from(rt_heap_base) {
                return Err(format!(
                    "embedded runtime data [{start:#x}, {end:#x}) exceeds __heap_base {rt_heap_base:#x}"
                ));
            }
        }
    }
    for spec in exports::EXPORTS
        .iter()
        .filter(|e| e.provider == Provider::Runtime && e.kind == AbiKind::Func)
    {
        if !r
            .exports
            .iter()
            .any(|(n, k, _)| n == spec.name && *k == ExternalKind::Func)
        {
            return Err(format!("embedded runtime missing ABI export `{}`", spec.name));
        }
    }

    let mut bodies = Vec::with_capacity(r.bodies.len());
    for body in &r.bodies {
        let mut locals = Vec::new();
        let lr = body
            .get_locals_reader()
            .map_err(|e| format!("embedded runtime locals: {e}"))?;
        for l in lr {
            let (cnt, vt) = l.map_err(|e| format!("embedded runtime local: {e}"))?;
            locals.push((cnt, conv_val_type(vt).map_err(|d| d.message)?));
        }
        let mut ops = Vec::new();
        let reader = body
            .get_operators_reader()
            .map_err(|e| format!("embedded runtime ops: {e}"))?;
        for op in reader {
            ops.push(op.map_err(|e| format!("embedded runtime op: {e}"))?);
        }
        bodies.push(PreparsedBody { locals, ops });
    }
    lower_trunc_sat(&mut r, &mut bodies);

    let p_data_base = ((rt_heap_base + 15) & !15).max(RESERVED_LOW_BYTES);
    let layout = RuntimeLayout {
        p_data_base,
        table_len: r.table_len,
        scratch_ptr,
    };
    Ok(CachedRuntime {
        parsed: r,
        bodies,
        layout,
    })
}

fn cached_runtime(sel: RtSel<'_>) -> Result<&'static CachedRuntime<'static>, Diagnostic> {
    if matches!(sel, RtSel::Custom(_)) {
        return Err(err("internal: custom runtime cannot be cached"));
    }
    if sel == RtSel::BridgeCore {
        #[cfg(feature = "rust-bridge")]
        {
            static CORE_INFO: OnceLock<Result<CachedRuntime<'static>, String>> = OnceLock::new();
            return CORE_INFO
                .get_or_init(|| inspect_runtime_bytes(RUNTIME_WASM_BRIDGE_CORE))
                .as_ref()
                .map_err(|e| err(e.clone()));
        }
        #[cfg(not(feature = "rust-bridge"))]
        {
            return Err(Diagnostic::new(
                crate::E_CONFIG,
                "this build of the compiler cannot link Rust crates (`rust:` imports): the `rust-bridge` Cargo feature of `oxiscript-wasm` is off",
                None,
            ));
        }
    }
    if sel == RtSel::BridgeCoreDebug {
        #[cfg(all(feature = "rust-bridge", feature = "debug-runtime"))]
        {
            static CORE_DEBUG_INFO: OnceLock<Result<CachedRuntime<'static>, String>> =
                OnceLock::new();
            return CORE_DEBUG_INFO
                .get_or_init(|| inspect_runtime_bytes(RUNTIME_WASM_BRIDGE_CORE_DEBUG))
                .as_ref()
                .map_err(|e| err(e.clone()));
        }
        #[cfg(not(all(feature = "rust-bridge", feature = "debug-runtime")))]
        {
            return Err(Diagnostic::new(
                crate::E_CONFIG,
                "debug_runtime with `rust:` imports requires the `rust-bridge` and `debug-runtime` Cargo features of `oxiscript-wasm`",
                None,
            ));
        }
    }
    if sel == RtSel::Bridge {
        #[cfg(feature = "rust-bridge")]
        {
            static BRIDGE_INFO: OnceLock<Result<CachedRuntime<'static>, String>> = OnceLock::new();
            return BRIDGE_INFO
                .get_or_init(|| inspect_runtime_bytes(RUNTIME_WASM_BRIDGE))
                .as_ref()
                .map_err(|e| err(e.clone()));
        }
        #[cfg(not(feature = "rust-bridge"))]
        {
            return Err(Diagnostic::new(
                crate::E_CONFIG,
                "this build of the compiler cannot link Rust crates (`rust:` imports): the `rust-bridge` Cargo feature of `oxiscript-wasm` is off",
                None,
            ));
        }
    }
    if sel == RtSel::BridgeDebug {
        #[cfg(all(feature = "rust-bridge", feature = "debug-runtime"))]
        {
            static BRIDGE_DEBUG_INFO: OnceLock<Result<CachedRuntime<'static>, String>> =
                OnceLock::new();
            return BRIDGE_DEBUG_INFO
                .get_or_init(|| inspect_runtime_bytes(RUNTIME_WASM_BRIDGE_DEBUG))
                .as_ref()
                .map_err(|e| err(e.clone()));
        }
        #[cfg(not(all(feature = "rust-bridge", feature = "debug-runtime")))]
        {
            return Err(Diagnostic::new(
                crate::E_CONFIG,
                "debug_runtime with `rust:` imports requires the `rust-bridge` and `debug-runtime` Cargo features of `oxiscript-wasm`",
                None,
            ));
        }
    }
    if sel == RtSel::Debug {
        #[cfg(feature = "debug-runtime")]
        {
            static DEBUG_INFO: OnceLock<Result<CachedRuntime<'static>, String>> = OnceLock::new();
            return DEBUG_INFO
                .get_or_init(|| inspect_runtime_bytes(RUNTIME_WASM_DEBUG))
                .as_ref()
                .map_err(|e| err(e.clone()));
        }
        #[cfg(not(feature = "debug-runtime"))]
        {
            return Err(Diagnostic::new(
                E_CONFIG,
                "debug_runtime requires the `debug-runtime` Cargo feature of `oxiscript-wasm`",
                None,
            ));
        }
    }
    static INFO: OnceLock<Result<CachedRuntime<'static>, String>> = OnceLock::new();
    INFO.get_or_init(|| inspect_runtime_bytes(RUNTIME_WASM))
        .as_ref()
        .map_err(|e| err(e.clone()))
}

fn lower_trunc_sat<'a>(r: &mut ParsedModule<'_>, bodies: &mut Vec<PreparsedBody<'a>>) {
    use wasmparser::{BlockType, Ieee32, Ieee64};

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum TruncKind {
        I32F32S,
        I32F32U,
        I32F64S,
        I32F64U,
        I64F32S,
        I64F32U,
        I64F64S,
        I64F64U,
    }

    let kind_of = |op: &Operator<'_>| -> Option<TruncKind> {
        Some(match op {
            Operator::I32TruncSatF32S => TruncKind::I32F32S,
            Operator::I32TruncSatF32U => TruncKind::I32F32U,
            Operator::I32TruncSatF64S => TruncKind::I32F64S,
            Operator::I32TruncSatF64U => TruncKind::I32F64U,
            Operator::I64TruncSatF32S => TruncKind::I64F32S,
            Operator::I64TruncSatF32U => TruncKind::I64F32U,
            Operator::I64TruncSatF64S => TruncKind::I64F64S,
            Operator::I64TruncSatF64U => TruncKind::I64F64U,
            _ => return None,
        })
    };

    let f32c = |v: f32| Ieee32::from(v);
    let f64c = |v: f64| Ieee64::from(v);

    let build_body = |k: TruncKind| -> ((Vec<ValType>, Vec<ValType>), PreparsedBody<'a>) {
        let mut ops: Vec<Operator<'static>> = Vec::new();
        let (sig, trunc_op) = match k {
            TruncKind::I32F32S => {
                ops.extend([
                    Operator::LocalGet { local_index: 0 },
                    Operator::LocalGet { local_index: 0 },
                    Operator::F32Ne,
                    Operator::If { blockty: BlockType::Empty },
                    Operator::I32Const { value: 0 },
                    Operator::Return,
                    Operator::End,
                    Operator::LocalGet { local_index: 0 },
                    Operator::F32Const { value: f32c(2_147_483_648.0) },
                    Operator::F32Ge,
                    Operator::If { blockty: BlockType::Empty },
                    Operator::I32Const { value: i32::MAX },
                    Operator::Return,
                    Operator::End,
                    Operator::LocalGet { local_index: 0 },
                    Operator::F32Const { value: f32c(-2_147_483_648.0) },
                    Operator::F32Le,
                    Operator::If { blockty: BlockType::Empty },
                    Operator::I32Const { value: i32::MIN },
                    Operator::Return,
                    Operator::End,
                ]);
                ((vec![ValType::F32], vec![ValType::I32]), Operator::I32TruncF32S)
            }
            TruncKind::I32F32U => {
                ops.extend([
                    Operator::LocalGet { local_index: 0 },
                    Operator::F32Const { value: f32c(0.0) },
                    Operator::F32Gt,
                    Operator::I32Eqz,
                    Operator::If { blockty: BlockType::Empty },
                    Operator::I32Const { value: 0 },
                    Operator::Return,
                    Operator::End,
                    Operator::LocalGet { local_index: 0 },
                    Operator::F32Const { value: f32c(4_294_967_296.0) },
                    Operator::F32Ge,
                    Operator::If { blockty: BlockType::Empty },
                    Operator::I32Const { value: -1 },
                    Operator::Return,
                    Operator::End,
                ]);
                ((vec![ValType::F32], vec![ValType::I32]), Operator::I32TruncF32U)
            }
            TruncKind::I32F64S => {
                ops.extend([
                    Operator::LocalGet { local_index: 0 },
                    Operator::LocalGet { local_index: 0 },
                    Operator::F64Ne,
                    Operator::If { blockty: BlockType::Empty },
                    Operator::I32Const { value: 0 },
                    Operator::Return,
                    Operator::End,
                    Operator::LocalGet { local_index: 0 },
                    Operator::F64Const { value: f64c(2_147_483_648.0) },
                    Operator::F64Ge,
                    Operator::If { blockty: BlockType::Empty },
                    Operator::I32Const { value: i32::MAX },
                    Operator::Return,
                    Operator::End,
                    Operator::LocalGet { local_index: 0 },
                    Operator::F64Const { value: f64c(-2_147_483_649.0) },
                    Operator::F64Le,
                    Operator::If { blockty: BlockType::Empty },
                    Operator::I32Const { value: i32::MIN },
                    Operator::Return,
                    Operator::End,
                ]);
                ((vec![ValType::F64], vec![ValType::I32]), Operator::I32TruncF64S)
            }
            TruncKind::I32F64U => {
                ops.extend([
                    Operator::LocalGet { local_index: 0 },
                    Operator::F64Const { value: f64c(1.0) },
                    Operator::F64Ge,
                    Operator::I32Eqz,
                    Operator::If { blockty: BlockType::Empty },
                    Operator::I32Const { value: 0 },
                    Operator::Return,
                    Operator::End,
                    Operator::LocalGet { local_index: 0 },
                    Operator::F64Const { value: f64c(4_294_967_296.0) },
                    Operator::F64Ge,
                    Operator::If { blockty: BlockType::Empty },
                    Operator::I32Const { value: -1 },
                    Operator::Return,
                    Operator::End,
                ]);
                ((vec![ValType::F64], vec![ValType::I32]), Operator::I32TruncF64U)
            }
            TruncKind::I64F32S => {
                ops.extend([
                    Operator::LocalGet { local_index: 0 },
                    Operator::LocalGet { local_index: 0 },
                    Operator::F32Ne,
                    Operator::If { blockty: BlockType::Empty },
                    Operator::I64Const { value: 0 },
                    Operator::Return,
                    Operator::End,
                    Operator::LocalGet { local_index: 0 },
                    Operator::F32Const { value: f32c(9_223_372_036_854_775_808.0) },
                    Operator::F32Ge,
                    Operator::If { blockty: BlockType::Empty },
                    Operator::I64Const { value: i64::MAX },
                    Operator::Return,
                    Operator::End,
                    Operator::LocalGet { local_index: 0 },
                    Operator::F32Const { value: f32c(-9_223_372_036_854_775_808.0) },
                    Operator::F32Lt,
                    Operator::If { blockty: BlockType::Empty },
                    Operator::I64Const { value: i64::MIN },
                    Operator::Return,
                    Operator::End,
                ]);
                ((vec![ValType::F32], vec![ValType::I64]), Operator::I64TruncF32S)
            }
            TruncKind::I64F32U => {
                ops.extend([
                    Operator::LocalGet { local_index: 0 },
                    Operator::F32Const { value: f32c(1.0) },
                    Operator::F32Ge,
                    Operator::I32Eqz,
                    Operator::If { blockty: BlockType::Empty },
                    Operator::I64Const { value: 0 },
                    Operator::Return,
                    Operator::End,
                    Operator::LocalGet { local_index: 0 },
                    Operator::F32Const { value: f32c(18_446_744_073_709_551_616.0) },
                    Operator::F32Ge,
                    Operator::If { blockty: BlockType::Empty },
                    Operator::I64Const { value: -1 },
                    Operator::Return,
                    Operator::End,
                ]);
                ((vec![ValType::F32], vec![ValType::I64]), Operator::I64TruncF32U)
            }
            TruncKind::I64F64S => {
                ops.extend([
                    Operator::LocalGet { local_index: 0 },
                    Operator::LocalGet { local_index: 0 },
                    Operator::F64Ne,
                    Operator::If { blockty: BlockType::Empty },
                    Operator::I64Const { value: 0 },
                    Operator::Return,
                    Operator::End,
                    Operator::LocalGet { local_index: 0 },
                    Operator::F64Const { value: f64c(9_223_372_036_854_775_808.0) },
                    Operator::F64Ge,
                    Operator::If { blockty: BlockType::Empty },
                    Operator::I64Const { value: i64::MAX },
                    Operator::Return,
                    Operator::End,
                    Operator::LocalGet { local_index: 0 },
                    Operator::F64Const { value: f64c(-9_223_372_036_854_775_808.0) },
                    Operator::F64Lt,
                    Operator::If { blockty: BlockType::Empty },
                    Operator::I64Const { value: i64::MIN },
                    Operator::Return,
                    Operator::End,
                ]);
                ((vec![ValType::F64], vec![ValType::I64]), Operator::I64TruncF64S)
            }
            TruncKind::I64F64U => {
                ops.extend([
                    Operator::LocalGet { local_index: 0 },
                    Operator::F64Const { value: f64c(1.0) },
                    Operator::F64Ge,
                    Operator::I32Eqz,
                    Operator::If { blockty: BlockType::Empty },
                    Operator::I64Const { value: 0 },
                    Operator::Return,
                    Operator::End,
                    Operator::LocalGet { local_index: 0 },
                    Operator::F64Const { value: f64c(18_446_744_073_709_551_616.0) },
                    Operator::F64Ge,
                    Operator::If { blockty: BlockType::Empty },
                    Operator::I64Const { value: -1 },
                    Operator::Return,
                    Operator::End,
                ]);
                ((vec![ValType::F64], vec![ValType::I64]), Operator::I64TruncF64U)
            }
        };
        ops.push(Operator::LocalGet { local_index: 0 });
        ops.push(trunc_op);
        ops.push(Operator::End);
        (sig, PreparsedBody { locals: Vec::new(), ops })
    };

    let n_imports = r.func_imports.len() as u32;
    let mut cache: [Option<u32>; 8] = [None; 8];
    let slot_idx = |k: TruncKind| -> usize { k as usize };

    let n_orig = bodies.len();
    for bi in 0..n_orig {
        let mut idx = 0;
        while idx < bodies[bi].ops.len() {
            if let Some(k) = kind_of(&bodies[bi].ops[idx]) {
                let s = slot_idx(k);
                let target_func = if let Some(fidx) = cache[s] {
                    fidx
                } else {
                    let (sig, pbody) = build_body(k);
                    let ti = r.types.len() as u32;
                    r.types.push(sig);
                    let fidx = n_imports + r.def_func_types.len() as u32;
                    r.def_func_types.push(ti);
                    bodies.push(pbody);
                    cache[s] = Some(fidx);
                    fidx
                };
                bodies[bi].ops[idx] = Operator::Call { function_index: target_func };
            }
            idx += 1;
        }
    }
}

pub(crate) fn runtime_layout(sel: RtSel<'_>) -> Result<RuntimeLayout, Diagnostic> {
    match sel {
        RtSel::Custom(bytes) => Ok(inspect_runtime_bytes(bytes).map_err(err)?.layout),
        other => Ok(cached_runtime(other)?.layout),
    }
}

struct Remapper<'a> {
    types: &'a [u32],
    funcs: &'a [u32],
    globals: &'a [u32],
    datas: &'a [u32],
}

impl Reencode for Remapper<'_> {
    type Error = Infallible;

    fn type_index(&mut self, ty: u32) -> Result<u32, reencode::Error<Self::Error>> {
        Ok(self.types[ty as usize])
    }

    fn function_index(&mut self, func: u32) -> Result<u32, reencode::Error<Self::Error>> {
        Ok(self.funcs[func as usize])
    }

    fn global_index(&mut self, global: u32) -> Result<u32, reencode::Error<Self::Error>> {
        Ok(self.globals[global as usize])
    }

    fn data_index(&mut self, data: u32) -> Result<u32, reencode::Error<Self::Error>> {
        Ok(self.datas[data as usize])
    }
}

fn reencode_body(
    rm: &mut Remapper<'_>,
    body: &FunctionBody<'_>,
) -> Result<Function, Diagnostic> {
    let mut locals_vec: Vec<(u32, ValType)> = Vec::new();
    let lr = body
        .get_locals_reader()
        .map_err(|e| err(format!("linker: locals reader: {e}")))?;
    for l in lr {
        let (cnt, vt) = l.map_err(|e| err(format!("linker: local: {e}")))?;
        locals_vec.push((cnt, conv_val_type(vt)?));
    }
    let mut func = Function::new(locals_vec);
    let ops = body
        .get_operators_reader()
        .map_err(|e| err(format!("linker: operators reader: {e}")))?;
    for op in ops {
        let op = op.map_err(|e| err(format!("linker: operator: {e}")))?;
        let ins = rm
            .instruction(op)
            .map_err(|e| err(format!("linker: reencode instruction: {e}")))?;
        func.instruction(&ins);
    }
    Ok(func)
}

fn reencode_preparsed(
    rm: &mut Remapper<'_>,
    body: &PreparsedBody<'_>,
) -> Result<Function, Diagnostic> {
    let mut func = Function::new(body.locals.iter().copied());
    for op in &body.ops {
        let ins = rm
            .instruction(op.clone())
            .map_err(|e| err(format!("linker: reencode instruction: {e}")))?;
        func.instruction(&ins);
    }
    Ok(func)
}

/// Merge a compiler-generated program module (compiled with `RuntimeMode::Linked`
/// offsets) and the cached embedded runtime into one Core Wasm module.
///
/// Wraps `oxi_rt_init` with a guard rejecting any `heap_base < static_end`
/// (trap 64 / `T_BAD_TYPEDESC`) so a direct or repeated host call can never
/// point the allocator into program static data (BL03).
pub(crate) fn merge(
    program_wasm: &[u8],
    static_end: u32,
    sel: RtSel<'_>,
    custom_exports: &[&str],
) -> Result<(Vec<u8>, usize), Diagnostic> {
    let p = parse_module(program_wasm)?;
    let custom_rt = match sel {
        RtSel::Custom(bytes) => Some(inspect_runtime_bytes(bytes).map_err(err)?),
        _ => None,
    };
    let cached = match &custom_rt {
        Some(rt) => rt,
        None => cached_runtime(sel)?,
    };
    let r = &cached.parsed;

    // 1. Deduplicated types.
    let mut merged_types: Vec<(Vec<ValType>, Vec<ValType>)> = Vec::new();
    let mut type_intern: HashMap<(Vec<ValType>, Vec<ValType>), u32> = HashMap::new();
    let mut intern = |sig: &(Vec<ValType>, Vec<ValType>)| -> u32 {
        if let Some(&i) = type_intern.get(sig) {
            return i;
        }
        let i = merged_types.len() as u32;
        merged_types.push(sig.clone());
        type_intern.insert(sig.clone(), i);
        i
    };
    let p_type_map: Vec<u32> = p.types.iter().map(&mut intern).collect();
    let r_type_map: Vec<u32> = r.types.iter().map(&mut intern).collect();
    let rt_init_guard_ty = intern(&(vec![ValType::I32, ValType::I32, ValType::I32], vec![]));

    // 2. Partition P's imports into host imports (kept) and `oxi:rt` imports (resolved).
    let mut host_imports: Vec<(String, String, u32)> = Vec::new();
    let mut p_imp_target: Vec<Option<u32>> = Vec::with_capacity(p.func_imports.len());
    let mut p_rt_imp_names: Vec<(usize, String)> = Vec::new();
    for (idx, (m, f, ti)) in p.func_imports.iter().enumerate() {
        if m == RT_MODULE {
            p_imp_target.push(None);
            p_rt_imp_names.push((idx, f.clone()));
        } else {
            let new_idx = host_imports.len() as u32;
            host_imports.push((m.clone(), f.clone(), p_type_map[*ti as usize]));
            p_imp_target.push(Some(new_idx));
        }
    }

    let m_n_imports = host_imports.len() as u32;
    let p_n_imports = p.func_imports.len() as u32;
    let r_n_imports = r.func_imports.len() as u32;
    let p_n_defs = p.def_func_types.len() as u32;
    let r_n_defs = r.def_func_types.len() as u32;
    let total_funcs = (m_n_imports + p_n_defs + r_n_defs + 1) as usize;
    let total_globals = p.globals.len() + r.globals.len();
    if total_funcs > crate::LIMIT_FUNCS || total_globals > crate::LIMIT_GLOBALS {
        return Err(Diagnostic::new(
            E_LIMIT,
            "merged module exceeds host function or global limits",
            None,
        ));
    }

    let p_def_base = m_n_imports;
    let r_def_base = m_n_imports + p_n_defs;
    let rt_init_guard_idx = r_def_base + r_n_defs;

    // 3. Function index maps for R and P.
    // Find P's `__oxi_set_trap` helper so R's import 0 resolves to it.
    let set_trap_p_idx = p
        .exports
        .iter()
        .find(|(n, k, _)| n == SET_TRAP_EXPORT && *k == ExternalKind::Func)
        .map(|(_, _, i)| *i)
        .ok_or_else(|| err("linker: program module missing `__oxi_set_trap` helper"))?;
    if set_trap_p_idx < p_n_imports {
        return Err(err("linker: `__oxi_set_trap` must be a defined function"));
    }
    let set_trap_m_idx = p_def_base + (set_trap_p_idx - p_n_imports);

    let mut r_func_map: Vec<u32> = Vec::with_capacity((r_n_imports + r_n_defs) as usize);
    for (i, (m, f, _)) in r.func_imports.iter().enumerate() {
        if m == RT_MODULE && f == "oxi_set_trap" {
            r_func_map.push(set_trap_m_idx);
        } else {
            return Err(err(format!(
                "linker: unexpected runtime import #{i} `{m}`.`{f}`"
            )));
        }
    }
    for i in 0..r_n_defs {
        r_func_map.push(r_def_base + i);
    }

    // Map R's exported function names -> merged function indices.
    let mut r_export_funcs: HashMap<&str, u32> = HashMap::new();
    for (name, kind, idx) in &r.exports {
        if *kind == ExternalKind::Func {
            r_export_funcs.insert(name.as_str(), r_func_map[*idx as usize]);
        }
    }
    let r_rt_init_idx = *r_export_funcs
        .get(exports::RT_INIT)
        .ok_or_else(|| err("linker: runtime missing `oxi_rt_init`"))?;
    // Route both internal and exported `oxi_rt_init` through the static_end guard (BL03).
    r_export_funcs.insert(exports::RT_INIT, rt_init_guard_idx);

    let mut p_func_map: Vec<u32> = Vec::with_capacity((p_n_imports + p_n_defs) as usize);
    for (i, slot) in p_imp_target.iter().enumerate() {
        if let Some(new_idx) = slot {
            p_func_map.push(*new_idx);
        } else {
            let name = &p_rt_imp_names
                .iter()
                .find(|(idx, _)| *idx == i)
                .expect("rt import recorded")
                .1;
            // The sandbox boundary: a program's `oxi:rt` import must be a runtime ABI function (the code
            // generator's own imports) or an allow-listed `oxb_*` bridge export, with exactly the type of
            // the export it is wired to. Anything else (e.g. `oxi_free_bytes` named by a program) is refused.
            let allowed = if name.starts_with("oxb_") {
                oxiscript_ir::rt::bridge_sig(name).is_some()
                    || (matches!(sel, RtSel::Custom(_))
                        && (oxiscript_ir::rt::user_bridge_take_sig(name).is_some()
                            || custom_exports.iter().any(|s| *s == name)))
            } else {
                name == "oxi_str_from_f32"
                    || oxiscript_ir::rt::is_sched_import(name)
                    || name == "oxi_sched_deinit"
                    || exports::EXPORTS
                        .iter()
                        .any(|e| e.name == name && e.provider == Provider::Runtime && e.kind == AbiKind::Func)
            };
            if !allowed {
                return Err(err(format!(
                    "linker: `oxi:rt` import `{name}` is not an allow-listed runtime or bridge function"
                )));
            }
            let target = *r_export_funcs.get(name.as_str()).ok_or_else(|| {
                err(format!(
                    "linker: runtime does not export required function `{name}`"
                ))
            })?;
            let r_export_ty = {
                let ridx = r
                    .exports
                    .iter()
                    .find(|(n, k, _)| n == name && *k == ExternalKind::Func)
                    .map(|(_, _, i)| *i)
                    .ok_or_else(|| err(format!("linker: `{name}` is not a function of the runtime")))?;
                let ti = if ridx < r_n_imports {
                    r.func_imports[ridx as usize].2
                } else {
                    r.def_func_types[(ridx - r_n_imports) as usize]
                };
                &r.types[ti as usize]
            };
            if *r_export_ty != p.types[p.func_imports[i].2 as usize] {
                return Err(err(format!(
                    "linker: `oxi:rt` import `{name}` has a different Wasm type than the runtime export"
                )));
            }
            p_func_map.push(target);
        }
    }
    for i in 0..p_n_defs {
        p_func_map.push(p_def_base + i);
    }

    // 4. Global and data segment index maps.
    let p_n_globals = p.globals.len() as u32;
    let p_global_map: Vec<u32> = (0..p_n_globals).collect();
    let r_global_map: Vec<u32> = (0..r.globals.len() as u32)
        .map(|i| p_n_globals + i)
        .collect();

    let r_n_data = r.data_segments.len() as u32;
    let r_data_map: Vec<u32> = (0..r_n_data).collect();
    let p_data_map: Vec<u32> = (0..p.data_segments.len() as u32)
        .map(|i| r_n_data + i)
        .collect();

    let mut p_rm = Remapper {
        types: &p_type_map,
        funcs: &p_func_map,
        globals: &p_global_map,
        datas: &p_data_map,
    };
    let mut r_rm = Remapper {
        types: &r_type_map,
        funcs: &r_func_map,
        globals: &r_global_map,
        datas: &r_data_map,
    };

    // 5. Emit the single merged Core Wasm module.
    let mut out = Module::new();

    // Type section
    let mut ts = TypeSection::new();
    for (params, results) in &merged_types {
        ts.ty()
            .function(params.iter().copied(), results.iter().copied());
    }
    out.section(&ts);

    // Import section (host imports only)
    if !host_imports.is_empty() {
        let mut is = ImportSection::new();
        for (m, f, ti) in &host_imports {
            is.import(m, f, EntityType::Function(*ti));
        }
        out.section(&is);
    }

    // Function section
    let mut fs = FunctionSection::new();
    for &ti in &p.def_func_types {
        fs.function(p_type_map[ti as usize]);
    }
    for &ti in &r.def_func_types {
        fs.function(r_type_map[ti as usize]);
    }
    fs.function(rt_init_guard_ty);
    out.section(&fs);

    // Table section (single funcref table covering R's slots + P's closure targets)
    let nt = u64::from(p.table_len.max(r.table_len));
    let mut tabs = TableSection::new();
    tabs.table(TableType {
        element_type: RefType::FUNCREF,
        table64: false,
        minimum: nt,
        maximum: Some(nt),
        shared: false,
    });
    out.section(&tabs);

    // Memory section (single 32-bit memory)
    let min_pages = p.mem_min_pages.max(r.mem_min_pages).max(1);
    let mut mems = MemorySection::new();
    mems.memory(MemoryType {
        minimum: min_pages,
        maximum: None,
        memory64: false,
        shared: false,
        page_size_log2: None,
    });
    out.section(&mems);

    // Global section (P's globals, then R's globals)
    let mut gs = GlobalSection::new();
    for (gt, expr) in &p.globals {
        let ce = p_rm
            .const_expr(expr.clone())
            .map_err(|e| err(format!("linker: p global init: {e}")))?;
        gs.global(*gt, &ce);
    }
    for (gt, expr) in &r.globals {
        let ce = r_rm
            .const_expr(expr.clone())
            .map_err(|e| err(format!("linker: r global init: {e}")))?;
        gs.global(*gt, &ce);
    }
    out.section(&gs);

    // Export section: P's exports (minus internal `__oxi_set_trap`) + R's ABI func exports.
    let mut es = ExportSection::new();
    for (name, kind, idx) in &p.exports {
        if name == SET_TRAP_EXPORT {
            continue;
        }
        match kind {
            ExternalKind::Func => {
                es.export(name, ExportKind::Func, p_func_map[*idx as usize]);
            }
            ExternalKind::Global => {
                es.export(name, ExportKind::Global, p_global_map[*idx as usize]);
            }
            ExternalKind::Memory => {
                es.export(name, ExportKind::Memory, *idx);
            }
            ExternalKind::Table => {
                es.export(name, ExportKind::Table, *idx);
            }
            other => {
                return Err(err(format!("linker: unexpected export kind {other:?}")));
            }
        }
    }
    for spec in exports::EXPORTS
        .iter()
        .filter(|e| e.provider == Provider::Runtime && e.kind == AbiKind::Func)
    {
        let idx = *r_export_funcs
            .get(spec.name)
            .ok_or_else(|| err(format!("linker: missing runtime export `{}`", spec.name)))?;
        es.export(spec.name, ExportKind::Func, idx);
    }
    // Optional host-driven collection (see `exports::COLLECT_STEP`): the runtime's
    // `oxi_gc_step` / `oxi_gc_stat` under their ABI names. The runtime-internal names
    // themselves stay unexported.
    for (opt, internal) in [(exports::COLLECT_STEP, "oxi_gc_step"), (exports::COLLECT_STAT, "oxi_gc_stat")] {
        let idx = *r_export_funcs
            .get(internal)
            .ok_or_else(|| err(format!("linker: runtime missing `{internal}`")))?;
        es.export(opt, ExportKind::Func, idx);
    }
    out.section(&es);

    // Element section: R's active elements, then P's active elements.
    if !r.active_elems.is_empty() || !p.active_elems.is_empty() {
        let mut elems = ElementSection::new();
        for (off, funcs) in &r.active_elems {
            let remapped: Vec<u32> = funcs.iter().map(|&f| r_func_map[f as usize]).collect();
            elems.segment(ElementSegment {
                mode: wasm_encoder::ElementMode::Active {
                    table: None,
                    offset: &ConstExpr::i32_const(*off),
                },
                elements: Elements::Functions(Cow::Owned(remapped)),
            });
        }
        for (off, funcs) in &p.active_elems {
            let remapped: Vec<u32> = funcs.iter().map(|&f| p_func_map[f as usize]).collect();
            elems.segment(ElementSegment {
                mode: wasm_encoder::ElementMode::Active {
                    table: None,
                    offset: &ConstExpr::i32_const(*off),
                },
                elements: Elements::Functions(Cow::Owned(remapped)),
            });
        }
        out.section(&elems);
    }

    // DataCount section if either module uses passive data segments / memory.init.
    let total_data = (r.data_segments.len() + p.data_segments.len()) as u32;
    if r.has_data_count || p.has_data_count {
        out.section(&DataCountSection { count: total_data });
    }

    // Code section: P's bodies, then R's bodies, then the `oxi_rt_init` guard.
    let mut cs = CodeSection::new();
    for body in &p.bodies {
        cs.function(&reencode_body(&mut p_rm, body)?);
    }
    for body in &cached.bodies {
        cs.function(&reencode_preparsed(&mut r_rm, body)?);
    }
    let mut guard = Function::new([]);
    guard.instruction(&Instruction::LocalGet(2));
    guard.instruction(&Instruction::I32Const(static_end as i32));
    guard.instruction(&Instruction::I32LtU);
    guard.instruction(&Instruction::If(BlockType::Empty));
    guard.instruction(&Instruction::I32Const(64)); // T_BAD_TYPEDESC
    guard.instruction(&Instruction::Call(set_trap_m_idx));
    guard.instruction(&Instruction::Unreachable);
    guard.instruction(&Instruction::End);
    guard.instruction(&Instruction::LocalGet(0));
    guard.instruction(&Instruction::LocalGet(1));
    guard.instruction(&Instruction::LocalGet(2));
    guard.instruction(&Instruction::Call(r_rt_init_idx));
    guard.instruction(&Instruction::End);
    cs.function(&guard);
    out.section(&cs);

    // Data section: R's data segments, then P's data segments.
    let mut ds = DataSection::new();
    for (off, data) in &r.data_segments {
        match off {
            Some(o) => {
                ds.active(0, &ConstExpr::i32_const(*o), data.iter().copied());
            }
            None => {
                ds.passive(data.iter().copied());
            }
        }
    }
    for (off, data) in &p.data_segments {
        match off {
            Some(o) => {
                ds.active(0, &ConstExpr::i32_const(*o), data.iter().copied());
            }
            None => {
                ds.passive(data.iter().copied());
            }
        }
    }
    // BL2-06: the runtime's allocator starts at its own `__heap_base` until
    // `oxi_rt_init` runs, which in a merged module is inside the program's static
    // data. Patch its `oxi_rt_floor` word (zero-initialised `.bss`, so no segment of
    // the runtime covers it) to the end of static data: an allocation before
    // `oxi_init` then lands above it.
    let floor_addr = {
        let (_, _, gi) = r
            .exports
            .iter()
            .find(|(n, k, _)| n == "oxi_rt_floor" && *k == ExternalKind::Global)
            .ok_or_else(|| err("linker: runtime missing global export `oxi_rt_floor`"))?;
        let (_, expr) = r
            .globals
            .get(*gi as usize)
            .ok_or_else(|| err("linker: `oxi_rt_floor` global index out of range"))?;
        eval_const_i32(expr)?
    };
    let floor = static_end.wrapping_add(7) & !7;
    ds.active(0, &ConstExpr::i32_const(floor_addr), floor.to_le_bytes());
    out.section(&ds);

    // Custom section: preserve `oxi.manifest` from P.
    for (name, data) in &p.custom_sections {
        if *name == MANIFEST_SECTION {
            out.section(&CustomSection {
                name: Cow::Borrowed(*name),
                data: Cow::Borrowed(*data),
            });
        }
    }

    let bytes = out.finish();
    if bytes.len() > (1 << 28) {
        return Err(Diagnostic::new(E_LIMIT, "output module too large", None));
    }
    Ok((bytes, (p_n_defs + r_n_defs + 1) as usize))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_runtime_lowers_trunc_sat_and_passes_strict_abi_validation() {
        // Parse the real embedded runtime, inject a synthetic function containing all 8
        // `trunc_sat` instructions into a cloned module, and verify `inspect_runtime_bytes`
        // lowers every `trunc_sat` op into Core Wasm without mutating/caching anything.
        let mut r = parse_module(RUNTIME_WASM).expect("parse runtime");
        let ti = r.types.len() as u32;
        r.types.push((vec![ValType::F64, ValType::F32], vec![ValType::I32]));
        r.def_func_types.push(ti);

        let mut bodies: Vec<PreparsedBody<'_>> = r
            .bodies
            .iter()
            .map(|b| {
                let locals = b
                    .get_locals_reader()
                    .unwrap()
                    .into_iter()
                    .collect::<Result<Vec<_>, _>>()
                    .unwrap()
                    .into_iter()
                    .map(|(c, vt)| (c, conv_val_type(vt).unwrap()))
                    .collect();
                let ops = b
                    .get_operators_reader()
                    .unwrap()
                    .into_iter()
                    .collect::<Result<Vec<_>, _>>()
                    .unwrap();
                PreparsedBody { locals, ops }
            })
            .collect();

        bodies.push(PreparsedBody {
            locals: Vec::new(),
            ops: vec![
                Operator::LocalGet { local_index: 1 },
                Operator::I32TruncSatF32S,
                Operator::Drop,
                Operator::LocalGet { local_index: 1 },
                Operator::I32TruncSatF32U,
                Operator::Drop,
                Operator::LocalGet { local_index: 0 },
                Operator::I32TruncSatF64S,
                Operator::Drop,
                Operator::LocalGet { local_index: 0 },
                Operator::I32TruncSatF64U,
                Operator::Drop,
                Operator::LocalGet { local_index: 1 },
                Operator::I64TruncSatF32S,
                Operator::Drop,
                Operator::LocalGet { local_index: 1 },
                Operator::I64TruncSatF32U,
                Operator::Drop,
                Operator::LocalGet { local_index: 0 },
                Operator::I64TruncSatF64S,
                Operator::Drop,
                Operator::LocalGet { local_index: 0 },
                Operator::I64TruncSatF64U,
                Operator::I32WrapI64,
                Operator::End,
            ],
        });

        let encode_parsed = |r: &ParsedModule<'_>, bodies: &[PreparsedBody<'_>]| -> Vec<u8> {
            let mut m = Module::new();
            let mut ts = TypeSection::new();
            for (ps, rs) in &r.types {
                ts.ty().function(ps.iter().copied(), rs.iter().copied());
            }
            m.section(&ts);
            let mut is = ImportSection::new();
            for (md, f, ti) in &r.func_imports {
                is.import(md, f, EntityType::Function(*ti));
            }
            m.section(&is);
            let mut fs = FunctionSection::new();
            for &ti in &r.def_func_types {
                fs.function(ti);
            }
            m.section(&fs);
            let mut tabs = TableSection::new();
            tabs.table(TableType {
                element_type: RefType::FUNCREF,
                table64: false,
                minimum: u64::from(r.table_len),
                maximum: Some(u64::from(r.table_len)),
                shared: false,
            });
            m.section(&tabs);
            let mut mems = MemorySection::new();
            mems.memory(MemoryType {
                minimum: r.mem_min_pages,
                maximum: None,
                memory64: false,
                shared: false,
                page_size_log2: None,
            });
            m.section(&mems);
            let max_idx = r
                .types
                .len()
                .max(r.globals.len())
                .max(r.def_func_types.len() + r.func_imports.len())
                .max(r.data_segments.len()) as u32;
            let id_map: Vec<u32> = (0..max_idx).collect();
            let mut id_rm = Remapper {
                types: &id_map,
                funcs: &id_map,
                globals: &id_map,
                datas: &id_map,
            };
            let mut gs = GlobalSection::new();
            for (gt, expr) in &r.globals {
                let ce = id_rm.const_expr(expr.clone()).unwrap();
                gs.global(*gt, &ce);
            }
            m.section(&gs);
            let mut es = ExportSection::new();
            for (name, kind, idx) in &r.exports {
                let ek = match kind {
                    ExternalKind::Func => ExportKind::Func,
                    ExternalKind::Global => ExportKind::Global,
                    ExternalKind::Memory => ExportKind::Memory,
                    ExternalKind::Table => ExportKind::Table,
                    other => panic!("unexpected kind {other:?}"),
                };
                es.export(name, ek, *idx);
            }
            m.section(&es);
            if !r.active_elems.is_empty() {
                let mut elems = ElementSection::new();
                for (off, funcs) in &r.active_elems {
                    elems.segment(ElementSegment {
                        mode: wasm_encoder::ElementMode::Active {
                            table: None,
                            offset: &ConstExpr::i32_const(*off),
                        },
                        elements: Elements::Functions(Cow::Borrowed(funcs)),
                    });
                }
                m.section(&elems);
            }
            let mut cs = CodeSection::new();
            for b in bodies {
                cs.function(&reencode_preparsed(&mut id_rm, b).unwrap());
            }
            m.section(&cs);
            let mut ds = DataSection::new();
            for (off, data) in &r.data_segments {
                match off {
                    Some(o) => {
                        ds.active(0, &ConstExpr::i32_const(*o), data.iter().copied());
                    }
                    None => {
                        ds.passive(data.iter().copied());
                    }
                }
            }
            m.section(&ds);
            m.finish()
        };

        // Raw custom runtime containing `trunc_sat`: rejected by strict ABI validation,
        // accepted and lowered by `inspect_runtime_bytes` / `RtSel::Custom`.
        let raw_custom_bytes = encode_parsed(&r, &bodies);
        assert!(crate::validate(&raw_custom_bytes).is_err());

        let orig_defs = r.def_func_types.len();
        let rt_info = inspect_runtime_bytes(&raw_custom_bytes).expect("inspect custom runtime with trunc_sat");
        assert_eq!(rt_info.parsed.def_func_types.len(), orig_defs + 8);
        assert_eq!(rt_info.bodies.len(), orig_defs + 8);
        for b in &rt_info.bodies {
            for op in &b.ops {
                assert!(
                    !matches!(
                        op,
                        Operator::I32TruncSatF32S
                            | Operator::I32TruncSatF32U
                            | Operator::I32TruncSatF64S
                            | Operator::I32TruncSatF64U
                            | Operator::I64TruncSatF32S
                            | Operator::I64TruncSatF32U
                            | Operator::I64TruncSatF64S
                            | Operator::I64TruncSatF64U
                    ),
                    "unlowered trunc_sat op remained: {op:?}"
                );
            }
        }
        let lowered_bytes = encode_parsed(&rt_info.parsed, &rt_info.bodies);
        crate::validate(&lowered_bytes).expect("lowered custom runtime passes strict ABI validation");
        assert!(runtime_layout(RtSel::Custom(&raw_custom_bytes)).is_ok());
    }
}
