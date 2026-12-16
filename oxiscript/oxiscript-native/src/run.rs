//! Running a module two ways and printing the same transcript: the wasmi reference (the real
//! `oxiscript-runtime`) and the native executable. See `oxiscript-native-host` for the line format.

use crate::inspect;
use oxiscript_native_host::{describe_trap, format_value, log_line, Caps};
use oxiscript_runtime::caps::timer::VirtualClock;
use oxiscript_runtime::{Error, Grants, Host, HostOptions, Limits, LimitsPolicy, PolicyMode, Runtime, Value};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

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
    /// A command that runs the executable (an emulator or a remote shim for a cross-built executable, board simulators of
    /// `scripts/boards/`): it gets the executable as its first argument and the driver arguments after it. `None` (default)
    /// runs the executable itself. Set only by an explicit opt-in ([`Script::with_board_env`]); never in a hosting context.
    pub runner: Option<std::path::PathBuf>,
    /// Multiplier of `timeout_ms` for a slow runner (`1` = none; `0` is refused by [`run_native`]).
    pub timeout_scale: u64,
    /// Optional module byte size limit (`None` = disabled for local operator scripts).
    pub max_module_bytes: Option<usize>,
    /// Use deterministic [`VirtualClock`] for `host:timer@1` and pump scheduling.
    pub virtual_clock: bool,
    /// Maximum pump turns after init/call (`None` -> `100_000`, `Some(0)` -> unlimited).
    pub max_pump_turns: Option<usize>,
}

/// Largest accepted `timeout_scale` (QEMU user mode is 5-30x slower than the board).
pub const MAX_TIMEOUT_SCALE: u64 = 1000;

impl Script {
    /// Opt in to the board-simulator environment (BA-2b2r2-05): `OXI_NATIVE_RUNNER` (a command, e.g.
    /// `scripts/boards/qemu-armv6.sh`) sets [`Script::runner`], `OXI_NATIVE_TIMEOUT_SCALE` (an integer
    /// `1..=MAX_TIMEOUT_SCALE`) sets [`Script::timeout_scale`]. Only the `oxi-native` command line and the
    /// differential test harness call this; the library itself never reads these variables, so an embedder
    /// (a server) cannot be redirected by its environment.
    pub fn with_board_env(mut self) -> Result<Script, String> {
        if let Some(r) = std::env::var_os("OXI_NATIVE_RUNNER").filter(|r| !r.is_empty()) {
            self.runner = Some(std::path::PathBuf::from(r));
        }
        if let Some(v) = std::env::var_os("OXI_NATIVE_TIMEOUT_SCALE") {
            let v = v.to_string_lossy();
            self.timeout_scale = v.trim().parse::<u64>().ok().filter(|n| (1..=MAX_TIMEOUT_SCALE).contains(n)).ok_or_else(|| format!("OXI_NATIVE_TIMEOUT_SCALE must be an integer 1..={MAX_TIMEOUT_SCALE}, got `{v}`"))?;
        }
        Ok(self)
    }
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
            runner: None,
            timeout_scale: 1,
            max_module_bytes: None,
            virtual_clock: false,
            max_pump_turns: None,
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
        pump_wall_micros: if script.virtual_clock && !script.unlimited_fuel { 0 } else { def.pump_wall_micros },
        max_module_bytes: script.max_module_bytes,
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
            module_limit_hint: Some("host: oxi-native (raise --max-module-mib N or omit it to disable)".into()),
            ..HostOptions::default()
        },
    );
    let caps = if script.virtual_clock {
        Caps::with_virtual_clock(VirtualClock::new(0))
    } else {
        Caps::new()
    };
    host.register(caps.log.clone()).map_err(|e| e.to_string())?;
    host.register(caps.state.clone()).map_err(|e| e.to_string())?;
    host.register(caps.timer.clone()).map_err(|e| e.to_string())?;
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
    let pump_after_turn = |rt: &mut Runtime, out: &mut Vec<String>, wall_deadline: Option<Instant>| -> Result<bool, String> {
        let max_turns = script.max_pump_turns.unwrap_or(100_000);
        let mut turns = 0usize;
        loop {
            if max_turns > 0 && turns >= max_turns {
                drain(out);
                out.push("error OXS-E0427".into());
                return Ok(true);
            }
            if wall_deadline.is_some_and(|d| Instant::now() >= d) {
                drain(out);
                out.push("trap OXS-E0428 host_failure".into());
                return Ok(false);
            }
            let now = caps.timer_ctrl.now_ms();
            let stats = match rt.pump() {
                Ok(st) => {
                    drain(out);
                    st
                }
                Err(e @ Error::Trap(_)) => {
                    drain(out);
                    out.push(trap_line(&e));
                    return Ok(false);
                }
                Err(e) => return Err(format!("pump: {e}")),
            };
            let next_tick = match rt.tick(i64::try_from(now).unwrap_or(i64::MAX)) {
                Ok(next) => {
                    drain(out);
                    next
                }
                Err(e @ Error::Trap(_)) => {
                    drain(out);
                    out.push(trap_line(&e));
                    return Ok(false);
                }
                Err(e) => return Err(format!("tick: {e}")),
            };
            turns += 1;
            let tick_ready_now = next_tick >= 0 && (next_tick as u64) <= now;
            if stats.released > 0
                || stats.delivered > 0
                || stats.pending_releases > 0
                || stats.pending_events > 0
                || tick_ready_now
                || caps.timer_ctrl.has_due()
            {
                continue;
            }
            // BA-NP-05: `rt.tick()` may have queued capability events (e.g. `host:state` watchers)
            // or closure releases on a turn where `rt.pump()` did 0 work. When still within
            // `max_turns`, probe `rt.pump()` before declaring idle or advancing the clock.
            if max_turns == 0 || turns < max_turns {
                let probe = match rt.pump() {
                    Ok(st) => {
                        drain(out);
                        st
                    }
                    Err(e @ Error::Trap(_)) => {
                        drain(out);
                        out.push(trap_line(&e));
                        return Ok(false);
                    }
                    Err(e) => return Err(format!("pump: {e}")),
                };
                if probe.released > 0
                    || probe.delivered > 0
                    || probe.pending_releases > 0
                    || probe.pending_events > 0
                {
                    let now2 = caps.timer_ctrl.now_ms();
                    let next2 = match rt.tick(i64::try_from(now2).unwrap_or(i64::MAX)) {
                        Ok(next) => {
                            drain(out);
                            next
                        }
                        Err(e @ Error::Trap(_)) => {
                            drain(out);
                            out.push(trap_line(&e));
                            return Ok(false);
                        }
                        Err(e) => return Err(format!("tick: {e}")),
                    };
                    turns += 1;
                    let _ = next2;
                    continue;
                }
            }
            let timer_next = caps.timer_ctrl.next_deadline_ms();
            let tick_next = if next_tick >= 0 { Some(next_tick as u64) } else { None };
            let next_wakeup = match (timer_next, tick_next) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            };
            match next_wakeup {
                None => return Ok(true),
                Some(target_ms) => {
                    if caps.timer_ctrl.advance_virtual_to(target_ms) {
                        continue;
                    }
                    // BA-NP-06: sleep in bounded 50 ms chunks until `target_ms` (or a timer
                    // becomes due), without burning `max_turns` or calling spurious `rt.tick()`.
                    loop {
                        let now_inst = Instant::now();
                        if wall_deadline.is_some_and(|d| now_inst >= d) {
                            drain(out);
                            out.push("trap OXS-E0428 host_failure".into());
                            return Ok(false);
                        }
                        let cur_ms = caps.timer_ctrl.now_ms();
                        if cur_ms >= target_ms || caps.timer_ctrl.has_due() {
                            break;
                        }
                        let wait_ms = target_ms.saturating_sub(cur_ms).min(50);
                        let mut dur = Duration::from_millis(wait_ms);
                        if let Some(d) = wall_deadline {
                            dur = dur.min(d.saturating_duration_since(now_inst));
                        }
                        if dur.is_zero() {
                            break;
                        }
                        std::thread::sleep(dur);
                    }
                }
            }
        }
    };
    let wall_deadline = (script.timeout_ms > 0).then(|| Instant::now() + Duration::from_millis(script.timeout_ms));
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
    if !pump_after_turn(&mut rt, &mut out, wall_deadline)? {
        return Ok(out);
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
                if !pump_after_turn(&mut rt, &mut out, wall_deadline)? {
                    return Ok(out);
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
    /// The signal that ended the child (its own fault, a forwarded Ctrl-C), when it did not exit.
    pub signal: Option<i32>,
    pub stderr: String,
}

impl NativeRun {
    /// The shell convention: the exit code, `128 + signal` after a signal, `None` when the caller killed the child.
    pub fn shell_status(&self) -> Option<i32> {
        self.exit_code.or(self.signal.map(|s| 128 + s))
    }
}

/// Extra time the caller waits past the executable's own wall clock before it kills the run.
const PARENT_DEADLINE_MARGIN_MS: u64 = 10_000;

/// Run the native executable on `script` and collect its transcript.
///
/// [`Script::runner`] runs it through an emulator (board simulators); the wall-clock timeout is multiplied by
/// [`Script::timeout_scale`]. When the run has a timeout, the caller also kills the child
/// `PARENT_DEADLINE_MARGIN_MS` after it (BA-2b2r2-06): a child whose own timer was defeated, or a hung runner,
/// cannot block the caller forever.
pub fn run_native(exe: &Path, script: &Script) -> Result<NativeRun, String> {
    if !(1..=MAX_TIMEOUT_SCALE).contains(&script.timeout_scale) {
        return Err(format!("timeout_scale must be 1..={MAX_TIMEOUT_SCALE}, got {}", script.timeout_scale));
    }
    let mut cmd = match &script.runner {
        Some(r) => {
            let mut c = Command::new(r);
            c.arg(exe);
            c
        }
        None => Command::new(exe),
    };
    let scale = script.timeout_scale;
    let timeout_ms = script.timeout_ms.saturating_mul(scale).min(2_000_000_000);
    cmd.arg("run").args(["--max-pages", &script.max_pages.to_string()]);
    if timeout_ms > 0 {
        cmd.args(["--timeout-ms", &timeout_ms.to_string()]);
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
    if script.virtual_clock {
        cmd.arg("--virtual-clock");
    }
    if let Some(mt) = script.max_pump_turns {
        cmd.args(["--max-pump-turns", &mt.to_string()]);
    }
    let deadline = (timeout_ms > 0).then(|| std::time::Duration::from_millis(timeout_ms + PARENT_DEADLINE_MARGIN_MS));
    let (stdout, stderr, code, signal) = output_until(&mut cmd, deadline).map_err(|e| format!("{}: {e}", exe.display()))?;
    Ok(NativeRun { lines: String::from_utf8_lossy(&stdout).lines().map(str::to_string).collect(), exit_code: code, signal, stderr })
}

/// The signal a front end asks [`run_native`] to pass on to the child's process group (0 = none).
static FORWARD: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// Ask every running [`run_native`] to deliver `sig` (SIGINT, SIGTERM) to its child's process group (BA-2b2r2-06 put the
/// child in its own group, so a Ctrl-C at the terminal no longer reaches it). Only an atomic store: it may be called
/// from a signal handler. The library installs no handler itself; the `oxi-native` command line does.
pub fn forward_signal(sig: i32) {
    FORWARD.store(sig, std::sync::atomic::Ordering::SeqCst);
}

extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
    fn signal(sig: i32, handler: usize) -> usize;
}

/// Signal `sig` to the whole process group led by `pid`.
fn signal_group(pid: u32, sig: i32) {
    if let Ok(p) = i32::try_from(pid) {
        if p > 0 {
            // SAFETY: plain syscall wrapper; a negative pid addresses the group `p` that `process_group(0)` created.
            unsafe { kill(-p, sig) };
        }
    }
}

/// SIGKILL to the whole process group led by `pid`.
fn kill_group(pid: u32) {
    signal_group(pid, 9);
}

/// Stdout, stderr, exit code, terminating signal.
type Output = (Vec<u8>, String, Option<i32>, Option<i32>);

/// Like `Command::output`, but kills the child once `deadline` has passed (the exit code is then `None` and the
/// stderr text says why).
fn output_until(cmd: &mut Command, deadline: Option<std::time::Duration>) -> std::io::Result<Output> {
    use std::io::Read;
    use std::os::unix::process::ExitStatusExt;
    use std::os::unix::process::CommandExt;
    // its own process group, so the deadline also ends what a runner (a shell script, QEMU) started: a grandchild
    // holding the pipes would otherwise keep the readers below blocked after the direct child is gone
    // SIGINT/SIGTERM at their default in the child even when this process ignores them (a background job): the front end
    // that forwards them must be able to end it, also before the driver's own start-up has run
    // SAFETY: `signal` is async-signal-safe and the closure touches nothing else.
    unsafe {
        cmd.pre_exec(|| {
            signal(2, 0);
            signal(15, 0);
            Ok(())
        });
    }
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0).spawn()?;
    let drain = |p: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut p) = p {
                let _ = p.read_to_end(&mut buf);
            }
            buf
        })
    };
    let out_t = drain(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err_t = drain(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let t0 = Instant::now();
    let mut killed = None;
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        let sig = FORWARD.swap(0, std::sync::atomic::Ordering::SeqCst);
        if sig > 0 {
            signal_group(child.id(), sig);
        }
        if let Some(d) = deadline {
            if t0.elapsed() >= d {
                kill_group(child.id());
                let _ = child.kill();
                killed = Some(d);
                break child.wait()?;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    let stdout = out_t.join().unwrap_or_default();
    let mut stderr = String::from_utf8_lossy(&err_t.join().unwrap_or_default()).to_string();
    if let Some(d) = killed {
        stderr += "oxi-native: killed by the caller after ";
        stderr += &d.as_millis().to_string();
        stderr += " ms (the executable's own wall clock did not stop it)\n";
        return Ok((stdout, stderr, None, None));
    }
    Ok((stdout, stderr, status.code(), status.signal()))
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
