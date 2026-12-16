//! Static look at a module before anything is translated: what it imports and exports, what it
//! needs, and whether the native path may build it. Everything the generated C names comes from
//! here or from the IDL, never from free text of the wasm.

use oxiscript_abi::idl::Interface;
use oxiscript_abi::manifest::{Manifest, MANIFEST_SECTION, MAX_NEEDS};
use oxiscript_abi::WasmTy;
use wasmparser::{CompositeInnerType, ExternalKind, Parser, Payload, TypeRef, WasmFeatures};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sig {
    pub params: Vec<WasmTy>,
    pub results: Vec<WasmTy>,
}

#[derive(Clone, Debug)]
#[allow(clippy::struct_excessive_bools)]
pub struct ModuleInfo {
    pub manifest: Manifest,
    /// Function imports in import-section order: `(module, name, signature)`.
    pub imports: Vec<(String, String, Sig)>,
    /// Exported functions.
    pub exports: Vec<(String, Sig)>,
    pub exports_trap_kind: bool,
    pub exports_budget: bool,
    pub exports_depth: bool,
    pub exports_unlimited: bool,
    pub exports_memory: bool,
    pub exports_scratch_ptr: bool,
    pub exports_scratch_cap: bool,
    /// Initial size of the (single) memory in pages.
    pub initial_pages: u32,
    /// Sum of initial table element counts (used by `--target micro` pre-flight heap sizing).
    pub initial_table_elements: u64,
}

fn conv(t: wasmparser::ValType) -> Result<WasmTy, String> {
    match t {
        wasmparser::ValType::I32 => Ok(WasmTy::I32),
        wasmparser::ValType::I64 => Ok(WasmTy::I64),
        wasmparser::ValType::F32 => Ok(WasmTy::F32),
        wasmparser::ValType::F64 => Ok(WasmTy::F64),
        other => Err(format!("value type {other:?} is not part of the device base")),
    }
}

/// The feature set of the Device base (ABI 1.0): MVP, multi-value, bulk memory, sign extension.
pub fn device_base() -> WasmFeatures {
    WasmFeatures::WASM1 | WasmFeatures::MULTI_VALUE | WasmFeatures::BULK_MEMORY | WasmFeatures::SIGN_EXTENSION
}

pub fn inspect(wasm: &[u8]) -> Result<ModuleInfo, String> {
    wasmparser::Validator::new_with_features(device_base()).validate_all(wasm).map_err(|e| format!("module does not validate against the device base: {e}"))?;
    let mut manifest = None;
    let mut types: Vec<Sig> = Vec::new();
    let mut func_types: Vec<u32> = Vec::new(); // all functions, imports first
    let mut imports_raw: Vec<(String, String, u32)> = Vec::new();
    let mut exports_raw: Vec<(String, u32)> = Vec::new();
    let (
        mut exports_trap_kind,
        mut exports_budget,
        mut exports_depth,
        mut exports_unlimited,
        mut exports_memory,
        mut exports_scratch_ptr,
        mut exports_scratch_cap,
    ) = (false, false, false, false, false, false, false);
    let mut initial_pages = 0u32;
    let mut initial_table_elements = 0u64;
    let mut memories = 0u32;
    for payload in Parser::new(0).parse_all(wasm) {
        match payload.map_err(|e| e.to_string())? {
            Payload::CustomSection(c) if c.name() == MANIFEST_SECTION => {
                let text = std::str::from_utf8(c.data()).map_err(|_| "manifest is not UTF-8".to_string())?;
                manifest = Some(Manifest::parse(text).map_err(|e| e.to_string())?);
            }
            Payload::TypeSection(r) => {
                for rg in r {
                    for st in rg.map_err(|e| e.to_string())?.into_types() {
                        if let CompositeInnerType::Func(ft) = st.composite_type.inner {
                            let p = ft.params().iter().map(|t| conv(*t)).collect::<Result<Vec<_>, _>>();
                            let q = ft.results().iter().map(|t| conv(*t)).collect::<Result<Vec<_>, _>>();
                            // a non-numeric signature is only an error when something uses it; keep a placeholder
                            types.push(match (p, q) {
                                (Ok(params), Ok(results)) => Sig { params, results },
                                _ => Sig { params: vec![], results: vec![WasmTy::I32; 99] },
                            });
                        } else {
                            return Err("only function types are allowed".into());
                        }
                    }
                }
            }
            Payload::ImportSection(r) => {
                for imp in r {
                    let imp = imp.map_err(|e| e.to_string())?;
                    let TypeRef::Func(t) = imp.ty else { return Err(format!("import `{}`.`{}` is not a function", imp.module, imp.name)) };
                    func_types.push(t);
                    imports_raw.push((imp.module.to_string(), imp.name.to_string(), t));
                }
            }
            Payload::FunctionSection(r) => {
                for t in r {
                    func_types.push(t.map_err(|e| e.to_string())?);
                }
            }
            Payload::MemorySection(r) => {
                for m in r {
                    let m = m.map_err(|e| e.to_string())?;
                    if m.memory64 || m.shared {
                        return Err("memory64 and shared memories are not supported by the native path".into());
                    }
                    memories += 1;
                    initial_pages = u32::try_from(m.initial).map_err(|_| "memory too large".to_string())?;
                }
            }
            // wasmi loads with `allow_start_fn(false)`: refuse like it (OXS-E0408). A start function would run
            // inside w2c2's Instantiate, before the memory ceiling is applied.
            Payload::StartSection { .. } => return Err("OXS-E0408: a start section is not allowed (ABI 1.0)".into()),
            Payload::TableSection(r) => {
                for t in r {
                    let t = t.map_err(|e| e.to_string())?;
                    if t.ty.table64 || t.ty.shared {
                        return Err("table64 and shared tables are not allowed (ABI 1.0)".into());
                    }
                    // `Limits::max_table_elements`: wasmi refuses the instantiation (OXS-E0409); w2c2 would `calloc` it unchecked
                    if t.ty.initial > u64::from(oxiscript_runtime::Limits::default().max_table_elements) {
                        return Err(format!("OXS-E0409: a table of {} elements is above the limit of {}", t.ty.initial, oxiscript_runtime::Limits::default().max_table_elements));
                    }
                    initial_table_elements = initial_table_elements.saturating_add(t.ty.initial);
                }
            }
            Payload::ExportSection(r) => {
                for e in r {
                    let e = e.map_err(|e| e.to_string())?;
                    match e.kind {
                        ExternalKind::Func => exports_raw.push((e.name.to_string(), e.index)),
                        ExternalKind::Global if e.name == oxiscript_abi::exports::TRAP_KIND => exports_trap_kind = true,
                        ExternalKind::Global if e.name == oxiscript_abi::exports::BUDGET => exports_budget = true,
                        ExternalKind::Global if e.name == oxiscript_abi::exports::DEPTH => exports_depth = true,
                        ExternalKind::Global if e.name == oxiscript_abi::exports::UNLIMITED => exports_unlimited = true,
                        ExternalKind::Global if e.name == oxiscript_abi::exports::SCRATCH_PTR => exports_scratch_ptr = true,
                        ExternalKind::Global if e.name == oxiscript_abi::exports::SCRATCH_CAP => exports_scratch_cap = true,
                        ExternalKind::Memory if e.name == oxiscript_abi::exports::MEMORY => exports_memory = true,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    let manifest = manifest.ok_or("no `oxi.manifest` section")?;
    if memories != 1 {
        return Err(format!("expected exactly one memory, found {memories}"));
    }
    let sig_of = |ty: u32| -> Result<Sig, String> {
        let s = types.get(ty as usize).ok_or("bad type index")?;
        if s.results.len() > 8 {
            return Err("a signature uses a value type outside the device base".into());
        }
        Ok(s.clone())
    };
    let imports = imports_raw.iter().map(|(m, n, t)| Ok((m.clone(), n.clone(), sig_of(*t)?))).collect::<Result<Vec<_>, String>>()?;
    let mut exports = Vec::new();
    for (n, idx) in exports_raw {
        let t = *func_types.get(idx as usize).ok_or("bad function index in the export section")?;
        if let Ok(s) = sig_of(t) {
            exports.push((n, s));
        }
    }
    Ok(ModuleInfo {
        manifest,
        imports,
        exports,
        exports_trap_kind,
        exports_budget,
        exports_depth,
        exports_unlimited,
        exports_memory,
        exports_scratch_ptr,
        exports_scratch_cap,
        initial_pages,
        initial_table_elements,
    })
}

fn is_ident(s: &str) -> bool {
    !s.is_empty() && s.len() <= 96 && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

/// Fail-closed: refuse everything the native host does not provide, with a message that says what.
/// `provided`: the interfaces the host library implements.
pub fn check_supported(info: &ModuleInfo, provided: &[Interface]) -> Result<(), String> {
    check_supported_for(info, provided, "the native host (host:log, host:state, host:timer)")
}

/// Fail-closed check for `--target micro`: refuses any host interface other than `host:log@1` and `host:state@1`.
pub fn check_supported_micro(info: &ModuleInfo, provided: &[Interface]) -> Result<(), String> {
    check_supported_for(info, provided, "`--target micro` (supported: host:log@1, host:state@1)")
}

fn check_supported_for(info: &ModuleInfo, provided: &[Interface], target_desc: &str) -> Result<(), String> {
    if !info.manifest.features.is_empty() {
        return Err(format!("manifest declares Wasm features ({}); the native path builds the device base only", info.manifest.features.iter().map(|f| f.name()).collect::<Vec<_>>().join(" ")));
    }
    if info.manifest.needs.len() > MAX_NEEDS {
        return Err("too many needs".into());
    }
    if !info.exports_trap_kind || !info.exports_memory {
        return Err("module lacks the `memory` or `oxi_trap_kind` export (not an OxiScript module)".into());
    }
    for n in &info.manifest.needs {
        let key = format!("{}@{}", n.module, n.version);
        if !provided.iter().any(|i| i.import_module() == key) {
            // the native host has the scheduler pump; the micro target's C host does not (yet)
            let why = if n.module == "host:timer" && target_desc.starts_with("`--target micro`") {
                "; timers and awaitable operations need the scheduler pump (`oxi_tick`), which the micro target does not have yet"
            } else {
                ""
            };
            return Err(format!("needs `{key}`, which {target_desc} does not provide{why}"));
        }
    }
    for (m, n, sig) in &info.imports {
        let itf = provided.iter().find(|i| i.import_module() == *m).ok_or_else(|| format!("import from `{m}`: {target_desc} does not provide it"))?;
        if !info.manifest.needs.iter().any(|x| format!("{}@{}", x.module, x.version) == *m) {
            return Err(format!("import from `{m}` is not in the manifest's needs"));
        }
        let f = itf.fns.iter().find(|f| f.name == *n).ok_or_else(|| format!("`{m}`.`{n}` is not a function of the interface"))?;
        // the native host delivers callbacks through the scheduler pump; the micro target's C host has no pump yet
        if target_desc.starts_with("`--target micro`") && f.params.iter().any(|p| matches!(p.ty, oxiscript_abi::idl::IdlTy::Callback(_))) {
            return Err(format!("`{m}`.`{n}` takes a callback; {target_desc} has no scheduler pump for callbacks yet"));
        }
        let w = itf.wasm_imports().into_iter().find(|w| w.name == *n).expect("fn of the interface");
        if w.params != sig.params || w.results != sig.results {
            return Err(format!("`{m}`.`{n}`: the module's signature differs from the IDL's"));
        }
        if !is_ident(n) {
            return Err("odd import name".into());
        }
    }
    let expected_cbs: Vec<_> = info
        .manifest
        .needs
        .iter()
        .filter_map(|n| {
            let key = format!("{}@{}", n.module, n.version);
            provided.iter().find(|i| i.import_module() == key)
        })
        .flat_map(Interface::wasm_callback_exports)
        .collect();
    for (n, sig) in &info.exports {
        if n.starts_with(oxiscript_abi::exports::CALLBACK_PREFIX) {
            let Some(cb) = expected_cbs.iter().find(|c| c.name == *n) else {
                return Err(format!("export `{}` is not a callback of a needed interface", n.escape_debug()));
            };
            if cb.params != sig.params || cb.results != sig.results {
                return Err(format!("callback export `{}`: signature differs from IDL", n.escape_debug()));
            }
        } else if !is_ident(n) {
            return Err(format!("export name `{}` is not a plain identifier", n.escape_debug()));
        }
    }
    let init = info.exports.iter().find(|(n, _)| n == oxiscript_abi::exports::INIT).ok_or("no `oxi_init` export")?;
    if init.1.params.len() != info.manifest.needs.len() || init.1.params.iter().any(|t| *t != WasmTy::I32) || !init.1.results.is_empty() {
        return Err("`oxi_init` does not take one i32 handle per need".into());
    }
    Ok(())
}
