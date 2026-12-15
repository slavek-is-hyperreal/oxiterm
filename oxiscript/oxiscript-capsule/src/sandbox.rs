//! One capsule: a core Wasm module in its own wasmi `Engine` and `Store`, with its own memory, fuel,
//! memory cap and wall-clock limit. Nothing is shared with the host program or with other capsules:
//! arguments and results are copied through the capsule's memory, the only import it can have is the
//! `log` capability when the manifest granted it, and any failure inside (a trap, running out of fuel,
//! memory or time, a broken ABI contract) marks the capsule failed and is reported to the caller as a
//! [`CapsuleFailed`]; the host process and the calling program carry on. A failed capsule refuses calls
//! until [`Capsule::restart`] builds a fresh instance (new memory, new globals; nothing survives).

use crate::abi::{Abi, AbiError, Flat, FlatTy, Lower, Val};
use crate::wire;
use crate::wit::{self, Func as WitFunc, Wit};
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};
use wasmi::{
    errors::LimiterError, CompilationMode, Config, Engine, EnforcedLimits, Func, Linker, Memory, Module, ResourceLimiter, ResumableCall, Store, StoreLimits,
    StoreLimitsBuilder, TrapCode, Val as WVal, ValType,
};

/// Fuel handed to the engine at a time, so the wall clock is looked at between slices.
const FUEL_SLICE: u64 = 200_000;
/// The import module and name of the only capability a capsule can be given in this slice.
pub const LOG_MODULE: &str = "oxi:capsule/log";
pub const LOG_FN: &str = "write";
const LOG_LINE_MAX: usize = 1024;
const LOG_LINES_MAX: usize = 256;

/// The limits of one capsule (a capsule's own, never the program's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CapsuleLimits {
    /// Instructions per call (all of a call's work: placing the arguments, the function, reading the result).
    pub fuel: u64,
    /// Linear memory cap in MiB; also the most the module may declare as initial memory.
    pub memory_mib: u32,
    /// Wall-clock limit of one call in milliseconds (0 = none: fuel alone decides).
    pub time_ms: u64,
    /// Most bytes of arguments or of a result crossing the boundary.
    pub max_payload: u32,
}

impl Default for CapsuleLimits {
    fn default() -> Self {
        CapsuleLimits { fuel: 10_000_000, memory_mib: 16, time_ms: 5_000, max_payload: 1 << 20 }
    }
}

impl CapsuleLimits {
    /// The hard maxima the host accepts from a manifest.
    pub const MAX_FUEL: u64 = 1 << 40;
    pub const MAX_MEMORY_MIB: u32 = 1024;
    pub const MAX_TIME_MS: u64 = 600_000;
    pub const MAX_PAYLOAD: u32 = 16 << 20;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailKind {
    /// The module trapped (unreachable, out of bounds, division by zero, stack overflow, ...).
    Trap,
    OutOfFuel,
    OutOfMemory,
    TimeLimit,
    /// The module broke the ABI contract (a bad pointer, invalid UTF-8, a missing allocator, ...).
    Abi,
    /// An earlier failure left the capsule stopped; `restart` it.
    NotRunning,
}

impl FailKind {
    /// The host status the capability returns (host codes start at 16).
    pub fn status(self) -> i32 {
        match self {
            FailKind::Trap => 16,
            FailKind::OutOfFuel => 17,
            FailKind::OutOfMemory => 18,
            FailKind::TimeLimit => 19,
            FailKind::Abi => 20,
            FailKind::NotRunning => 21,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            FailKind::Trap => "trap",
            FailKind::OutOfFuel => "out_of_fuel",
            FailKind::OutOfMemory => "out_of_memory",
            FailKind::TimeLimit => "time_limit",
            FailKind::Abi => "abi",
            FailKind::NotRunning => "not_running",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapsuleFailed {
    pub kind: FailKind,
    pub message: String,
}

impl fmt::Display for CapsuleFailed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "capsule failed ({}): {}", self.kind.name(), self.message)
    }
}

impl std::error::Error for CapsuleFailed {}

/// Why a call did not produce a result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallError {
    /// The caller's fault (unknown function, malformed argument bytes, payload over the limit): the capsule is untouched.
    BadCall(String),
    /// The capsule failed (or was already stopped).
    Failed(CapsuleFailed),
}

/// Why a capsule could not be loaded at all (nothing ran, or its start-up failed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadError(pub String);

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LoadError {}

/// Everything needed to build a capsule.
pub struct CapsuleSpec<'a> {
    pub name: &'a str,
    pub wasm: &'a [u8],
    pub wit: &'a str,
    pub limits: CapsuleLimits,
    /// Capabilities granted to the capsule (this slice: only `"log"`).
    pub needs: &'a [String],
}

struct Ctx {
    limits: StoreLimits,
    denied_growth: bool,
    reserve: u64,
    log: Vec<String>,
    log_dropped: u64,
}

impl ResourceLimiter for Ctx {
    fn memory_growing(&mut self, current: usize, desired: usize, maximum: Option<usize>) -> Result<bool, LimiterError> {
        let ok = self.limits.memory_growing(current, desired, maximum)?;
        if !ok {
            self.denied_growth = true;
        }
        Ok(ok)
    }
    fn table_growing(&mut self, current: usize, desired: usize, maximum: Option<usize>) -> Result<bool, LimiterError> {
        let ok = self.limits.table_growing(current, desired, maximum)?;
        if !ok {
            self.denied_growth = true;
        }
        Ok(ok)
    }
    fn instances(&self) -> usize {
        self.limits.instances()
    }
    fn tables(&self) -> usize {
        self.limits.tables()
    }
    fn memories(&self) -> usize {
        self.limits.memories()
    }
}

struct Live {
    store: Store<Ctx>,
    memory: Memory,
    realloc: Option<Func>,
    /// One core function per WIT export, same order as `Wit::exports`.
    funcs: Vec<Func>,
    posts: Vec<Option<Func>>,
}

pub struct Capsule {
    pub name: String,
    wit: Arc<Wit>,
    engine: Engine,
    module: Module,
    limits: CapsuleLimits,
    log_granted: bool,
    live: Option<Live>,
    failure: Option<CapsuleFailed>,
    last_fuel: u64,
    restarts: u32,
}

fn engine_config() -> Config {
    // The same strict feature set as the program runtime: MVP + multi-value + bulk memory + sign extension.
    let mut c = Config::default();
    c.consume_fuel(true)
        .floats(true)
        .wasm_mutable_global(true)
        .wasm_sign_extension(true)
        .wasm_multi_value(true)
        .wasm_bulk_memory(true)
        .wasm_saturating_float_to_int(false)
        .wasm_reference_types(false)
        .wasm_tail_call(false)
        .wasm_extended_const(false)
        .wasm_multi_memory(false)
        .wasm_simd(false)
        .wasm_relaxed_simd(false)
        .wasm_memory64(false)
        .wasm_custom_page_sizes(false)
        .wasm_wide_arithmetic(false)
        .allow_start_fn(false)
        .compilation_mode(CompilationMode::Eager)
        .enforced_limits(EnforcedLimits::default())
        .set_max_recursion_depth(512)
        .set_min_stack_height(1000)
        .set_max_stack_height(256 * 1024);
    c
}

fn flat_to_val(f: Flat) -> WVal {
    match f.ty {
        FlatTy::I32 => WVal::I32(f.bits as u32 as i32),
        FlatTy::I64 => WVal::I64(f.bits as i64),
        FlatTy::F32 => WVal::F32(f32::from_bits(f.bits as u32).into()),
        FlatTy::F64 => WVal::F64(f64::from_bits(f.bits).into()),
    }
}

fn val_to_flat(v: &WVal) -> Option<Flat> {
    Some(match v {
        WVal::I32(x) => Flat { ty: FlatTy::I32, bits: u64::from(*x as u32) },
        WVal::I64(x) => Flat { ty: FlatTy::I64, bits: *x as u64 },
        WVal::F32(x) => Flat { ty: FlatTy::F32, bits: u64::from(f32::from(*x).to_bits()) },
        WVal::F64(x) => Flat { ty: FlatTy::F64, bits: f64::from(*x).to_bits() },
        _ => return None,
    })
}

fn val_ty(t: FlatTy) -> ValType {
    match t {
        FlatTy::I32 => ValType::I32,
        FlatTy::I64 => ValType::I64,
        FlatTy::F32 => ValType::F32,
        FlatTy::F64 => ValType::F64,
    }
}

fn zero(t: &ValType) -> WVal {
    match t {
        ValType::I64 => WVal::I64(0),
        ValType::F32 => WVal::F32(0.0f32.into()),
        ValType::F64 => WVal::F64(0.0f64.into()),
        _ => WVal::I32(0),
    }
}

fn failed(kind: FailKind, message: impl Into<String>) -> CapsuleFailed {
    CapsuleFailed { kind, message: message.into() }
}

fn first_line(s: &str) -> String {
    let l = s.lines().next().unwrap_or("");
    oxiscript_abi::sanitize::sanitize_terminal(&l.chars().take(240).collect::<String>())
}

/// Candidate core export names of a WIT function, most specific first.
fn export_names(wit: &Wit, f: &WitFunc) -> Vec<String> {
    let mut v = Vec::new();
    if let (Some(pkg), Some(i)) = (&wit.package, &f.interface) {
        v.push(format!("{pkg}/{i}#{}", f.name));
    }
    if let Some(i) = &f.interface {
        v.push(format!("{i}#{}", f.name));
    }
    v.push(f.name.clone());
    v
}

impl Capsule {
    /// Parse and validate the WIT file and the module, instantiate once. Every contract violation is a
    /// [`LoadError`] naming what is missing; nothing of the module has run before this returns except
    /// its `_initialize` export (a WASI reactor's constructor), which runs under the capsule's fuel.
    pub fn load(spec: &CapsuleSpec<'_>) -> Result<Capsule, LoadError> {
        let wit = wit::parse(spec.wit).map_err(|e| LoadError(format!("capsule `{}`: {e}", spec.name)))?;
        let l = spec.limits;
        if l.fuel == 0 || l.fuel > CapsuleLimits::MAX_FUEL || l.memory_mib == 0 || l.memory_mib > CapsuleLimits::MAX_MEMORY_MIB || l.time_ms > CapsuleLimits::MAX_TIME_MS || l.max_payload == 0 || l.max_payload > CapsuleLimits::MAX_PAYLOAD {
            return Err(LoadError(format!(
                "capsule `{}`: limits out of range (fuel 1..={}, memory 1..={} MiB, time 0..={} ms, payload 1..={} bytes)",
                spec.name,
                CapsuleLimits::MAX_FUEL,
                CapsuleLimits::MAX_MEMORY_MIB,
                CapsuleLimits::MAX_TIME_MS,
                CapsuleLimits::MAX_PAYLOAD
            )));
        }
        let mut log_granted = false;
        for n in spec.needs {
            match n.as_str() {
                "log" => log_granted = true,
                other => {
                    return Err(LoadError(format!(
                        "capsule `{}`: `needs` entry `{other}` is not available (this slice can grant only `log`)",
                        spec.name
                    )))
                }
            }
        }
        let engine = Engine::new(&engine_config());
        let module = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Module::new(&engine, spec.wasm)))
            .map_err(|_| LoadError(format!("capsule `{}`: the engine panicked on this module", spec.name)))?
            .map_err(|e| LoadError(format!("capsule `{}`: not a valid core Wasm module: {}", spec.name, first_line(&e.to_string()))))?;
        let mut c = Capsule {
            name: spec.name.to_string(),
            wit: Arc::new(wit),
            engine,
            module,
            limits: l,
            log_granted,
            live: None,
            failure: None,
            last_fuel: 0,
            restarts: 0,
        };
        // Imports: only what was granted. An import of anything else is refused here, before it could be called.
        for imp in c.module.imports() {
            let ok = c.log_granted && imp.module() == LOG_MODULE && imp.name() == LOG_FN;
            if !ok {
                let hint = if imp.module() == LOG_MODULE {
                    "add `needs = [\"log\"]` to the capsule in oxi.toml".to_string()
                } else {
                    "a capsule can only import the capabilities its manifest entry grants".to_string()
                };
                return Err(LoadError(format!(
                    "capsule `{}` imports `{}` `{}`, which it was not given ({hint})",
                    spec.name,
                    first_line(imp.module()),
                    first_line(imp.name())
                )));
            }
        }
        match c.instantiate() {
            Ok(live) => c.live = Some(live),
            Err(e) => return Err(LoadError(format!("capsule `{}`: {e}", spec.name))),
        }
        Ok(c)
    }

    pub fn wit(&self) -> &Wit {
        &self.wit
    }

    pub fn is_running(&self) -> bool {
        self.live.is_some() && self.failure.is_none()
    }

    pub fn failure(&self) -> Option<&CapsuleFailed> {
        self.failure.as_ref()
    }

    /// Fuel the last call used (all of it, also when it failed).
    pub fn last_fuel_used(&self) -> u64 {
        self.last_fuel
    }

    pub fn restarts(&self) -> u32 {
        self.restarts
    }

    pub fn limits(&self) -> CapsuleLimits {
        self.limits
    }

    /// Lines the capsule wrote through its `log` capability since the last drain (bounded).
    pub fn take_log(&mut self) -> Vec<String> {
        self.live.as_mut().map(|l| std::mem::take(&mut l.store.data_mut().log)).unwrap_or_default()
    }

    fn deadline(&self) -> Option<Instant> {
        (self.limits.time_ms > 0).then(|| Instant::now() + Duration::from_millis(self.limits.time_ms))
    }

    fn instantiate(&self) -> Result<Live, CapsuleFailed> {
        let l = self.limits;
        let data = Ctx {
            limits: StoreLimitsBuilder::new()
                .memory_size(l.memory_mib as usize * 1024 * 1024)
                .table_elements(100_000)
                .instances(1)
                .memories(1)
                .tables(1)
                .trap_on_grow_failure(false)
                .build(),
            denied_growth: false,
            reserve: 0,
            log: Vec::new(),
            log_dropped: 0,
        };
        let mut store = Store::new(&self.engine, data);
        store.limiter(|c| c);
        let mut linker: Linker<Ctx> = Linker::new(&self.engine);
        if self.log_granted {
            linker
                .func_wrap(LOG_MODULE, LOG_FN, |mut caller: wasmi::Caller<'_, Ctx>, _level: i32, ptr: i32, len: i32| -> Result<(), wasmi::Error> {
                    let mem = caller.get_export("memory").and_then(wasmi::Extern::into_memory);
                    let Some(mem) = mem else { return Err(wasmi::Error::new("log: the capsule exports no memory")) };
                    let (p, n) = (ptr as u32 as usize, (len as u32 as usize).min(LOG_LINE_MAX));
                    let data = mem.data(&caller);
                    let end = p.checked_add(n).filter(|&e| e <= data.len());
                    let Some(end) = end else { return Err(wasmi::Error::new("log: message outside the capsule's memory")) };
                    let line = oxiscript_abi::sanitize::sanitize_terminal(&String::from_utf8_lossy(&data[p..end]));
                    let ctx = caller.data_mut();
                    if ctx.log.len() < LOG_LINES_MAX {
                        ctx.log.push(line);
                    } else {
                        ctx.log_dropped += 1;
                    }
                    Ok(())
                })
                .map_err(|e| failed(FailKind::Abi, e.to_string()))?;
        }
        // The module's own start-up (data segments, globals) can run out of memory: classify like a call.
        let deadline = self.deadline();
        store.data_mut().reserve = l.fuel.saturating_sub(FUEL_SLICE.min(l.fuel));
        let _ = store.set_fuel(FUEL_SLICE.min(l.fuel));
        let instance = linker
            .instantiate_and_start(&mut store, &self.module)
            .map_err(|e| classify(&e, store.data(), l, "instantiation"))?;
        let Some(memory) = instance.get_memory(&store, "memory") else {
            return Err(failed(FailKind::Abi, "the module does not export `memory`"));
        };
        if memory.data(&store).len() > l.memory_mib as usize * 1024 * 1024 {
            return Err(failed(FailKind::OutOfMemory, "the module's initial memory is above the capsule's memory limit"));
        }
        let realloc = instance.get_func(&store, "cabi_realloc");
        if let Some(r) = &realloc {
            let t = r.ty(&store);
            let ok = t.params() == [ValType::I32; 4] && t.results() == [ValType::I32];
            if !ok {
                return Err(failed(FailKind::Abi, "`cabi_realloc` must have the type (i32, i32, i32, i32) -> i32"));
            }
        }
        let abi = Abi::new(&self.wit);
        let mut funcs = Vec::new();
        let mut posts = Vec::new();
        for f in &self.wit.exports {
            let names = export_names(&self.wit, f);
            let Some((nm, func)) = names.iter().find_map(|n| instance.get_func(&store, n).map(|g| (n.clone(), g))) else {
                return Err(failed(FailKind::Abi, format!("the module does not export `{}` (looked for {})", f.name, names.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", "))));
            };
            // expected core signature (canonical ABI)
            let params = abi.flat_params(&f.params).unwrap_or_else(|| vec![FlatTy::I32]);
            let results = match &f.result {
                None => Vec::new(),
                Some(t) => abi.flat_result(t).unwrap_or_else(|| vec![FlatTy::I32]),
            };
            let t = func.ty(&store);
            let want_p: Vec<ValType> = params.iter().map(|x| val_ty(*x)).collect();
            let want_r: Vec<ValType> = results.iter().map(|x| val_ty(*x)).collect();
            if t.params() != want_p.as_slice() || t.results() != want_r.as_slice() {
                return Err(failed(FailKind::Abi, format!("export `{nm}` has core type {:?} -> {:?}, the WIT signature needs {want_p:?} -> {want_r:?}", t.params(), t.results())));
            }
            funcs.push(func);
            posts.push(instance.get_func(&store, &format!("cabi_post_{nm}")));
        }
        let needs_alloc = self.wit.exports.iter().any(|f| {
            f.params.iter().any(|(_, t)| !abi.flatten(t).is_empty() && uses_memory(&self.wit, t)) || abi.flat_params(&f.params).is_none()
        });
        if needs_alloc && realloc.is_none() {
            return Err(failed(FailKind::Abi, "the module does not export `cabi_realloc`, which the host needs to place strings and lists"));
        }
        let mut live = Live { store, memory, realloc, funcs, posts };
        if let Some(init) = instance.get_func(&live.store, "_initialize") {
            let mut res = [];
            invoke(&mut live.store, &init, &[], &mut res, deadline, l).map_err(|f| failed(f.kind, format!("`_initialize`: {}", f.message)))?;
        }
        Ok(live)
    }

    /// Build a fresh instance: new memory and globals, nothing survives. Clears a failure. Fails like a
    /// load would (the capsule then stays stopped).
    pub fn restart(&mut self) -> Result<(), CapsuleFailed> {
        self.live = None;
        match self.instantiate() {
            Ok(l) => {
                self.live = Some(l);
                self.failure = None;
                self.restarts += 1;
                Ok(())
            }
            Err(f) => {
                self.failure = Some(f.clone());
                Err(f)
            }
        }
    }

    /// Call export `index` (of `wit().exports`) with typed arguments.
    pub fn call_vals(&mut self, index: usize, args: &[Val]) -> Result<Val, CallError> {
        let f = self.wit.exports.get(index).ok_or_else(|| CallError::BadCall(format!("no exported function number {index}")))?.clone();
        if args.len() != f.params.len() {
            return Err(CallError::BadCall(format!("`{}` takes {} argument(s), got {}", f.name, f.params.len(), args.len())));
        }
        let abi = Abi::new(&self.wit);
        for ((pn, t), v) in f.params.iter().zip(args) {
            abi.check_value(t, v).map_err(|e| CallError::BadCall(format!("argument `{pn}` of `{}`: {e}", f.name)))?;
        }
        if let Some(fl) = &self.failure {
            self.last_fuel = 0;
            return Err(CallError::Failed(failed(FailKind::NotRunning, format!("the capsule stopped earlier ({}); restart it", fl.kind.name()))));
        }
        let Some(mut live) = self.live.take() else {
            return Err(CallError::Failed(failed(FailKind::NotRunning, "the capsule is not running; restart it")));
        };
        let deadline = self.deadline();
        let r = self.call_inner(&mut live, index, &f, args, deadline);
        let used = self.limits.fuel.saturating_sub(live.store.get_fuel().unwrap_or(0).saturating_add(live.store.data().reserve));
        self.last_fuel = used;
        match r {
            Ok(v) => {
                self.live = Some(live);
                Ok(v)
            }
            Err(fl) => {
                // The instance is dropped: a failed capsule keeps no state and no memory.
                drop(live);
                self.failure = Some(fl.clone());
                Err(CallError::Failed(fl))
            }
        }
    }

    fn call_inner(&self, live: &mut Live, index: usize, f: &WitFunc, args: &[Val], deadline: Option<Instant>) -> Result<Val, CapsuleFailed> {
        let l = self.limits;
        let abi = Abi::new(&self.wit);
        live.store.data_mut().reserve = l.fuel.saturating_sub(FUEL_SLICE.min(l.fuel));
        live.store.data_mut().denied_growth = false;
        let _ = live.store.set_fuel(FUEL_SLICE.min(l.fuel));
        // 1. lower the arguments into the capsule
        let mut lcx = LowerCx { store: &mut live.store, memory: live.memory, realloc: live.realloc, deadline, limits: l, failure: None, placed: 0 };
        let flat_params = abi.flat_params(&f.params);
        let mut core_args: Vec<WVal> = Vec::new();
        let lowered: Result<(), AbiError> = (|| {
            match &flat_params {
                Some(_) => {
                    let mut flat = Vec::new();
                    for ((_, t), v) in f.params.iter().zip(args) {
                        abi.lower_flat(&mut lcx, t, v, &mut flat)?;
                    }
                    core_args = flat.into_iter().map(flat_to_val).collect();
                }
                None => {
                    let tys: Vec<&wit::Ty> = f.params.iter().map(|(_, t)| t).collect();
                    let p = abi.store_tuple(&mut lcx, &tys, args)?;
                    core_args = vec![WVal::I32(p as i32)];
                }
            }
            Ok(())
        })();
        if let Some(fl) = lcx.failure.take() {
            return Err(fl);
        }
        if let Err(e) = lowered {
            return Err(failed(FailKind::Abi, format!("placing the arguments: {e}")));
        }
        // 2. the call
        let func = live.funcs[index];
        let rtys: Vec<ValType> = func.ty(&live.store).results().to_vec();
        let mut results: Vec<WVal> = rtys.iter().map(zero).collect();
        invoke(&mut live.store, &func, &core_args, &mut results, deadline, l)?;
        // 3. read the result out of the capsule
        let value = match &f.result {
            None => Val::Record(Vec::new()),
            Some(t) => {
                let mem = live.memory.data(&live.store);
                let v = if abi.flat_result(t).is_some() {
                    let flat: Vec<Flat> = results.iter().filter_map(val_to_flat).collect();
                    abi.lift_flat(mem, t, &mut flat.iter())
                } else {
                    match results.first() {
                        Some(WVal::I32(p)) => abi.load(mem, t, *p as u32),
                        _ => Err(AbiError("the result pointer is missing".into())),
                    }
                };
                v.map_err(|e| failed(FailKind::Abi, format!("reading the result: {e}")))?
            }
        };
        // 4. let the capsule free what it returned
        if let Some(post) = live.posts[index] {
            let flat_args: Vec<WVal> = results.clone();
            let mut none = [];
            invoke(&mut live.store, &post, &flat_args, &mut none, deadline, l).map_err(|fl| failed(fl.kind, format!("cabi_post: {}", fl.message)))?;
        }
        Ok(value)
    }

    /// The program-facing call: arguments and result are wire bytes ([`crate::wire`]).
    pub fn call(&mut self, index: usize, args: &[u8]) -> Result<Vec<u8>, CallError> {
        let max = self.limits.max_payload as usize;
        if args.len() > max {
            return Err(CallError::BadCall(format!("the arguments are {} bytes, the capsule limit is {max}", args.len())));
        }
        let f = self.wit.exports.get(index).ok_or_else(|| CallError::BadCall(format!("no exported function number {index}")))?.clone();
        let vals = wire::decode_args(&self.wit, &f.params, args).map_err(|e| CallError::BadCall(e.to_string()))?;
        let out = self.call_vals(index, &vals)?;
        let mut bytes = Vec::new();
        if let Some(t) = &f.result {
            if let Err(e) = wire::encode(&self.wit, t, &out, &mut bytes) {
                let fl = failed(FailKind::Abi, format!("the result cannot be encoded: {e}"));
                self.live = None;
                self.failure = Some(fl.clone());
                return Err(CallError::Failed(fl));
            }
        }
        if bytes.len() > max {
            let fl = failed(FailKind::Abi, format!("the result is {} bytes, the capsule limit is {max}", bytes.len()));
            self.live = None;
            self.failure = Some(fl.clone());
            return Err(CallError::Failed(fl));
        }
        Ok(bytes)
    }
}

/// Does a value of this type put anything in memory (a string or list somewhere inside)?
fn uses_memory(w: &Wit, t: &wit::Ty) -> bool {
    match w.shape(t) {
        wit::Shape::Str | wit::Shape::List(_) => true,
        wit::Shape::Record(fs) => fs.iter().any(|t| uses_memory(w, t)),
        wit::Shape::Variant(cs) => cs.iter().flatten().any(|t| uses_memory(w, t)),
        _ => false,
    }
}

fn classify(e: &wasmi::Error, ctx: &Ctx, l: CapsuleLimits, during: &str) -> CapsuleFailed {
    if e.as_trap_code() == Some(TrapCode::OutOfFuel) {
        return failed(FailKind::OutOfFuel, format!("used all {} units of fuel (during {during})", l.fuel));
    }
    if ctx.denied_growth {
        return failed(FailKind::OutOfMemory, format!("wanted more than its {} MiB of memory", l.memory_mib));
    }
    if e.as_trap_code() == Some(TrapCode::GrowthOperationLimited) {
        return failed(FailKind::OutOfMemory, format!("wanted more than its {} MiB of memory", l.memory_mib));
    }
    failed(FailKind::Trap, first_line(&e.to_string()))
}

/// Run `f`, topping the engine's fuel up in slices and checking the wall clock between slices.
fn invoke(store: &mut Store<Ctx>, f: &Func, args: &[WVal], results: &mut [WVal], deadline: Option<Instant>, l: CapsuleLimits) -> Result<(), CapsuleFailed> {
    let mut step = f.call_resumable(&mut *store, args, results);
    loop {
        match step {
            Ok(ResumableCall::Finished) => return Ok(()),
            Ok(ResumableCall::HostTrap(ht)) => return Err(classify(&ht.into_host_error(), store.data(), l, "a host call")),
            Ok(ResumableCall::OutOfFuel(handle)) => {
                if deadline.is_some_and(|d| Instant::now() >= d) {
                    return Err(failed(FailKind::TimeLimit, format!("ran longer than {} ms", l.time_ms)));
                }
                let left = store.get_fuel().unwrap_or(0);
                let reserve = store.data().reserve;
                let req = handle.required_fuel();
                let grant = reserve.min(FUEL_SLICE.max(req.saturating_sub(left)));
                if left.saturating_add(grant) < req {
                    return Err(failed(FailKind::OutOfFuel, format!("used all {} units of fuel", l.fuel)));
                }
                store.data_mut().reserve = reserve - grant;
                let _ = store.set_fuel(left.saturating_add(grant));
                step = handle.resume(&mut *store, results);
            }
            Err(e) => return Err(classify(&e, store.data(), l, "the call")),
        }
    }
}

struct LowerCx<'a> {
    store: &'a mut Store<Ctx>,
    memory: Memory,
    realloc: Option<Func>,
    deadline: Option<Instant>,
    limits: CapsuleLimits,
    /// The capsule's own failure while the host called its allocator (trap, fuel, time).
    failure: Option<CapsuleFailed>,
    placed: u64,
}

impl Lower for LowerCx<'_> {
    fn alloc(&mut self, align: u32, size: u32) -> Result<u32, AbiError> {
        if size == 0 {
            return Ok(align);
        }
        self.placed += u64::from(size);
        if self.placed > u64::from(self.limits.max_payload) * 2 + 64 {
            return Err(AbiError("the arguments are larger than the payload limit allows".into()));
        }
        let Some(realloc) = self.realloc else {
            return Err(AbiError("the module has no `cabi_realloc`".into()));
        };
        let mut r = [WVal::I32(0)];
        let args = [WVal::I32(0), WVal::I32(0), WVal::I32(align as i32), WVal::I32(size as i32)];
        if let Err(f) = invoke(self.store, &realloc, &args, &mut r, self.deadline, self.limits) {
            let f = CapsuleFailed { kind: f.kind, message: format!("`cabi_realloc`: {}", f.message) };
            self.failure = Some(f);
            return Err(AbiError("cabi_realloc failed".into()));
        }
        let WVal::I32(p) = r[0] else { return Err(AbiError("cabi_realloc returned a non-i32".into())) };
        let p = p as u32;
        let len = self.memory.data(&*self.store).len() as u64;
        if p == 0 || p % align != 0 || u64::from(p) + u64::from(size) > len {
            return Err(AbiError(format!("`cabi_realloc` returned {p} for {size} bytes (null, misaligned or outside memory)")));
        }
        Ok(p)
    }

    fn write(&mut self, ptr: u32, bytes: &[u8]) -> Result<(), AbiError> {
        self.memory.write(&mut *self.store, ptr as usize, bytes).map_err(|_| AbiError("writing outside the capsule's memory".into()))
    }
}

impl fmt::Debug for Capsule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Capsule").field("name", &self.name).field("running", &self.is_running()).field("restarts", &self.restarts).finish_non_exhaustive()
    }
}
