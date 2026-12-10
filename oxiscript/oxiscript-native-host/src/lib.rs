#![allow(
    clippy::doc_markdown,
    clippy::must_use_candidate,
    clippy::missing_panics_doc,
    clippy::missing_errors_doc,
    clippy::similar_names,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::missing_safety_doc,
    clippy::too_many_lines,
    clippy::too_many_arguments
)]
//! Host side of OxiScript native executables (stage 8.2b, w2c2 path).
//!
//! A module translated by w2c2 imports plain C functions. The generated C glue (see
//! `oxiscript-native`) turns every import into one call of [`oxih_call`], which is the trampoline of
//! `oxiscript-runtime/src/host.rs` (`make_import`) without the engine: the same checks in the same
//! order (capability handle, canonical narrow integers, payload cap, reserved low memory, UTF-8,
//! out-buffer protocol, status results), then the very same capability objects
//! (`LogProvider`, `StateProvider`) are called. A trap is never raised from here: `oxih_call`
//! returns 1 and the C side performs the `longjmp`, so no unwinding or `longjmp` crosses a Rust
//! frame. Every `extern "C"` function catches panics.
//!
//! This crate also owns the **transcript**, the text both sides of the differential test print
//! (`log`, `ret`, `trap`, `deinit` lines), so the wasmi reference runner and the native executable
//! cannot disagree on formatting.
//!
//! Not supported in slice 1 (the build refuses them): callbacks (`host:state.watch`), `oxi_tick`,
//! `pump`, hot reload, driving the cycle collector between calls.

use oxiscript_abi::idl::{
    self, IdlFn, IdlRet, IdlTy, Interface, STATUS_BUFFER_TOO_SMALL, STATUS_DENIED, STATUS_HOST_ERROR_BASE, STATUS_OK,
};
use oxiscript_abi::layout::{Prim, RESERVED_LOW_BYTES};
use oxiscript_abi::limits::{FuelRequest, LimitsRequest};
use oxiscript_abi::manifest::MAX_NEEDS;
use oxiscript_abi::trap::TrapKind;
use oxiscript_abi::WasmTy;
use oxiscript_runtime::caps::log::{sanitize, LogLimits, LogLine};
use oxiscript_runtime::caps::state::{StateLimits, StateProvider, StateStore};
use oxiscript_runtime::capability::InstanceCtx;
use oxiscript_runtime::{
    decide, Capability, CapabilityProvider, HandleTable, HkOp, HostError, Housekeeping, Limits, LimitsPolicy, PolicyMode, TrapCause, Value,
};
use std::cell::RefCell;
use std::ffi::{c_char, c_int, CStr};
use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex};

// ---------------------------------------------------------------- transcript (shared)

/// Size the tests use to probe "more lines than the old bounded sink kept"; the sink below has no capacity.
pub const SINK_CAPACITY: usize = 100_000;

/// One line per trap, identical on both runners: reason code and class, never engine-specific text.
pub fn describe_trap(cause: &TrapCause, guest_raw: u32) -> String {
    match cause {
        TrapCause::OutOfFuel => "OXS-E0420 out_of_fuel".into(),
        TrapCause::StackOverflow => "OXS-E0421 stack_overflow".into(),
        TrapCause::MemoryOutOfBounds => "OXS-E0422 memory_out_of_bounds".into(),
        TrapCause::Unreachable => {
            let g = if guest_raw == 0 {
                "none".to_string()
            } else {
                TrapKind::from_code(guest_raw).map_or_else(|| format!("unknown({guest_raw})"), |k| k.name().to_string())
            };
            format!("OXS-E0425 unreachable guest={g}")
        }
        TrapCause::HostBadArgument(_) => "OXS-E0423 host_bad_argument".into(),
        TrapCause::HostDenied { interface, func } => format!("OXS-E0424 host_denied {interface}.{func}"),
        TrapCause::HostFailure(_) => "OXS-E0428 host_failure".into(),
        TrapCause::QueueFull(_) => "OXS-E0429 queue_full".into(),
        TrapCause::Engine(s) => format!("OXS-E0428 engine={}", canonical_engine_trap(s)),
    }
}

/// wasmi's `TrapCode` debug names and w2c2's trap names meet in one vocabulary.
pub fn canonical_engine_trap(s: &str) -> String {
    match s {
        "IntegerDivisionByZero" | "div_by_zero" => "div_by_zero",
        "IntegerOverflow" | "int_overflow" => "int_overflow",
        "BadConversionToInteger" | "bad_conversion" => "bad_conversion",
        "TableOutOfBounds" | "table_out_of_bounds" => "table_out_of_bounds",
        "IndirectCallToNull" | "uninitialized_element" => "uninitialized_element",
        "BadSignature" | "indirect_call_type_mismatch" => "indirect_call_type_mismatch",
        other => return other.to_string(),
    }
    .to_string()
}

/// `ty`: 0 i32, 1 i64, 2 f32, 3 f64. Floats print as bits, any NaN as `nan` (the Wasm spec leaves the
/// payload of a computed NaN to the engine).
pub fn format_value(ty: u8, bits: u64) -> String {
    match ty {
        0 => format!("i32:{}", bits as u32 as i32),
        1 => format!("i64:{}", bits as i64),
        2 => {
            let b = bits as u32;
            if f32::from_bits(b).is_nan() {
                "f32:nan".into()
            } else {
                format!("f32:0x{b:08x}")
            }
        }
        _ => {
            if f64::from_bits(bits).is_nan() {
                "f64:nan".into()
            } else {
                format!("f64:0x{bits:016x}")
            }
        }
    }
}

pub fn log_line(l: &LogLine) -> String {
    format!("log {} {}", l.level, l.msg)
}

/// Where `host:log` lines go: an append-only list that the reader drains with [`StreamSink::take`].
/// `oxiscript-runtime`'s `LogSink` keeps only the newest N lines and offers no drain, so a transcript
/// built from it silently stops growing once it is full and clones everything at every turn (BAD
/// ACTOR N8). Nothing is dropped here and a drain costs only the new lines; the reader empties the
/// sink at the end of every guest entry, so it stays small.
#[derive(Default)]
pub struct StreamSink {
    lines: Mutex<Vec<LogLine>>,
}

impl StreamSink {
    pub fn take(&self) -> Vec<LogLine> {
        std::mem::take(&mut *self.lines.lock().unwrap())
    }
}

/// `host:log@1` with the semantics of `oxiscript_runtime::caps::log::LogProvider` (same sanitiser, same
/// per-line cut and per-turn line and byte budget; a line over budget is dropped), but with a
/// [`StreamSink`]. `tests/log_parity.rs` compares the two on adversarial input.
pub struct StreamLogProvider {
    itf: Interface,
    sink: Arc<StreamSink>,
    limits: LogLimits,
}

impl StreamLogProvider {
    pub fn new(sink: Arc<StreamSink>, limits: LogLimits) -> StreamLogProvider {
        let itf = idl::parse(idl::EXAMPLE_LOG_IDL).expect("bundled log.idl parses").remove(0);
        StreamLogProvider { itf, sink, limits }
    }
}

impl CapabilityProvider for StreamLogProvider {
    fn interface(&self) -> &Interface {
        &self.itf
    }
    fn instantiate(&self, _ctx: &InstanceCtx) -> Box<dyn Capability> {
        Box::new(StreamLogCap { sink: Arc::clone(&self.sink), limits: self.limits, lines: 0, bytes: 0 })
    }
}

struct StreamLogCap {
    sink: Arc<StreamSink>,
    limits: LogLimits,
    lines: usize,
    bytes: usize,
}

impl Capability for StreamLogCap {
    fn begin_turn(&mut self) {
        self.lines = 0;
        self.bytes = 0;
    }

    fn call(&mut self, func: &IdlFn, args: &[Value]) -> Result<Option<Value>, HostError> {
        match (func.name.as_str(), args) {
            ("write", [Value::I32(level), Value::Str(msg)]) => {
                let text = sanitize(msg, self.limits.max_line);
                let end = text.len();
                if self.lines < self.limits.max_lines_per_turn && self.bytes + end <= self.limits.max_bytes_per_turn {
                    self.lines += 1;
                    self.bytes += end;
                    self.sink.lines.lock().unwrap().push(LogLine { level: *level as u8, msg: text });
                }
                Ok(None)
            }
            _ => Err(HostError::Trap(format!("log: unexpected call {}", func.name))),
        }
    }
}

/// The capability setup both runners use: default log and state limits.
pub struct Caps {
    pub sink: Arc<StreamSink>,
    pub store: StateStore,
    pub log: Arc<StreamLogProvider>,
    pub state: Arc<StateProvider>,
}

impl Caps {
    pub fn new() -> Caps {
        let sink = Arc::new(StreamSink::default());
        let store = StateStore::new(StateLimits::default());
        let log = Arc::new(StreamLogProvider::new(Arc::clone(&sink), LogLimits::default()));
        let state = Arc::new(StateProvider::new(store.clone()));
        Caps { sink, store, log, state }
    }
}

impl Default for Caps {
    fn default() -> Self {
        Caps::new()
    }
}

// ---------------------------------------------------------------- trampoline state

struct CapSlot {
    itf: Arc<Interface>,
    imp: Option<Box<dyn Capability>>,
}

struct Imp {
    ci: usize,
    fi: usize,
}

struct HostState {
    limits: Limits,
    caps: Vec<CapSlot>,
    handles: HandleTable<usize>,
    imps: Vec<Imp>,
    sink: Arc<StreamSink>,
    transcript: Vec<String>,
    /// Print every transcript line the moment it is produced (the native driver's `run` mode): a crash or a
    /// timeout then loses nothing that already happened.
    stream: bool,
    /// Collect log lines at all (off in `bench` mode: the timed call must not pay for a transcript).
    collect: bool,
    pending: Option<TrapCause>,
    budget_ptr: *mut i64,
    start_budget: u64,
    hk_start_budget: u64,
    hk: Option<Housekeeping>,
    depth_ptr: *mut i32,
    unlimited_ptr: *mut i32,
    unlimited_active: bool,
    // keeps the providers alive (the state store lives behind them)
    _providers: Vec<Arc<dyn CapabilityProvider>>,
}

thread_local! {
    static ST: RefCell<Option<HostState>> = const { RefCell::new(None) };
}

fn with_state<R>(f: impl FnOnce(&mut HostState) -> R) -> Option<R> {
    ST.with(|s| s.borrow_mut().as_mut().map(f))
}

fn guard<R>(default: R, f: impl FnOnce() -> R) -> R {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(default)
}

fn cstr(p: *const c_char) -> Option<String> {
    if p.is_null() {
        return None;
    }
    // SAFETY: the C glue passes NUL-terminated string literals.
    unsafe { CStr::from_ptr(p) }.to_str().ok().map(str::to_string)
}

/// Create the capability objects. `needs`: the manifest's `needs` as `host:name@N`, in order (the
/// order of the `oxi_init` parameters). `imp_mod[k]`/`imp_name[k]`: the module's imports; their ids
/// are written to `imp_ids[k]`. The capability handle of need `i` is written to `handles[i]`.
/// Returns 0, or a non-zero code (the module needs something this host does not provide).
#[no_mangle]
pub unsafe extern "C" fn oxih_open(
    needs: *const *const c_char,
    n_needs: u32,
    imp_mod: *const *const c_char,
    imp_name: *const *const c_char,
    n_imps: u32,
    handles: *mut u32,
    imp_ids: *mut u32,
) -> c_int {
    guard(100, || {
        let caps = Caps::new();
        let providers: Vec<Arc<dyn CapabilityProvider>> = vec![caps.log.clone(), caps.state.clone()];
        let limits = Limits::default();
        // Same seeding as `Instance::build` without host entropy: deterministic handle values.
        let seed: u64 = 0x5EED_5EED;
        let mut table: HandleTable<usize> = HandleTable::new(MAX_NEEDS, seed);
        let mut slots = Vec::new();
        let ctx = oxiscript_runtime::capability::InstanceCtx { namespace: "native".into(), seed };
        for i in 0..n_needs as usize {
            // SAFETY: arrays of n_needs C strings from the glue.
            let Some(m) = cstr(unsafe { *needs.add(i) }) else { return 1 };
            let Some(p) = providers.iter().find(|p| p.interface().import_module() == m) else { return 2 };
            let h = table.insert(i).expect("MAX_NEEDS entries fit");
            slots.push(CapSlot { itf: Arc::new(p.interface().clone()), imp: Some(p.instantiate(&ctx)) });
            // SAFETY: `handles` has n_needs entries.
            unsafe { *handles.add(i) = h };
        }
        let mut imps = Vec::new();
        for k in 0..n_imps as usize {
            // SAFETY: arrays of n_imps C strings from the glue.
            let (Some(m), Some(n)) = (cstr(unsafe { *imp_mod.add(k) }), cstr(unsafe { *imp_name.add(k) })) else { return 3 };
            let Some(ci) = slots.iter().position(|s| s.itf.import_module() == m) else { return 4 };
            let Some(fi) = slots[ci].itf.fns.iter().position(|f| f.name == n) else { return 5 };
            let f = &slots[ci].itf.fns[fi];
            if f.params.iter().any(|p| matches!(p.ty, IdlTy::Callback(_))) {
                return 6; // callbacks need pump/events: not in slice 1
            }
            imps.push(Imp { ci, fi });
            // SAFETY: `imp_ids` has n_imps entries.
            unsafe { *imp_ids.add(k) = k as u32 };
        }
        ST.with(|s| {
            *s.borrow_mut() = Some(HostState {
                limits,
                caps: slots,
                handles: table,
                imps,
                sink: caps.sink,
                transcript: Vec::new(),
                stream: false,
                collect: true,
                pending: None,
                budget_ptr: std::ptr::null_mut(),
                start_budget: 0,
                hk_start_budget: 0,
                hk: None,
                depth_ptr: std::ptr::null_mut(),
                unlimited_ptr: std::ptr::null_mut(),
                unlimited_active: false,
                _providers: providers,
            });
        });
        0
    })
}

/// A new guest entry: per-turn budgets of the capabilities reset (as `Instance::invoke` does).
#[no_mangle]
pub extern "C" fn oxih_begin_turn() {
    guard((), || {
        with_state(|st| {
            for c in &mut st.caps {
                if let Some(imp) = c.imp.as_mut() {
                    imp.begin_turn();
                }
            }
        });
    });
}

/// Output mode of the transcript: `stream` prints every line at once (otherwise it is kept and printed
/// by [`oxih_t_print`]); `collect` = 0 discards log lines (bench mode).
#[no_mangle]
pub extern "C" fn oxih_set_mode(stream: c_int, collect: c_int) {
    guard((), || {
        with_state(|st| {
            st.stream = stream != 0;
            st.collect = collect != 0;
        });
    });
}

fn emit(st: &mut HostState, line: String) {
    if st.stream {
        let out = std::io::stdout();
        let mut o = out.lock();
        let _ = writeln!(o, "{line}");
        let _ = o.flush();
    } else {
        st.transcript.push(line);
    }
}

fn drain(st: &mut HostState) {
    let lines = st.sink.take();
    if st.collect {
        for l in &lines {
            emit(st, log_line(l));
        }
    }
}

/// The guest entry ended (normally or by a trap): move the new log lines into the transcript.
#[no_mangle]
pub extern "C" fn oxih_end_turn() {
    guard((), || {
        with_state(drain);
    });
}

fn canonical(p: Prim, v: i32) -> bool {
    match p {
        Prim::Bool => v == 0 || v == 1,
        Prim::I8 => i8::try_from(v).is_ok(),
        Prim::U8 => u8::try_from(v).is_ok(),
        Prim::I16 => i16::try_from(v).is_ok(),
        Prim::U16 => u16::try_from(v).is_ok(),
        _ => true,
    }
}

fn region(ptr: u32, len: u32, mem_len: usize) -> bool {
    if len == 0 {
        return true;
    }
    if ptr < RESERVED_LOW_BYTES {
        return false;
    }
    match (ptr as usize).checked_add(len as usize) {
        Some(end) => end <= mem_len,
        None => false,
    }
}

fn zero_results(f: &IdlFn, itf: &Interface, status: i32, res: &mut [u64]) {
    let imp = itf.wasm_imports().into_iter().find(|w| w.name == f.name).expect("function of the interface");
    for (r, _) in res.iter_mut().zip(&imp.results) {
        *r = 0;
    }
    if let Some(r) = res.first_mut() {
        *r = u64::from(status as u32);
    }
}

fn value_bits(v: Value, ty: &IdlTy) -> Option<u64> {
    match (ty, v) {
        (IdlTy::Prim(p), Value::I32(x)) if p.wasm() == WasmTy::I32 && canonical(*p, x) => Some(u64::from(x as u32)),
        (IdlTy::Prim(p), Value::I64(x)) if p.wasm() == WasmTy::I64 => Some(x as u64),
        (IdlTy::Prim(p), Value::F32(x)) if p.wasm() == WasmTy::F32 => Some(u64::from(x.to_bits())),
        (IdlTy::Prim(p), Value::F64(x)) if p.wasm() == WasmTy::F64 => Some(x.to_bits()),
        (IdlTy::Handle(_), Value::I32(x)) => Some(u64::from(x as u32)),
        _ => None,
    }
}

struct Stop(TrapCause);

fn bad(func: &str, why: impl std::fmt::Display) -> Stop {
    Stop(TrapCause::HostBadArgument(format!("{func}: {why}")))
}

fn host_fail(msg: String) -> Stop {
    Stop(TrapCause::HostFailure(msg))
}

fn charge(st: &mut HostState, amount: u64) -> Result<(), Stop> {
    if st.budget_ptr.is_null() {
        return Ok(());
    }
    let need = i64::try_from(amount).unwrap_or(i64::MAX);
    // SAFETY: `budget_ptr` is set by `oxih_set_budget_ptr` to the live `oxi_budget` global inside
    // the active native module instance (and cleared to NULL before the instance is freed).
    let cur = unsafe { *st.budget_ptr };
    if cur < 0 || cur < need {
        if st.unlimited_active {
            let refill = (i64::MAX / 2).saturating_sub(need.min(i64::MAX / 2));
            // SAFETY: `budget_ptr` is valid and non-null here.
            unsafe { *st.budget_ptr = refill };
            return Ok(());
        }
        unsafe { *st.budget_ptr = -1 };
        return Err(Stop(TrapCause::OutOfFuel));
    }
    unsafe { *st.budget_ptr = cur - need };
    Ok(())
}

fn trampoline(st: &mut HostState, imp_id: u32, mem: &mut [u8], params: &[u64], res: &mut [u64]) -> Result<(), Stop> {
    let imp = st.imps.get(imp_id as usize).ok_or_else(|| host_fail("unknown import id".into()))?;
    let (ci, fi) = (imp.ci, imp.fi);
    let itf = Arc::clone(&st.caps[ci].itf);
    let f = &itf.fns[fi];
    charge(st, st.limits.host_call_fuel)?;
    let wi = itf.wasm_imports().into_iter().find(|w| w.name == f.name).expect("function of the interface");
    if params.len() != wi.params.len() || res.len() < wi.results.len() {
        return Err(host_fail(format!("{}: argument count mismatch", f.name)));
    }
    let has_status = matches!(f.ret, IdlRet::Result(_));
    let max_payload = st.limits.max_host_payload;

    macro_rules! deny {
        () => {{
            if has_status {
                zero_results(f, &itf, STATUS_DENIED, res);
                return Ok(());
            }
            return Err(Stop(TrapCause::HostDenied { interface: itf.import_module(), func: f.name.clone() }));
        }};
    }

    // 1. capability handle
    let h = params[0] as u32;
    match st.handles.get(h) {
        Some(&idx) if idx == ci && st.caps[ci].imp.is_some() => {}
        _ => deny!(),
    }

    // 2. arguments
    let mut args: Vec<Value> = Vec::with_capacity(f.params.len());
    let mut cursor = 1usize;
    for p in &f.params {
        match &p.ty {
            IdlTy::Prim(pr) => {
                let raw = params[cursor];
                match pr.wasm() {
                    WasmTy::I32 => {
                        let x = raw as u32 as i32;
                        if !canonical(*pr, x) {
                            return Err(bad(&f.name, format!("argument `{}` is not a canonical {pr:?}: {x}", p.name)));
                        }
                        args.push(Value::I32(x));
                    }
                    WasmTy::I64 => args.push(Value::I64(raw as i64)),
                    WasmTy::F32 => args.push(Value::F32(f32::from_bits(raw as u32))),
                    WasmTy::F64 => args.push(Value::F64(f64::from_bits(raw))),
                    _ => return Err(bad(&f.name, "unsupported argument type")),
                }
                cursor += 1;
            }
            IdlTy::Handle(_) | IdlTy::Callback(_) => {
                args.push(Value::I32(params[cursor] as u32 as i32));
                cursor += 1;
            }
            IdlTy::Str | IdlTy::Bytes => {
                let (ptr, len) = (params[cursor] as u32, params[cursor + 1] as u32);
                cursor += 2;
                if len > max_payload {
                    return Err(bad(&f.name, format!("`{}` is {len} bytes, the limit is {max_payload}", p.name)));
                }
                charge(st, u64::from(len) / st.limits.bytes_per_fuel.max(1))?;
                if !region(ptr, len, mem.len()) {
                    return Err(bad(&f.name, format!("`{}` region ({ptr}, {len}) is outside guest memory", p.name)));
                }
                let bytes = if len == 0 { Vec::new() } else { mem[ptr as usize..ptr as usize + len as usize].to_vec() };
                if matches!(p.ty, IdlTy::Str) {
                    match String::from_utf8(bytes) {
                        Ok(s) => args.push(Value::Str(s)),
                        Err(_) => return Err(bad(&f.name, format!("`{}` is not valid UTF-8", p.name))),
                    }
                } else {
                    args.push(Value::Bytes(bytes));
                }
            }
        }
    }

    // out-buffer, validated before the call
    let out_buf = if matches!(f.ret, IdlRet::Result(Some(IdlTy::Str | IdlTy::Bytes))) {
        let (p, c) = (params[cursor] as u32, params[cursor + 1] as u32);
        if !region(p, c, mem.len()) {
            return Err(bad(&f.name, format!("out-buffer ({p}, {c}) is outside guest memory")));
        }
        Some((p, c))
    } else {
        None
    };

    // 3. the capability call
    let outcome = match st.caps[ci].imp.as_mut() {
        Some(imp) => imp.call(f, &args),
        None => Err(HostError::Denied),
    };
    let extra = st.caps[ci].imp.as_mut().map_or(0, |c| c.take_fuel_cost());
    if extra > 0 {
        charge(st, extra)?;
    }

    // 4. results
    let value = match outcome {
        Ok(v) => v,
        Err(HostError::Denied) => deny!(),
        Err(HostError::Status(s)) => {
            if has_status && s >= STATUS_HOST_ERROR_BASE {
                zero_results(f, &itf, s, res);
                return Ok(());
            }
            return Err(host_fail(format!("{}: status {s} is not allowed here", f.name)));
        }
        Err(HostError::Trap(m)) => return Err(host_fail(format!("{}: {m}", f.name))),
        Err(HostError::QueueFull(m)) => return Err(Stop(TrapCause::QueueFull(format!("{}: {m}", f.name)))),
    };
    let wrong = || host_fail(format!("{}: capability returned a value of the wrong type", f.name));
    match &f.ret {
        IdlRet::Void => {
            if value.is_some() {
                return Err(wrong());
            }
        }
        IdlRet::Value(t) => res[0] = value_bits(value.ok_or_else(wrong)?, t).ok_or_else(wrong)?,
        IdlRet::Result(None) => {
            if value.is_some() {
                return Err(wrong());
            }
            res[0] = u64::from(STATUS_OK as u32);
        }
        IdlRet::Result(Some(IdlTy::Str | IdlTy::Bytes)) => {
            let bytes = match (&f.ret, value.ok_or_else(wrong)?) {
                (IdlRet::Result(Some(IdlTy::Str)), Value::Str(s)) => s.into_bytes(),
                (IdlRet::Result(Some(IdlTy::Bytes)), Value::Bytes(b)) => b,
                _ => return Err(wrong()),
            };
            let (op, oc) = out_buf.expect("out-buffer computed above");
            let len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
            if len > max_payload {
                return Err(host_fail(format!("{}: result of {len} bytes exceeds the payload limit", f.name)));
            }
            if len > oc {
                res[0] = u64::from(STATUS_BUFFER_TOO_SMALL as u32);
                res[1] = u64::from(len);
            } else {
                if len > 0 {
                    mem[op as usize..op as usize + len as usize].copy_from_slice(&bytes);
                }
                res[0] = u64::from(STATUS_OK as u32);
                res[1] = u64::from(len);
            }
        }
        IdlRet::Result(Some(t)) => {
            res[0] = u64::from(STATUS_OK as u32);
            res[1] = value_bits(value.ok_or_else(wrong)?, t).ok_or_else(wrong)?;
        }
    }
    Ok(())
}

/// One import call. `args`: the Wasm parameters, widened to u64 (f32/f64 as their bit patterns),
/// handle first. `res`: room for the Wasm results (same encoding). Returns 0, or 1 when the call
/// trapped (the cause is kept; the C side then calls [`oxih_trap`] and unwinds with `longjmp`).
#[no_mangle]
pub unsafe extern "C" fn oxih_call(imp_id: u32, mem: *mut u8, mem_len: u64, args: *const u64, nargs: u32, res: *mut u64, nres: u32) -> c_int {
    guard(1, || {
        // SAFETY: the glue passes its own stack arrays and the live linear memory.
        let mem_slice: &mut [u8] = if mem_len == 0 || mem.is_null() { &mut [] } else { unsafe { std::slice::from_raw_parts_mut(mem, mem_len as usize) } };
        let params = if nargs == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(args, nargs as usize) } };
        let results = if nres == 0 { &mut [][..] } else { unsafe { std::slice::from_raw_parts_mut(res, nres as usize) } };
        let r = with_state(|st| match trampoline(st, imp_id, mem_slice, params, results) {
            Ok(()) => {
                if st.stream {
                    drain(st);
                }
                0
            }
            Err(Stop(c)) => {
                if st.stream {
                    drain(st);
                }
                st.pending = Some(c);
                1
            }
        });
        r.unwrap_or(1)
    })
}

// ---------------------------------------------------------------- transcript API for the C driver

/// Engine trap ids the C side reports (its own numbering, not w2c2's enum values).
pub const TRAP_UNREACHABLE: i32 = 0;
pub const TRAP_DIV_BY_ZERO: i32 = 1;
pub const TRAP_INT_OVERFLOW: i32 = 2;
pub const TRAP_BAD_CONVERSION: i32 = 3;
pub const TRAP_ALLOC_FAILED: i32 = 4;
pub const TRAP_MEMORY_OOB: i32 = 6;
pub const TRAP_TABLE_OOB: i32 = 7;
pub const TRAP_UNINIT_ELEMENT: i32 = 8;
pub const TRAP_INDIRECT_MISMATCH: i32 = 9;
pub const TRAP_STACK_OVERFLOW: i32 = 100;
/// The trap came from a host import; the cause was recorded by `oxih_call`.
pub const TRAP_HOST: i32 = 102;
pub const TRAP_OTHER: i32 = 103;

/// Record the end of a guest entry by a trap. `guest_raw`: the value of `oxi_trap_kind`.
#[no_mangle]
pub extern "C" fn oxih_t_trap(kind: i32, guest_raw: u32) {
    guard((), || {
        with_state(|st| {
            let mut cause = match kind {
                TRAP_UNREACHABLE => TrapCause::Unreachable,
                TRAP_DIV_BY_ZERO => TrapCause::Engine("div_by_zero".into()),
                TRAP_INT_OVERFLOW => TrapCause::Engine("int_overflow".into()),
                TRAP_BAD_CONVERSION => TrapCause::Engine("bad_conversion".into()),
                TRAP_ALLOC_FAILED => TrapCause::Engine("alloc_failed".into()),
                TRAP_MEMORY_OOB => TrapCause::MemoryOutOfBounds,
                TRAP_TABLE_OOB => TrapCause::Engine("table_out_of_bounds".into()),
                TRAP_UNINIT_ELEMENT => TrapCause::Engine("uninitialized_element".into()),
                TRAP_INDIRECT_MISMATCH => TrapCause::Engine("indirect_call_type_mismatch".into()),
                TRAP_STACK_OVERFLOW => TrapCause::StackOverflow,
                TRAP_HOST => st.pending.take().unwrap_or_else(|| TrapCause::HostFailure("unrecorded host trap".into())),
                _ => TrapCause::Engine("other".into()),
            };
            if cause == TrapCause::Unreachable && guest_raw == 0 {
                if !st.depth_ptr.is_null() && unsafe { *st.depth_ptr } < 0 {
                    // SAFETY: `depth_ptr` points to the live `oxi_depth` global for this instance.
                    cause = TrapCause::StackOverflow;
                } else if !st.budget_ptr.is_null() && unsafe { *st.budget_ptr } < 0 {
                    // SAFETY: `budget_ptr` points to the live `oxi_budget` global for this instance.
                    cause = TrapCause::OutOfFuel;
                }
            }
            // like `trap_info`: `oxi_trap_kind` is believed only after `unreachable`
            let raw = if cause == TrapCause::Unreachable { guest_raw } else { 0 };
            emit(st, format!("trap {}", describe_trap(&cause, raw)));
        });
    });
}

/// `ty` as in [`format_value`].
#[no_mangle]
pub unsafe extern "C" fn oxih_t_ret(name: *const c_char, ty: u8, bits: u64) {
    guard((), || {
        let n = cstr(name).unwrap_or_default();
        with_state(|st| emit(st, format!("ret {n} {}", format_value(ty, bits))));
    });
}

/// Void export returned.
#[no_mangle]
pub unsafe extern "C" fn oxih_t_void(name: *const c_char) {
    guard((), || {
        let n = cstr(name).unwrap_or_default();
        with_state(|st| emit(st, format!("ret {n} void")));
    });
}

#[no_mangle]
pub extern "C" fn oxih_t_deinit(live: i32) {
    guard((), || {
        with_state(|st| emit(st, format!("deinit live={live}")));
    });
}

/// The module was refused before it ran (memory above the limit, ...).
#[no_mangle]
pub unsafe extern "C" fn oxih_t_reject(code: *const c_char) {
    guard((), || {
        let c = cstr(code).unwrap_or_default();
        with_state(|st| emit(st, format!("reject {c}")));
    });
}

/// Register the native instance's `oxi_budget` pointer (or NULL on teardown / unmetered bench).
#[no_mangle]
pub extern "C" fn oxih_set_budget_ptr(ptr: *mut i64) {
    guard((), || {
        with_state(|st| {
            st.budget_ptr = ptr;
        });
    });
}

/// Set the per-turn budget at the start of an entry (`oxi_init`, `--call`, `--deinit`).
#[no_mangle]
pub extern "C" fn oxih_reset_budget(budget: i64) {
    guard((), || {
        with_state(|st| {
            let clamped = budget.max(0);
            st.start_budget = clamped as u64;
            if !st.budget_ptr.is_null() {
                // SAFETY: `budget_ptr` points to the live `oxi_budget` global for this instance.
                unsafe { *st.budget_ptr = clamped };
            }
        });
    });
}

/// Register the native instance's `oxi_depth` pointer (or NULL on teardown / unmetered bench).
#[no_mangle]
pub extern "C" fn oxih_set_depth_ptr(ptr: *mut i32) {
    guard((), || {
        with_state(|st| {
            st.depth_ptr = ptr;
        });
    });
}

/// Reset the in-module call-depth counter at the start of a guest entry.
#[no_mangle]
pub extern "C" fn oxih_reset_depth() {
    guard((), || {
        with_state(|st| {
            if !st.depth_ptr.is_null() {
                // SAFETY: `depth_ptr` points to the live `oxi_depth` global for this instance.
                unsafe { *st.depth_ptr = 0 };
            }
        });
    });
}

/// Register the native instance's `oxi_unlimited` pointer (or NULL on teardown / unmetered bench).
#[no_mangle]
pub extern "C" fn oxih_set_unlimited_ptr(ptr: *mut i32) {
    guard((), || {
        with_state(|st| {
            st.unlimited_ptr = ptr;
        });
    });
}

/// Set whether the active guest entry runs in unlimited-fuel mode (`1`) or finite mode (`0`).
#[no_mangle]
pub extern "C" fn oxih_set_unlimited(enable: c_int) {
    guard((), || {
        with_state(|st| {
            let on = enable != 0;
            st.unlimited_active = on;
            if !st.unlimited_ptr.is_null() {
                // SAFETY: `unlimited_ptr` points to the live `oxi_unlimited` global for this instance.
                unsafe { *st.unlimited_ptr = i32::from(on) };
            }
        });
    });
}

/// Read the fuel units consumed during the last guest entry.
#[no_mangle]
pub extern "C" fn oxih_take_fuel_used() -> u64 {
    guard(0, || {
        with_state(|st| {
            if st.budget_ptr.is_null() {
                0
            } else {
                // SAFETY: `budget_ptr` points to the live `oxi_budget` global for this instance.
                let rem = unsafe { *st.budget_ptr };
                if rem < 0 {
                    st.start_budget
                } else {
                    st.start_budget.saturating_sub(rem as u64)
                }
            }
        })
        .unwrap_or(0)
    })
}

pub const OXI_HK_DONE: c_int = 0;
pub const OXI_HK_STAT: c_int = 1;
pub const OXI_HK_STEP: c_int = 2;

fn encode_hk_op(op: Option<HkOp>, out_arg: *mut i32, out_fuel: *mut u64) -> c_int {
    match op {
        None => OXI_HK_DONE,
        Some(HkOp::Stat { key, fuel_budget }) => {
            if !out_arg.is_null() {
                // SAFETY: caller passes valid out pointers.
                unsafe { *out_arg = key as i32 };
            }
            if !out_fuel.is_null() {
                unsafe { *out_fuel = fuel_budget };
            }
            OXI_HK_STAT
        }
        Some(HkOp::Step { units, fuel_budget }) => {
            if !out_arg.is_null() {
                unsafe { *out_arg = units as i32 };
            }
            if !out_fuel.is_null() {
                unsafe { *out_fuel = fuel_budget };
            }
            OXI_HK_STEP
        }
    }
}

/// Initialize per-instance housekeeping state (`BA-2b2-09`) with the pre-init memory page count.
#[no_mangle]
pub extern "C" fn oxih_hk_init(init_pages: u32) {
    guard((), || {
        with_state(|st| {
            st.hk = Some(Housekeeping::new(init_pages as usize));
        });
    });
}

/// Begin one housekeeping turn after a successful guest export call.
#[no_mangle]
pub unsafe extern "C" fn oxih_hk_begin(pages: u32, out_arg: *mut i32, out_fuel: *mut u64) -> c_int {
    guard(OXI_HK_DONE, || {
        with_state(|st| {
            let lim = st.limits.clone();
            let op = st.hk.as_mut().and_then(|hk| hk.begin_turn(pages as usize, &lim));
            encode_hk_op(op, out_arg, out_fuel)
        })
        .unwrap_or(OXI_HK_DONE)
    })
}

/// Advance the housekeeping turn with the result `(ret, fuel_used)` of the previous op.
#[no_mangle]
pub unsafe extern "C" fn oxih_hk_step(
    ret: i32,
    fuel_used: u64,
    pages: u32,
    out_arg: *mut i32,
    out_fuel: *mut u64,
) -> c_int {
    guard(OXI_HK_DONE, || {
        with_state(|st| {
            let op = st
                .hk
                .as_mut()
                .and_then(|hk| hk.advance(ret, fuel_used, pages as usize));
            encode_hk_op(op, out_arg, out_fuel)
        })
        .unwrap_or(OXI_HK_DONE)
    })
}

/// Set `oxi_budget` for an internal housekeeping guest entry without touching `start_budget`.
#[no_mangle]
pub extern "C" fn oxih_reset_internal_budget(budget: u64) {
    guard((), || {
        with_state(|st| {
            let clamped = i64::try_from(budget).unwrap_or(i64::MAX).max(0);
            st.hk_start_budget = clamped as u64;
            if !st.budget_ptr.is_null() {
                // SAFETY: `budget_ptr` points to the live `oxi_budget` global for this instance.
                unsafe { *st.budget_ptr = clamped };
            }
        });
    });
}

/// Read the fuel consumed by the last internal housekeeping call (`oxih_reset_internal_budget`).
#[no_mangle]
pub extern "C" fn oxih_take_internal_fuel_used() -> u64 {
    guard(0, || {
        with_state(|st| {
            if st.budget_ptr.is_null() {
                0
            } else {
                // SAFETY: `budget_ptr` points to the live `oxi_budget` global for this instance.
                let rem = unsafe { *st.budget_ptr };
                if rem < 0 {
                    st.hk_start_budget
                } else {
                    st.hk_start_budget.saturating_sub(rem as u64)
                }
            }
        })
        .unwrap_or(0)
    })
}

/// Kept for header parity; currently `--report-fuel` in `oxihost.c` drives [`oxih_t_fuel`].
#[no_mangle]
pub extern "C" fn oxih_set_report_fuel(_enable: c_int) {}

/// Record consumed budget units for one phase (`init` or export name).
#[no_mangle]
pub unsafe extern "C" fn oxih_t_fuel(what: *const c_char, used: u64) {
    guard((), || {
        let w = cstr(what).unwrap_or_default();
        with_state(|st| emit(st, format!("fuel {w} {used}")));
    });
}

/// Resolve the embedded `@limits` manifest request against the native host policy (`decide`).
/// Returns `0` on grant (updating `HostState::limits` and writing the effective outputs), or `1`
/// on refusal (emitting `reject OXS-E0432`).
///
/// When `fuel_enabled == 0` (`fuel: off` native build, D-50), fuel and `pump_fuel` requests cannot
/// be enforced: if the module requested either (`ignore_limits == 0`), a `OXS-W0431` warning is
/// emitted to `stderr` while memory limits continue to be checked and enforced.
#[no_mangle]
pub unsafe extern "C" fn oxih_resolve_limits(
    req_has_fuel: u8,
    req_fuel: u64,
    req_has_pump: u8,
    req_pump: u64,
    req_has_mem_mib: u8,
    req_mem_mib: u32,
    host_fuel: u64,
    host_max_pages: u32,
    host_max_fuel: u64,
    allow_unlimited: c_int,
    unlimited_fuel: c_int,
    policy_mode: c_int,
    ignore_limits: c_int,
    has_timeout: c_int,
    fuel_enabled: c_int,
    out_fuel: *mut u64,
    out_pump_fuel: *mut u64,
    out_unlimited: *mut c_int,
    out_max_pages: *mut u32,
) -> c_int {
    guard(1, || {
        let def = Limits::default();
        let fuel_per_call = if host_fuel == 0 { def.fuel_per_call } else { host_fuel };
        let base = Limits {
            fuel_per_call,
            pump_fuel: def.pump_fuel.max(fuel_per_call),
            max_memory_pages: if host_max_pages == 0 { def.max_memory_pages } else { host_max_pages },
            unlimited_fuel: unlimited_fuel != 0,
            ..def
        };
        let mut policy = LimitsPolicy::from_limits(&base);
        if host_max_fuel > 0 {
            policy.max_fuel_per_call = policy.max_fuel_per_call.max(host_max_fuel);
            policy.max_pump_fuel = policy.max_pump_fuel.max(host_max_fuel);
        }
        if allow_unlimited != 0 {
            policy.allow_unlimited = true;
        }
        policy.mode = match policy_mode {
            1 => PolicyMode::GrantLess,
            2 => PolicyMode::Grant,
            _ => PolicyMode::Refuse,
        };
        let req = if ignore_limits != 0 {
            None
        } else if fuel_enabled == 0 {
            if req_has_fuel != 0 || req_has_pump != 0 {
                let msg = oxiscript_abi::codes::lookup("OXS-W0431")
                    .map_or_else(|| "fuel not enforced in this native build".to_string(), |c| c.message);
                let _ = writeln!(std::io::stderr().lock(), "warning[OXS-W0431]: {msg}");
            }
            let r = LimitsRequest {
                fuel: None,
                pump_fuel: None,
                memory_mib: if req_has_mem_mib != 0 { Some(req_mem_mib) } else { None },
                module_mib: None,
            };
            if r.is_empty() {
                None
            } else {
                Some(r)
            }
        } else {
            let r = LimitsRequest {
                fuel: match req_has_fuel {
                    1 => Some(FuelRequest::Finite(req_fuel)),
                    2 => Some(FuelRequest::Unlimited),
                    _ => None,
                },
                pump_fuel: if req_has_pump != 0 { Some(req_pump) } else { None },
                memory_mib: if req_has_mem_mib != 0 { Some(req_mem_mib) } else { None },
                module_mib: None,
            };
            if r.is_empty() {
                None
            } else {
                Some(r)
            }
        };
        if let Ok(dec) = decide(&policy, &base, req.as_ref(), has_timeout != 0) {
            let eff = dec.effective;
            if !out_fuel.is_null() {
                unsafe { *out_fuel = eff.fuel_per_call };
            }
            if !out_pump_fuel.is_null() {
                unsafe { *out_pump_fuel = eff.pump_fuel };
            }
            if !out_unlimited.is_null() {
                unsafe { *out_unlimited = c_int::from(eff.unlimited_fuel) };
            }
            if !out_max_pages.is_null() {
                unsafe { *out_max_pages = eff.max_memory_pages };
            }
            with_state(|st| {
                st.limits = eff;
            });
            0
        } else {
            with_state(|st| emit(st, "reject OXS-E0432".into()));
            1
        }
    })
}

/// The transcript so far (for tests of this crate).
pub fn transcript() -> Vec<String> {
    with_state(|st| st.transcript.clone()).unwrap_or_default()
}

/// Print the transcript to stdout.
#[no_mangle]
pub extern "C" fn oxih_t_print() {
    guard((), || {
        with_state(|st| {
            if st.stream {
                return; // already printed line by line
            }
            let out = std::io::stdout();
            let mut o = out.lock();
            for l in &st.transcript {
                let _ = writeln!(o, "{l}");
            }
            let _ = o.flush();
        });
    });
}

/// The interfaces this host provides.
pub fn provided_interfaces() -> Vec<Interface> {
    let mut v = idl::parse(idl::EXAMPLE_LOG_IDL).expect("log idl");
    v.extend(idl::parse(idl::EXAMPLE_STATE_IDL).expect("state idl"));
    v
}
