//! Running a module two ways and printing the same transcript: the wasmi reference (the real
//! `oxiscript-runtime`) and the native executable. See `oxiscript-native-host` for the line format.

use crate::inspect;
use oxiscript_native_host::{describe_trap, format_value, log_line, Caps};
use oxiscript_runtime::{Error, Grants, Host, HostOptions, Limits, LimitsPolicy, PolicyMode, Value};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Instant;

/// `ty` 0 i32, 1 i64, 2 f32, 3 f64; `bits` as in the transcript (floats as bit patterns).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Arg {
    pub ty: u8,
    pub bits: u64,
}

impl Arg {
    pub fn i32(v: i32) -> Arg {
        Arg { ty: 0, bits: u64::from(v as u32) }
    }
    pub fn i64(v: i64) -> Arg {
        Arg { ty: 1, bits: v as u64 }
    }
    pub fn f32(v: f32) -> Arg {
        Arg { ty: 2, bits: u64::from(v.to_bits()) }
    }
    pub fn f64(v: f64) -> Arg {
        Arg { ty: 3, bits: v.to_bits() }
    }
    /// The command-line form of the native driver: `i32:5`, `i64:-1`, `f32:0x3fc00000`, `f64:0x...`.
    pub fn cli(self) -> String {
        match self.ty {
            0 => format!("i32:{}", self.bits as u32 as i32),
            1 => format!("i64:{}", self.bits as i64),
            2 => format!("f32:0x{:x}", self.bits),
            _ => format!("f64:0x{:x}", self.bits),
        }
    }
    pub fn parse(s: &str) -> Result<Arg, String> {
        let bad = || format!("bad argument `{s}` (i32:N, i64:N, f32:0xBITS, f64:0xBITS)");
        let (ty, v) = s.split_once(':').ok_or_else(bad)?;
        Ok(match ty {
            "i32" => Arg::i32(v.parse().map_err(|_| bad())?),
            "i64" => Arg::i64(v.parse().map_err(|_| bad())?),
            "f32" => Arg { ty: 2, bits: u64::from_str_radix(v.strip_prefix("0x").ok_or_else(bad)?, 16).map_err(|_| bad())? },
            "f64" => Arg { ty: 3, bits: u64::from_str_radix(v.strip_prefix("0x").ok_or_else(bad)?, 16).map_err(|_| bad())? },
            _ => return Err(bad()),
        })
    }
}

#[derive(Clone, Debug)]
pub struct Call {
    pub name: String,
    pub args: Vec<Arg>,
}

#[derive(Clone, Debug)]
#[allow(clippy::struct_excessive_bools)]
pub struct Script {
    pub calls: Vec<Call>,
    pub deinit: bool,
    /// Memory ceiling in 64 KiB pages (`Limits::max_memory_pages`).
    pub max_pages: u32,
    /// Wall-clock timeout of the native run (ms), 0 = none.
    pub timeout_ms: u64,
    /// Per-call fuel limit (`None` -> `Limits::default().fuel_per_call`).
    pub fuel: Option<u64>,
    /// Policy ceiling for `@limits(fuel: ...)` (`None` -> `fuel`).
    pub max_fuel: Option<u64>,
    /// Allow `@limits(fuel: "unlimited")` requests (requires `timeout_ms > 0`).
    pub allow_unlimited: bool,
    /// Operator unlimited fuel override.
    pub unlimited_fuel: bool,
    /// Resource policy mode when a program requests more than host maxima.
    pub limits_mode: PolicyMode,
    /// Honour `@limits` / manifest limits (default `true` in stage 8.2b part 2).
    pub honour_limits: bool,
    /// Emit `fuel <phase> <units>` lines in transcripts for exact differential unit checks.
    pub report_fuel: bool,
    /// Optional explicit fuel-mode assertion (`Some(true)` -> `--fuel-mode on`, `Some(false)` -> `--fuel-mode off`).
    pub fuel_mode: Option<bool>,
}

impl Default for Script {
    fn default() -> Self {
        Script {
            calls: vec![],
            deinit: true,
            max_pages: Limits::default().max_memory_pages,
            timeout_ms: 20_000,
            fuel: None,
            max_fuel: None,
            allow_unlimited: false,
            unlimited_fuel: false,
            limits_mode: PolicyMode::Refuse,
            honour_limits: true,
            report_fuel: false,
            fuel_mode: None,
        }
    }
}

fn to_value(a: &Arg) -> Value {
    match a.ty {
        0 => Value::I32(a.bits as u32 as i32),
        1 => Value::I64(a.bits as i64),
        2 => Value::F32(f32::from_bits(a.bits as u32)),
        _ => Value::F64(f64::from_bits(a.bits)),
    }
}

fn from_value(v: &Value) -> Option<(u8, u64)> {
    Some(match v {
        Value::I32(x) => (0, u64::from(*x as u32)),
        Value::I64(x) => (1, *x as u64),
        Value::F32(x) => (2, u64::from(x.to_bits())),
        Value::F64(x) => (3, x.to_bits()),
        _ => return None,
    })
}

/// The transcript of running `script` on wasmi under the real runtime.
pub fn run_reference(wasm: &[u8], script: &Script) -> Result<Vec<String>, String> {
    // the native path may refuse a module the loader also refuses (start section, huge table): `info` is then absent
    let info = inspect::inspect(wasm).ok();
    let def = Limits::default();
    let fuel_per_call = script.fuel.unwrap_or(def.fuel_per_call);
    let pump_fuel = def.pump_fuel.max(fuel_per_call);
    let call_wall_micros = if script.timeout_ms > 0 {
        script.timeout_ms.saturating_mul(1000)
    } else {
        0
    };
    let limits = Limits {
        fuel_per_call,
        pump_fuel,
        max_memory_pages: script.max_pages,
        unlimited_fuel: script.unlimited_fuel,
        call_wall_micros,
        max_module_bytes: 16 << 20,
        ..def
    };
    let mut policy = LimitsPolicy::from_limits(&limits);
    if let Some(mf) = script.max_fuel {
        policy.max_fuel_per_call = policy.max_fuel_per_call.max(mf);
        policy.max_pump_fuel = policy.max_pump_fuel.max(mf);
    }
    policy.allow_unlimited = script.allow_unlimited;
    policy.mode = script.limits_mode;
    let clock: Option<oxiscript_runtime::Clock> = if script.timeout_ms > 0 {
        let t0 = Instant::now();
        Some(Arc::new(move || t0.elapsed().as_micros() as u64))
    } else {
        None
    };
    let host = Host::with_options(
        limits,
        HostOptions {
            ignore_limit_requests: !script.honour_limits,
            limits_policy: Some(policy),
            clock,
            ..HostOptions::default()
        },
    );
    let caps = Caps::new();
    host.register(caps.log.clone()).map_err(|e| e.to_string())?;
    host.register(caps.state.clone()).map_err(|e| e.to_string())?;
    let mut out: Vec<String> = Vec::new();
    let drain = |out: &mut Vec<String>| {
        for l in caps.sink.take() {
            out.push(log_line(&l));
        }
    };
    let trap_line = |e: &Error| -> String {
        match e {
            Error::Trap(t) => format!("trap {}", describe_trap(&t.cause, t.guest_kind_raw)),
            Error::Rejected(r) => format!("reject {}", r.code),
            other => format!("error {}", other.code()),
        }
    };
    let mut rt = match host.instantiate(wasm, Grants::all()) {
        Ok(rt) => rt,
        Err(e) => {
            drain(&mut out);
            out.push(trap_line(&e));
            if script.report_fuel {
                if let Error::Trap(t) = &e {
                    out.push(format!("fuel init {}", t.fuel_used));
                }
            }
            return Ok(out);
        }
    };
    drain(&mut out);
    if script.report_fuel {
        out.push(format!("fuel init {}", rt.last_fuel_used()));
    }
    for c in &script.calls {
        let args: Vec<Value> = c.args.iter().map(to_value).collect();
        match rt.call_export(&c.name, &args) {
            Ok(res) => {
                drain(&mut out);
                match res.first().map(from_value) {
                    None => out.push(format!("ret {} void", c.name)),
                    Some(Some((ty, bits))) => out.push(format!("ret {} {}", c.name, format_value(ty, bits))),
                    Some(None) => return Err("unexpected result type".into()),
                }
                if script.report_fuel {
                    out.push(format!("fuel {} {}", c.name, rt.last_fuel_used()));
                }
            }
            Err(e @ Error::Trap(_)) => {
                drain(&mut out);
                out.push(trap_line(&e));
                if script.report_fuel {
                    if let Error::Trap(t) = &e {
                        out.push(format!("fuel {} {}", c.name, t.fuel_used));
                    }
                }
                return Ok(out);
            }
            Err(e) => return Err(format!("call `{}`: {e}", c.name)),
        }
    }
    let has = |n: &str| info.as_ref().is_some_and(|i| i.exports.iter().any(|(e, _)| e == n));
    if script.deinit && has("oxi_deinit") && has("oxi_collect_cycles") && has("oxi_live_objects") {
        match rt.deinit() {
            Ok(live) => {
                drain(&mut out);
                out.push(format!("deinit live={live}"));
            }
            Err(e) => {
                drain(&mut out);
                out.push(trap_line(&e));
            }
        }
    }
    Ok(out)
}

#[derive(Debug)]
pub struct NativeRun {
    pub lines: Vec<String>,
    pub exit_code: Option<i32>,
    pub stderr: String,
}

/// Run the native executable on `script` and collect its transcript.
///
/// `OXI_NATIVE_RUNNER` (a command, e.g. `scripts/boards/qemu-armv6.sh`) runs the executable through an emulator or a
/// remote shim for a cross-built executable (board simulators, `scripts/boards/`): the runner gets the executable as its
/// first argument and the driver arguments after it. The wall-clock timeout is multiplied by `OXI_NATIVE_TIMEOUT_SCALE`
/// (default 1).
pub fn run_native(exe: &Path, script: &Script) -> Result<NativeRun, String> {
    let mut cmd = match std::env::var("OXI_NATIVE_RUNNER").ok().filter(|r| !r.is_empty()) {
        Some(r) => {
            let mut c = Command::new(r);
            c.arg(exe);
            c
        }
        None => Command::new(exe),
    };
    let scale: u64 = std::env::var("OXI_NATIVE_TIMEOUT_SCALE").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    cmd.arg("run").args(["--max-pages", &script.max_pages.to_string()]);
    if script.timeout_ms > 0 {
        cmd.args(["--timeout-ms", &(script.timeout_ms.saturating_mul(scale).min(2_000_000_000)).to_string()]);
    }
    if let Some(f) = script.fuel {
        cmd.args(["--fuel", &f.to_string()]);
    }
    if let Some(mf) = script.max_fuel {
        cmd.args(["--max-fuel", &mf.to_string()]);
    }
    if script.allow_unlimited {
        cmd.arg("--allow-unlimited");
    }
    if script.unlimited_fuel {
        cmd.arg("--unlimited-fuel");
    }
    match script.limits_mode {
        PolicyMode::Refuse => {}
        PolicyMode::GrantLess => {
            cmd.args(["--limits-mode", "grant-less"]);
        }
        PolicyMode::Grant => {
            cmd.args(["--limits-mode", "grant"]);
        }
    }
    if !script.honour_limits {
        cmd.arg("--ignore-limits");
    }
    if script.report_fuel {
        cmd.arg("--report-fuel");
    }
    if let Some(fm) = script.fuel_mode {
        cmd.args(["--fuel-mode", if fm { "on" } else { "off" }]);
    }
    for c in &script.calls {
        cmd.args(["--call", &c.name]);
        for a in &c.args {
            cmd.arg(a.cli());
        }
    }
    if script.deinit {
        cmd.arg("--deinit");
    }
    let out = cmd.stdin(Stdio::null()).output().map_err(|e| format!("{}: {e}", exe.display()))?;
    Ok(NativeRun {
        lines: String::from_utf8_lossy(&out.stdout).lines().map(str::to_string).collect(),
        exit_code: out.status.code(),
        stderr: String::from_utf8_lossy(&out.stderr).to_string(),
    })
}

/// `Ok` when identical; `Err` with the first differing line.
pub fn compare(reference: &[String], native: &[String]) -> Result<(), String> {
    for i in 0..reference.len().max(native.len()) {
        let (a, b) = (reference.get(i), native.get(i));
        if a != b {
            return Err(format!("line {}: wasmi {:?} / native {:?}", i + 1, a, b));
        }
    }
    Ok(())
}
