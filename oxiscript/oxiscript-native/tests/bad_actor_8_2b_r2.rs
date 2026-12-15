#![allow(clippy::borrow_as_ptr, clippy::verbose_bit_mask, clippy::case_sensitive_file_extension_comparisons, clippy::zombie_processes, clippy::needless_raw_string_hashes, clippy::format_push_string, clippy::format_collect, clippy::doc_markdown, clippy::too_many_lines, clippy::cast_possible_truncation, clippy::cast_possible_wrap, clippy::cast_sign_loss, clippy::unreadable_literal, clippy::similar_names, clippy::many_single_char_names)]
//! BAD ACTOR round 2, stage 8.2b part 2 (the `fuel: on|off` scheme of D-50, cost table v2, `meter::verify`/`strip`,
//! native housekeeping, `fuel: off` guards, `emit-c`, `OXI_NATIVE_RUNNER` / `OXI_NATIVE_TIMEOUT_SCALE`).
//!
//! Convention: `r_*` reproduces a finding (and passes once it is fixed), `probe_*` is an attack that held.
//! Report: `docs/stages/8.2b/bad-actor-slice2-r2.md`. Findings are `BA-2b2r2-NN`.
//!
//! Needs the w2c2 toolchain (`scripts/w2c2/fetch.sh`, `OXI_W2C2_SRC`); without it the tests that need
//! it SKIP loudly (`OXI_REQUIRE_W2C2=1` makes that a failure). Every test that builds uses its own
//! cache directory under `$TMPDIR`, so a stale shared cache cannot decide a result.

use oxiscript_native::{build_exe, run_native, run_reference, Arg, BuildOptions, Call, NativeExe, Script, Toolchain};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

// ---------------------------------------------------------------- harness

fn toolchain() -> Option<Toolchain> {
    if std::env::var("OXI_NATIVE_HOST_LIB").is_err() {
        let _ = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into())).args(["build", "-p", "oxiscript-native-host"]).status();
    }
    match Toolchain::discover() {
        Ok(t) => Some(t),
        Err(e) => {
            assert!(std::env::var("OXI_REQUIRE_W2C2").is_err(), "OXI_REQUIRE_W2C2 is set but the toolchain is missing: {e}");
            eprintln!("SKIPPED (not evidence): w2c2 toolchain unavailable: {e}");
            None
        }
    }
}

static SEQ: AtomicUsize = AtomicUsize::new(0);

/// A fresh, private directory under `$TMPDIR` for one test.
fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ba82b2r2-{}-{}-{tag}", std::process::id(), SEQ.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn opts(cache: &Path) -> BuildOptions {
    BuildOptions { opt: "1".into(), fuel: true, cache_dir: Some(cache.to_path_buf()), ..Default::default() }
}

fn compile(src: &str) -> Vec<u8> {
    oxiscript_lower::compile_source(
        src,
        &oxiscript_native_host::provided_interfaces(),
        &oxiscript_lower::Options {
            instrument_fuel: true,
            ..oxiscript_lower::Options::default()
        },
    )
    .unwrap_or_else(|e| panic!("compile failed: {e}\n{src}"))
}

/// A built executable in its own cache directory, removed when the value is dropped.
struct Built {
    exe: NativeExe,
    dir: PathBuf,
}

impl std::ops::Deref for Built {
    type Target = NativeExe;
    fn deref(&self) -> &NativeExe {
        &self.exe
    }
}

impl Drop for Built {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn script(calls: &[(&str, Vec<Arg>)]) -> Script {
    Script { calls: calls.iter().map(|(n, a)| Call { name: (*n).to_string(), args: a.clone() }).collect(), ..Script::default() }
}

fn i(v: i32) -> Arg {
    Arg::i32(v)
}

/// Both transcripts, with the native exit code.
fn both(exe: &NativeExe, wasm: &[u8], s: &Script) -> (Vec<String>, Vec<String>, Option<i32>, String) {
    let r = run_reference(wasm, s).expect("reference run");
    let n = run_native(&exe.path, s).expect("native run");
    (r, n.lines, n.exit_code, n.stderr)
}

// ---------------------------------------------------------------- hand-made modules
//
// A module that satisfies the whole ABI table of `oxiscript_abi::exports` (so wasmi's loader accepts
// it) with stub runtime functions; `user` adds functions, exports, tables, a start section, ...
// `skip` leaves ABI rows out, `globals` overrides ABI global values.

fn wty(t: oxiscript_abi::WasmTy) -> &'static str {
    match t {
        oxiscript_abi::WasmTy::I32 => "i32",
        oxiscript_abi::WasmTy::I64 => "i64",
        oxiscript_abi::WasmTy::F32 => "f32",
        oxiscript_abi::WasmTy::F64 => "f64",
        _ => unreachable!(),
    }
}

struct Wat<'a> {
    needs: &'a [&'a str],
    pages: u32,
    max_pages: Option<u32>,
    user: &'a str,
    skip: &'a [&'a str],
    abi_version: u32,
    init_body: &'a str,
}

impl Default for Wat<'_> {
    fn default() -> Self {
        Wat { needs: &[], pages: 1, max_pages: None, user: "", skip: &[], abi_version: oxiscript_abi::layout::ABI_VERSION, init_body: "" }
    }
}

fn module(w: &Wat) -> Vec<u8> {
    use oxiscript_abi::exports::{ExportKind, EXPORTS};
    let mut manifest = format!("oxi-manifest 1\\0aabi {}.{}\\0aedition 2026\\0aprofile default\\0a", oxiscript_abi::layout::ABI_VERSION >> 16, oxiscript_abi::layout::ABI_VERSION & 0xFFFF);
    for n in w.needs {
        let ty = if n.starts_with("host:log") { "Log" } else { "State" };
        manifest.push_str(&format!("needs {n} {ty}\\0a"));
    }
    let mut m = String::from("(module\n");
    m.push_str(&format!("  (@custom \"oxi.manifest\" \"{manifest}\")\n"));
    m.push_str(w.user);
    m.push('\n');
    for spec in EXPORTS {
        if w.skip.contains(&spec.name) {
            continue;
        }
        match spec.kind {
            ExportKind::Memory => {
                let max = w.max_pages.map_or_default(|x| format!(" {x}"));
                m.push_str(&format!("  (memory (export \"memory\") {}{max})\n", w.pages));
            }
            ExportKind::Global | ExportKind::MutGlobal => {
                let v = match spec.name {
                    oxiscript_abi::exports::ABI_VERSION => w.abi_version,
                    oxiscript_abi::exports::SCRATCH_PTR => 1024,
                    oxiscript_abi::exports::SCRATCH_CAP => 4096,
                    _ => 0,
                };
                let ty = if spec.kind == ExportKind::MutGlobal { "(mut i32)" } else { "i32" };
                m.push_str(&format!("  (global (export \"{}\") {ty} (i32.const {v}))\n", spec.name));
            }
            ExportKind::Func => {
                let params: String = if spec.name == oxiscript_abi::exports::INIT { w.needs.iter().map(|_| " i32").collect() } else { spec.params.iter().map(|t| format!(" {}", wty(*t))).collect() };
                let p = if params.is_empty() { String::new() } else { format!(" (param{params})") };
                let r: String = spec.results.iter().map(|t| format!(" {}", wty(*t))).collect();
                let rs = if r.is_empty() { String::new() } else { format!(" (result{r})") };
                let body: String = if spec.name == oxiscript_abi::exports::INIT { w.init_body.to_string() } else if spec.name == oxiscript_abi::exports::TICK { "(i64.const -1)".to_string() } else { spec.results.iter().map(|t| format!(" ({}.const 0)", wty(*t))).collect() };
                m.push_str(&format!("  (func (export \"{}\"){p}{rs} {body})\n", spec.name));
            }
        }
    }
    m.push(')');
    wat::parse_str(&m).unwrap_or_else(|e| panic!("wat: {e}\n{m}"))
}



fn fueled(calls: &[(&str, Vec<Arg>)], fuel: u64) -> Script {
    Script { fuel: Some(fuel), report_fuel: true, timeout_ms: 20_000, ..script(calls) }
}

/// `module` put through the compiler's meter, exactly as compiled programs are.
fn metered(w: &Wat) -> Vec<u8> {
    oxiscript_wasm::meter::instrument(&module(w)).unwrap_or_else(|e| panic!("meter: {}", e.message))
}

// ---------------------------------------------------------------- launcher plumbing (Linux layouts)

#[repr(C)]
struct SigSet([u64; 16]);
#[repr(C)]
struct RLimit {
    cur: u64,
    max: u64,
}
#[repr(C)]
struct Timeval {
    sec: i64,
    usec: i64,
}
#[repr(C)]
struct Rusage {
    utime: Timeval,
    stime: Timeval,
    maxrss: i64,
    rest: [i64; 13],
}
extern "C" {
    fn sigemptyset(set: *mut SigSet) -> i32;
    fn sigaddset(set: *mut SigSet, sig: i32) -> i32;
    fn sigprocmask(how: i32, set: *const SigSet, old: *mut SigSet) -> i32;
    fn setrlimit(res: i32, rl: *const RLimit) -> i32;
    fn getrlimit(res: i32, rl: *mut RLimit) -> i32;
    fn wait4(pid: i32, status: *mut i32, options: i32, ru: *mut Rusage) -> i32;
}
const SIG_BLOCK: i32 = 0;
const SIGALRM: i32 = 14;
const RLIMIT_STACK: i32 = 3;
const RLIMIT_AS: i32 = 9;
const RLIM_INFINITY: u64 = u64::MAX;

const RUNAWAY: &str = r#"
export function main(): void {}
@host export function spin(): i32 {
  let i: i32 = 0;
  while (true) { i = i +% 1; }
  return i;
}
@host export function rec(n: i32): i32 {
  return rec(n + 1) + 1;
}
"#;

fn build_off(tc: &Toolchain, wasm: &[u8], tag: &str) -> Built {
    let dir = scratch(tag);
    let exe = build_exe(tc, wasm, &BuildOptions { fuel: false, lto: false, ..opts(&dir) }).unwrap_or_else(|e| panic!("native build failed: {e}"));
    assert!(!exe.fuel);
    Built { exe, dir }
}

/// Wait for `child` at most `secs`; kill it and return `None` when it is still running.
fn wait_at_most(child: &mut std::process::Child, secs: u64) -> Option<std::process::ExitStatus> {
    let t0 = std::time::Instant::now();
    while t0.elapsed() < std::time::Duration::from_secs(secs) {
        if let Some(st) = child.try_wait().unwrap() {
            return Some(st);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.wait();
    None
}

/// Spawn, retrying while another test thread holds a just-written executable open (ETXTBSY).
fn spawn_retry(cmd: &mut Command) -> std::process::Child {
    for _ in 0..50 {
        match cmd.spawn() {
            Ok(c) => return c,
            Err(e) if e.raw_os_error() == Some(26) => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(e) => panic!("spawn: {e}"),
        }
    }
    panic!("spawn: executable stayed busy");
}

// ---------------------------------------------------------------- BA-2b2r2-03: an inherited blocked SIGALRM

/// BA-2b2r2-03 (P1): the signal mask survives `exec`. Launched with SIGALRM blocked (a server that handles signals on
/// one thread and blocks them elsewhere, `sigprocmask` before `exec`), a `fuel: off` executable never saw its wall
/// clock: `spin` ran until killed from outside. The driver now unblocks SIGALRM, SIGSEGV and SIGBUS itself.
/// Also BA-2b2r2-07: `bench` refuses a `--fuel-mode` the executable was not built with.
#[test]
fn r_wall_clock_survives_an_inherited_blocked_sigalrm() {
    use std::os::unix::process::CommandExt;
    let Some(tc) = toolchain() else { return };
    let exe = build_off(&tc, &compile(RUNAWAY), "sigmask");
    let mut cmd = Command::new(&exe.path);
    cmd.args(["run", "--timeout-ms", "300", "--call", "spin"]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    // SAFETY: only async-signal-safe calls between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            let mut set = SigSet([0; 16]);
            sigemptyset(&mut set);
            sigaddset(&mut set, SIGALRM);
            sigprocmask(SIG_BLOCK, &set, std::ptr::null_mut());
            Ok(())
        });
    }
    let mut child = spawn_retry(&mut cmd);
    let st = wait_at_most(&mut child, 15);
    assert_eq!(st.and_then(|s| s.code()), Some(124), "a blocked SIGALRM defeated the 300 ms wall clock of a fuel=off build: {st:?}");

    let o = Command::new(&exe.path).args(["bench", "--fuel-mode", "on", "spin", "0", "0", "1", "0"]).output().unwrap();
    assert_eq!(o.status.code(), Some(2), "bench of a fuel=off executable accepted --fuel-mode on: {}", String::from_utf8_lossy(&o.stderr));
}

// ---------------------------------------------------------------- BA-2b2r2-04: an inherited unlimited stack

/// BA-2b2r2-04 (P1): under an inherited `ulimit -s unlimited`, the runaway recursion of a `fuel: off` build grew the C
/// stack to about 3 GB (here capped by RLIMIT_AS 2 GiB; without it, until the machine ran out of memory) before the
/// guard ended it with exit 125: the memory limit of `fuel: off` did not hold. The driver caps an unlimited stack at
/// 64 MiB and says so.
#[test]
fn r_unlimited_stack_limit_is_capped() {
    use std::io::Read;
    use std::os::unix::process::CommandExt;
    let Some(tc) = toolchain() else { return };
    let mut hard = RLimit { cur: 0, max: 0 };
    // SAFETY: plain libc call with a valid out pointer.
    if unsafe { getrlimit(RLIMIT_STACK, &mut hard) } != 0 || hard.max != RLIM_INFINITY {
        eprintln!("SKIPPED (not evidence): the hard stack limit is finite here, an unlimited one cannot be inherited");
        return;
    }
    let exe = build_off(&tc, &compile(RUNAWAY), "stack");
    let mut cmd = Command::new(&exe.path);
    cmd.args(["run", "--timeout-ms", "30000", "--call", "rec", "i32:0"]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped());
    // SAFETY: only async-signal-safe calls between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            let stack = RLimit { cur: RLIM_INFINITY, max: RLIM_INFINITY };
            setrlimit(RLIMIT_STACK, &stack);
            // a safety net for this test machine: at most 2 GiB of address space
            let mut asl = RLimit { cur: 0, max: 0 };
            getrlimit(RLIMIT_AS, &mut asl);
            asl.cur = asl.cur.min(2 << 30);
            setrlimit(RLIMIT_AS, &asl);
            Ok(())
        });
    }
    let mut child = spawn_retry(&mut cmd);
    let mut status = 0i32;
    let mut ru = Rusage { utime: Timeval { sec: 0, usec: 0 }, stime: Timeval { sec: 0, usec: 0 }, maxrss: 0, rest: [0; 13] };
    // SAFETY: waits for our own child; valid out pointers.
    let pid = unsafe { wait4(child.id() as i32, &mut status, 0, &mut ru) };
    assert_eq!(pid, child.id() as i32);
    let mut err = String::new();
    let _ = child.stderr.take().unwrap().read_to_string(&mut err);
    let code = if status & 0x7f == 0 { Some((status >> 8) & 0xff) } else { None };
    eprintln!("exit {code:?}, peak RSS {} KiB, stderr: {err}", ru.maxrss);
    assert_eq!(code, Some(125), "{err}");
    assert!(err.contains("capped at 64 MiB"), "{err}");
    assert!(ru.maxrss < 256 * 1024, "the C stack of a fuel=off runaway recursion reached {} KiB under an unlimited stack limit", ru.maxrss);
}

// ---------------------------------------------------------------- BA-2b2r2-05 / 06: run_native

fn fake_exe(dir: &Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join(name);
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700)).unwrap();
    p
}

fn run_native_retry(exe: &Path, s: &Script) -> Result<oxiscript_native::NativeRun, String> {
    for _ in 0..50 {
        match run_native(exe, s) {
            Err(e) if e.contains("os error 26") => std::thread::sleep(std::time::Duration::from_millis(50)),
            r => return r,
        }
    }
    panic!("executable stayed busy");
}

/// BA-2b2r2-06 (P2): `run_native` waited for the child without a deadline of its own, so an executable whose clock was
/// defeated (BA-2b2r2-03) or a hung `OXI_NATIVE_RUNNER` blocked the caller forever. It now kills the child 10 s after
/// the run's timeout, together with its process group (a runner's own children keep the pipes open). No w2c2 needed:
/// a stand-in executable that ignores everything.
#[test]
fn r_run_native_kills_a_child_its_own_clock_did_not_stop() {
    let dir = scratch("deadline");
    // not `exec`: the shell's own child keeps the pipes open after the shell is killed
    let exe = fake_exe(&dir, "stuck", "sleep 120\nexit 0");
    let t0 = std::time::Instant::now();
    let n = run_native_retry(&exe, &Script { timeout_ms: 100, ..Script::default() }).unwrap();
    let took = t0.elapsed();
    assert!(took < std::time::Duration::from_secs(30), "run_native waited {took:?}");
    assert_eq!(n.exit_code, None);
    assert!(n.stderr.contains("killed by the caller"), "{}", n.stderr);
    let _ = std::fs::remove_dir_all(&dir);
}

/// BA-2b2r2-05 (P2): `OXI_NATIVE_RUNNER` / `OXI_NATIVE_TIMEOUT_SCALE` were read inside `run_native`, so any embedder
/// was redirected by its environment, and a scale of 0 sent `--timeout-ms 0` (no clock for a `fuel: on` build).
/// Now they are `Script` fields, filled from the environment only by an explicit `Script::with_board_env()` (the
/// `oxi-native` command line, the differential harness); a scale outside 1..=1000 is refused.
#[test]
fn r_runner_and_timeout_scale_are_explicit_script_fields() {
    let dir = scratch("runner");
    let exe = fake_exe(&dir, "exe", "exit 0");
    let runner = fake_exe(&dir, "runner", "printf '%s\\n' \"$@\" > \"$(dirname \"$0\")/args.txt\"");
    let s = Script { runner: Some(runner), timeout_scale: 3, timeout_ms: 300, ..script(&[("f", vec![i(1)])]) };
    let n = run_native_retry(&exe, &s).unwrap();
    assert_eq!(n.exit_code, Some(0), "{}", n.stderr);
    let args: Vec<String> = std::fs::read_to_string(dir.join("args.txt")).unwrap().lines().map(str::to_string).collect();
    assert_eq!(args.first().map(PathBuf::from), Some(exe.clone()), "the runner gets the executable first: {args:?}");
    let t = args.iter().position(|a| a == "--timeout-ms").expect("--timeout-ms passed");
    assert_eq!(args[t + 1], "900", "{args:?}");
    for bad in [0, 1001] {
        let e = run_native(&exe, &Script { timeout_scale: bad, ..Script::default() }).unwrap_err();
        assert!(e.contains("timeout_scale"), "{e}");
    }
    // the default ignores the environment entirely
    let d = Script::default();
    assert!(d.runner.is_none() && d.timeout_scale == 1);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- BA-2b2r2-01 / 02: emit-c

fn generated_c(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).filter(|n| n.ends_with(".c")).collect();
    v.sort();
    v
}

/// BA-2b2r2-01 (P1, found in the merge): `emit-c` came from a branch without the fuel modes and wrote whatever `.wasm`
/// it got, so its C could neither be the verified metered module nor the stripped one. It now goes through the same
/// preparation as `build_exe`. BA-2b2r2-02 (P2): a second `emit-c` into the same directory with another `--split` left
/// the first run's split files, which the ESP-IDF build globs (`*.c`); a symlink under a generated name was followed.
#[test]
fn r_emit_c_honours_the_fuel_mode_and_leaves_no_stale_sources() {
    use std::os::unix::fs::PermissionsExt;
    let Some(tc) = toolchain() else { return };
    let wasm = compile(RUNAWAY);
    let out = scratch("emit");
    let on = BuildOptions { fuel: true, split: 1, ..BuildOptions::release() };
    oxiscript_native::tool::emit_c(&tc, &wasm, &on, &out).unwrap();
    assert!(std::fs::read_to_string(out.join("oxi_glue.c")).unwrap().contains("oxi_fuel_enabled = 1;"));
    oxiscript_wasm::meter::verify(&std::fs::read(out.join("oxi.wasm")).unwrap()).expect("fuel=on emits the verified metered module");
    let many = generated_c(&out);

    let off = BuildOptions { fuel: false, split: 0, ..BuildOptions::release() };
    oxiscript_native::tool::emit_c(&tc, &wasm, &off, &out).unwrap();
    assert!(std::fs::read_to_string(out.join("oxi_glue.c")).unwrap().contains("oxi_fuel_enabled = 0;"));
    let info = oxiscript_native::inspect::inspect(&std::fs::read(out.join("oxi.wasm")).unwrap()).unwrap();
    assert!(!info.exports_budget && !info.exports_depth && !info.exports_unlimited, "fuel=off emits the stripped module");
    let fresh = scratch("emit-fresh");
    oxiscript_native::tool::emit_c(&tc, &wasm, &off, &fresh).unwrap();
    assert_eq!(generated_c(&out), generated_c(&fresh), "stale sources of the earlier split (had {} files)", many.len());

    // a forged module is refused in both modes
    let mut forged = wasm.clone();
    let sub = forged.windows(3).position(|w| w[0] == 0x42 && w[1] > 1 && w[1] < 0x40 && w[2] == 0x7d).expect("a charge");
    forged[sub + 1] -= 1;
    assert!(oxiscript_native::tool::emit_c(&tc, &forged, &on, &fresh).is_err());
    assert!(oxiscript_native::tool::emit_c(&tc, &forged, &off, &fresh).is_err());

    // a symlink under a generated name is refused, not followed
    let target = out.join("elsewhere.txt");
    std::fs::write(&target, "keep me").unwrap();
    std::fs::remove_file(out.join("oxi.h")).unwrap();
    std::os::unix::fs::symlink(&target, out.join("oxi.h")).unwrap();
    assert!(oxiscript_native::tool::emit_c(&tc, &wasm, &off, &out).unwrap_err().contains("non-regular"));
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep me");

    // a world-writable output directory is refused
    std::fs::set_permissions(&fresh, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert!(oxiscript_native::tool::emit_c(&tc, &wasm, &off, &fresh).unwrap_err().contains("world-writable"));
    let _ = std::fs::remove_dir_all(&out);
    let _ = std::fs::remove_dir_all(&fresh);
}

// ---------------------------------------------------------------- BA-2b2r2-08: large frames under fuel: on

/// A recursive function whose frame keeps `n` i64 locals live across the recursive call.
fn big_frame_rec(n: usize) -> String {
    let mut f = String::from("(func $f (export \"f\") (param i32) (result i64)\n");
    for _ in 0..n {
        f.push_str("(local i64)");
    }
    f.push('\n');
    for k in 0..n {
        f.push_str(&format!("(local.set {} (i64.extend_i32_u (i32.add (local.get 0) (i32.const {k}))))\n", k + 1));
    }
    f.push_str("(if (i32.gt_u (local.get 0) (i32.const 0)) (then (local.set 1 (i64.add (local.get 1) (call $f (i32.sub (local.get 0) (i32.const 1)))))))\n");
    f.push_str("(local.get 1)\n");
    for k in 1..n {
        f.push_str(&format!("(local.get {}) i64.add\n", k + 1));
    }
    f.push(')');
    f
}

/// BA-2b2r2-08 (fixed by T9, `tests/t9_stack.rs`): the 3,000-local frame is refused by the loader (`OXS-E0434`) on wasmi,
/// and by `build_exe`, instead of diverging between the engines. Changed from a probe that pinned the divergence.
#[test]
fn probe_large_frames_outrun_the_depth_counter() {
    let Some(tc) = toolchain() else { return };
    let user = big_frame_rec(3000);
    let wasm = metered(&Wat { user: &user, ..Wat::default() });
    let dir = scratch("bigframe");
    let s = fueled(&[("f", vec![i(500)])], 500_000_000);
    let r = run_reference(&wasm, &s).unwrap();
    assert_eq!(r, vec!["reject OXS-E0434".to_string()]);
    let e = build_exe(&tc, &wasm, &BuildOptions { lto: false, ..opts(&dir) }).unwrap_err();
    assert!(e.contains("OXS-E0434"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- the cost of fuel: on (analysis, no timing)

/// Per defined function of the *uninstrumented* program: (program ops, has a loop, direct non-import calls,
/// indirect calls, bulk/grow ops, branch ops).
type FnShape = (usize, bool, usize, usize, usize, usize);

/// Shapes of the defined functions, their direct callee indices, and the indices that are exported or in a table.
fn shapes(wasm: &[u8]) -> (u32, Vec<FnShape>, Vec<Vec<u32>>, std::collections::HashSet<u32>) {
    use wasmparser::{Operator, Parser, Payload};
    let mut imported = 0u32;
    let mut out = Vec::new();
    let mut callees = Vec::new();
    let mut entry = std::collections::HashSet::new();
    for p in Parser::new(0).parse_all(wasm) {
        match p.unwrap() {
            Payload::ImportSection(r) => {
                for imp in r {
                    if matches!(imp.unwrap().ty, wasmparser::TypeRef::Func(_)) {
                        imported += 1;
                    }
                }
            }
            Payload::ExportSection(r) => {
                for e in r {
                    let e = e.unwrap();
                    if e.kind == wasmparser::ExternalKind::Func {
                        entry.insert(e.index);
                    }
                }
            }
            Payload::ElementSection(r) => {
                for el in r {
                    if let wasmparser::ElementItems::Functions(fs) = el.unwrap().items {
                        for f in fs {
                            entry.insert(f.unwrap());
                        }
                    }
                }
            }
            Payload::CodeSectionEntry(b) => {
                let mut rd = b.get_operators_reader().unwrap();
                let (mut ops, mut lp, mut calls, mut ind, mut bulk, mut br) = (0, false, 0, 0, 0, 0);
                let mut cs = Vec::new();
                while !rd.eof() {
                    let op = rd.read().unwrap();
                    ops += 1;
                    match op {
                        Operator::Loop { .. } => lp = true,
                        Operator::Call { function_index } if function_index >= imported => {
                            calls += 1;
                            cs.push(function_index);
                        }
                        Operator::CallIndirect { .. } => ind += 1,
                        Operator::MemoryCopy { .. } | Operator::MemoryFill { .. } | Operator::MemoryInit { .. } | Operator::MemoryGrow { .. } => bulk += 1,
                        Operator::If { .. } | Operator::Br { .. } | Operator::BrIf { .. } | Operator::BrTable { .. } | Operator::Return => br += 1,
                        _ => {}
                    }
                }
                out.push((ops, lp, calls, ind, bulk, br));
                callees.push(cs);
            }
            _ => {}
        }
    }
    (imported, out, callees, entry)
}

/// Where the cost of `fuel: on` goes (BA-2b2r2-09, analysis for the owner): static shape of the call-heavy OxiPerf
/// workloads against the loop-heavy ones, at opt 0 and 1. A "leaf" makes no call and has no loop and no bulk/grow op;
/// such a callee needs no depth bookkeeping and its cost is bounded by its size. Prints a table; asserts nothing
/// about performance.
#[test]
fn probe_where_native_metering_cost_goes() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bench/oxiperf/suites");
    eprintln!("| workload | opt | funcs | leaves | static calls | to leaves | to branch-free leaves | to leaves <= 24 ops | leaf calls into exported/table leaves |");
    eprintln!("|---|---|---|---|---|---|---|---|---|");
    for id in ["awfy_richards", "awfy_towers", "awfy_permute", "awfy_deltablue", "awfy_queens", "awfy_mandelbrot", "awfy_sieve"] {
        let Ok(src) = std::fs::read_to_string(root.join(id).join("main.oxs")) else { continue };
        for opt in [0u8, 1] {
            let wasm = oxiscript_lower::compile_source(
                &src,
                &oxiscript_native_host::provided_interfaces(),
                &oxiscript_lower::Options {
                    opt_level: opt,
                    instrument_fuel: true,
                    ..oxiscript_lower::Options::default()
                },
            )
            .unwrap_or_else(|e| panic!("{id}: {e}"));
            let plain = oxiscript_wasm::meter::strip(&wasm).unwrap();
            let (imported, sh, callees, entry) = shapes(&plain);
            let is_leaf = |k: usize| !sh[k].1 && sh[k].2 == 0 && sh[k].3 == 0 && sh[k].4 == 0;
            let leaves = (0..sh.len()).filter(|&k| is_leaf(k)).count();
            let (mut total, mut to_leaf, mut to_bf, mut to_tiny, mut to_entry) = (0, 0, 0, 0, 0);
            for cs in &callees {
                for &f in cs {
                    total += 1;
                    let k = (f - imported) as usize;
                    if is_leaf(k) {
                        to_leaf += 1;
                        if sh[k].5 == 0 {
                            to_bf += 1;
                        }
                        if sh[k].0 <= 24 {
                            to_tiny += 1;
                        }
                        if entry.contains(&f) {
                            to_entry += 1;
                        }
                    }
                }
            }
            eprintln!("| {id} | {opt} | {} | {leaves} | {total} | {to_leaf} | {to_bf} | {to_tiny} | {to_entry} |", sh.len());
        }
    }
}

// ---------------------------------------------------------------- BA-2b2r2-10: loop-free descent overrun

fn work(n: usize) -> String {
    "(local.set 0 (i32.add (local.get 0) (i32.const 1)))\n".repeat(n)
}

fn work_local1(n: usize) -> String {
    "(local.set 1 (i32.add (local.get 1) (i32.const 1)))\n".repeat(n)
}

/// BA-2b2r2-10 (P2): the call-site guard combines `(depth >= 511) | (b < 0)`, so a loop-free
/// recursive descent cannot run ~511 frames (~16.7M units) after `b` becomes negative.
/// Checks both the private-note repro and a deterministic depth-bounded trap (`div_by_zero` at
/// frame 20, which cannot be reached once `b < 0` stops the descent at frame 3), plus unlimited-mode
/// refill at a call site (`depth < 511`).
#[test]
fn probe_loop_free_descent_overrun() {
    let user = format!(
        "(func $rec (export \"rec\") (param i32) (result i32)\n{}\n(if (i32.lt_u (local.get 0) (i32.const 500000)) (then (drop (call $rec (local.get 0)))))\n(local.get 0))
         (func $bound (export \"bound\") (param i32) (result i32) (local i32)\n{}\n(if (i32.ge_u (local.get 0) (i32.const 20)) (then (drop (i32.div_s (i32.const 1) (i32.const 0)))) (else (drop (call $bound (i32.add (local.get 0) (i32.const 1))))))\n(local.get 0))
         (func $fin (export \"fin\") (param i32) (result i32) (local i32)\n{}\n(if (result i32) (i32.gt_s (local.get 0) (i32.const 0)) (then (i32.add (call $fin (i32.sub (local.get 0) (i32.const 1))) (i32.const 1))) (else (i32.const 0))))",
        work(80),
        work_local1(80),
        work_local1(80),
    );
    let wasm = metered(&Wat { user: &user, ..Wat::default() });
    let s_repro = fueled(&[("rec", vec![i(0)])], 1000);
    let s_bound = fueled(&[("bound", vec![i(0)])], 1000);
    let s_fin_unl = Script {
        calls: vec![Call { name: "fin".into(), args: vec![i(50)] }],
        fuel: Some(500),
        unlimited_fuel: true,
        report_fuel: true,
        ..Script::default()
    };

    // Always verify wasmi reference first (even when w2c2 is unavailable).
    let r_repro = run_reference(&wasm, &s_repro).unwrap();
    assert_eq!(r_repro, vec!["fuel init 0", "trap OXS-E0420 out_of_fuel", "fuel rec 1000"]);
    let r_bound = run_reference(&wasm, &s_bound).unwrap();
    assert_eq!(r_bound, vec!["fuel init 0", "trap OXS-E0420 out_of_fuel", "fuel bound 1000"], "descent reached div_by_zero at frame 20 instead of stopping at b < 0");
    let r_fin_unl = run_reference(&wasm, &s_fin_unl).unwrap();
    assert!(r_fin_unl.iter().any(|l| l == "ret fin i32:50"), "unlimited refill at call site failed: {r_fin_unl:?}");

    let Some(tc) = toolchain() else { return };
    let dir = scratch("descent");
    let exe = build_exe(&tc, &wasm, &opts(&dir)).unwrap();
    for (label, s) in [("repro", &s_repro), ("bound", &s_bound), ("unlimited", &s_fin_unl)] {
        let (r, n, code, err) = both(&exe, &wasm, s);
        assert_eq!(code, Some(0), "{label}: native exit {code:?}: {err}");
        assert_eq!(r, n, "{label}: wasmi={r:?} native={n:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- BA-2b2r2-11: fuel: on requires checks: true by default

/// BA-2b2r2-11 (P2): `fuel: on` with `checks: false` disables `W2C2_RUNTIME_CHECKS`, turning OOB
/// memory/table accesses into C UB. `build_exe` and `emit_c` refuse it unless `allow_unchecked_untrusted`
/// is explicitly set; `NativeExe` exposes `checked` / `is_checked()`.
#[test]
fn r_fuel_on_with_checks_false_is_refused_without_opt_in() {
    let dir = scratch("ba11");
    let nowhere = dir.join("missing");
    let fake_tc = Toolchain {
        w2c2: nowhere.join("w2c2"),
        include: nowhere.join("include"),
        host_lib: nowhere.join("liboxiscript_native_host.a"),
        cc: nowhere.join("cc").display().to_string(),
        w2c2_commit: "none".into(),
    };
    let wasm = metered(&Wat { user: "(func (export \"id\") (param i32) (result i32) (local.get 0))", ..Wat::default() });
    let refused = BuildOptions { fuel: true, checks: false, cache_dir: Some(dir.clone()), ..BuildOptions::default() };
    assert!(!BuildOptions::default().allow_unchecked_untrusted);
    assert!(!BuildOptions::hosting().allow_unchecked_untrusted);
    let err = build_exe(&fake_tc, &wasm, &refused).unwrap_err();
    assert!(err.contains("allow_unchecked_untrusted"), "{err}");
    let err_emit = oxiscript_native::tool::emit_c(&fake_tc, &wasm, &refused, &dir).unwrap_err();
    assert!(err_emit.contains("allow_unchecked_untrusted"), "{err_emit}");

    let Some(tc) = toolchain() else {
        let _ = std::fs::remove_dir_all(&dir);
        return;
    };
    let exe_checked = build_exe(&tc, &wasm, &BuildOptions { cache_dir: Some(dir.clone()), ..BuildOptions::hosting() }).unwrap();
    assert!(exe_checked.checked && exe_checked.is_checked() && exe_checked.fuel);
    let exe_unchecked_off = build_exe(&tc, &wasm, &BuildOptions { fuel: false, checks: false, cache_dir: Some(dir.clone()), ..BuildOptions::default() }).unwrap();
    assert!(!exe_unchecked_off.checked && !exe_unchecked_off.is_checked() && !exe_unchecked_off.fuel);
    let exe_unchecked_on = build_exe(&tc, &wasm, &BuildOptions { allow_unchecked_untrusted: true, ..refused }).unwrap();
    assert!(!exe_unchecked_on.checked && !exe_unchecked_on.is_checked() && exe_unchecked_on.fuel);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- BA-2b2r2-13: bench wall clock for fuel: off

/// BA-2b2r2-13 (P3): `bench` mode of a `fuel: off` executable gets the same 60 s default wall clock
/// as `run` when `--timeout-ms` is omitted (while `fuel: on` has no timer unless requested).
/// Compiled directly via `cc` with a mock `oxi.h` that reads `getitimer(ITIMER_REAL)` — no w2c2 needed.
#[test]
fn r_bench_fuel_off_gets_default_wall_clock() {
    use oxiscript_native::{glue, inspect};
    let dir = scratch("bench-timer");
    let host_lib = if let Ok(p) = std::env::var("OXI_NATIVE_HOST_LIB") {
        PathBuf::from(p)
    } else {
        let exe = std::env::current_exe().unwrap();
        let target_dir = exe.parent().unwrap().parent().unwrap();
        let is_release = target_dir.file_name().is_some_and(|n| n == "release");
        let cand = target_dir.join("liboxiscript_native_host.a");
        if !cand.is_file() {
            let mut cmd = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
            cmd.args(["build", "-p", "oxiscript-native-host"]);
            if is_release {
                cmd.arg("--release");
            }
            let _ = cmd.status();
        }
        cand
    };
    if !host_lib.is_file() {
        // Same rule as every native test in this file: skip loudly unless OXI_REQUIRE_W2C2 makes it a failure.
        assert!(std::env::var("OXI_REQUIRE_W2C2").is_err(), "liboxiscript_native_host.a not found at {}", host_lib.display());
        eprintln!("SKIPPED (not evidence): liboxiscript_native_host.a not found at {}", host_lib.display());
        return;
    }

    let wasm = compile("export function main(): void {}\n@host export function timer_sec(n: i32): i32 { return n; }\n@host export function spin(n: i32): i32 { while (true) {} return n; }\n");
    let info_on = inspect::inspect(&wasm).unwrap();
    let stripped = oxiscript_wasm::meter::strip(&wasm).unwrap();
    let info_off = inspect::inspect(&stripped).unwrap();

    std::fs::write(
        dir.join("w2c2_base.h"),
        "#ifndef MOCK_W2C2_BASE_H\n#define MOCK_W2C2_BASE_H\n#include <stdint.h>\n#include <stdlib.h>\ntypedef uint32_t U32;\ntypedef uint64_t U64;\ntypedef float F32;\ntypedef double F64;\ntypedef struct wasmMemory { uint8_t* data; uint64_t size; uint32_t pages; uint32_t maxPages; } wasmMemory;\ntypedef enum Trap { trapUnreachable = 0, trapDivByZero = 1, trapIntOverflow = 2, trapInvalidConversion = 3, trapAllocationFailed = 4, trapMemoryOutOfBounds = 6, trapTableOutOfBounds = 7, trapUninitializedElement = 8, trapIndirectCallTypeMismatch = 9 } Trap;\nvoid trap(Trap t) __attribute__((noreturn));\ntypedef void wasmModuleInstance;\n#endif\n",
    ).unwrap();

    let sym = |name: &str| format!("m3_oxiExport{}", glue::mangle(name));
    std::fs::write(
        dir.join("oxi.h"),
        format!(
            "#ifndef MOCK_OXI_H\n#define MOCK_OXI_H\n#include <sys/time.h>\n#include \"w2c2_base.h\"\n\
             typedef struct m3_oxiInstance {{ wasmMemory* m0; U32 tk; int64_t b; int32_t d; int32_t u; U32 sp; U32 sc; }} m3_oxiInstance;\n\
             static inline void m3_oxiInstantiate(m3_oxiInstance* i, void* env) {{ (void)env; i->m0 = (wasmMemory*)calloc(1, sizeof(wasmMemory)); i->m0->pages = 1; i->m0->maxPages = 256; i->m0->size = 65536u; i->m0->data = (uint8_t*)calloc(1, 65536u); i->sp = 1024; i->sc = 4096; }}\n\
             static inline void m3_oxiFreeInstance(m3_oxiInstance* i) {{ if (i->m0) {{ free(i->m0->data); free(i->m0); }} }}\n\
             static inline U32* {}(m3_oxiInstance* i) {{ return &i->tk; }}\n\
             static inline int64_t* {}(m3_oxiInstance* i) {{ return &i->b; }}\n\
             static inline int32_t* {}(m3_oxiInstance* i) {{ return &i->d; }}\n\
             static inline int32_t* {}(m3_oxiInstance* i) {{ return &i->u; }}\n\
             static inline const U32* {}(m3_oxiInstance* i) {{ return &i->sp; }}\n\
             static inline const U32* {}(m3_oxiInstance* i) {{ return &i->sc; }}\n\
             static inline U64 {}(m3_oxiInstance* i, U64 now) {{ (void)i; (void)now; return (U64)(int64_t)-1; }}\n\
             static inline void {}(m3_oxiInstance* i, U32 ptr) {{ (void)i; (void)ptr; }}\n\
             static inline void {}(m3_oxiInstance* i) {{ (void)i; }}\n\
             static inline void {}(m3_oxiInstance* i) {{ (void)i; }}\n\
             static inline U32 {}(m3_oxiInstance* i) {{ (void)i; return 0; }}\n\
             static inline U32 {}(m3_oxiInstance* i) {{ (void)i; return 0; }}\n\
             static inline U32 {}(m3_oxiInstance* i, U32 u) {{ (void)i; (void)u; return 0; }}\n\
             static inline U32 {}(m3_oxiInstance* i, U32 k) {{ (void)i; (void)k; return 0; }}\n\
             static inline U32 {}(m3_oxiInstance* i, U32 n) {{ (void)i; (void)n; struct itimerval it; if (getitimer(ITIMER_REAL, &it) != 0) return 9999; return (U32)it.it_value.tv_sec; }}\n\
             static inline U32 {}(m3_oxiInstance* i, U32 n) {{ volatile U32 k = n; (void)i; while (1) {{ k = k + 1u; }} return k; }}\n\
             #endif\n",
            sym("oxi_trap_kind"),
            sym("oxi_budget"),
            sym("oxi_depth"),
            sym("oxi_unlimited"),
            sym("oxi_scratch_ptr"),
            sym("oxi_scratch_cap"),
            sym("oxi_tick"),
            sym("oxi_release"),
            sym("oxi_init"),
            sym("oxi_deinit"),
            sym("oxi_collect_cycles"),
            sym("oxi_live_objects"),
            sym("oxi_collect_step"),
            sym("oxi_collect_stat"),
            sym("timer_sec"),
            sym("spin"),
        ),
    ).unwrap();

    let host_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("host");
    std::fs::write(dir.join("oxihost.h"), std::fs::read_to_string(host_dir.join("oxihost.h")).unwrap()).unwrap();
    std::fs::write(dir.join("oxihost.c"), std::fs::read_to_string(host_dir.join("oxihost.c")).unwrap()).unwrap();
    let cc = std::env::var("OXI_CC").or_else(|_| std::env::var("CC")).unwrap_or_else(|_| "cc".into());

    let build_mock = |fuel: bool, info: &inspect::ModuleInfo, name: &str| -> PathBuf {
        std::fs::write(dir.join("oxi_glue.c"), glue::generate(info, fuel)).unwrap();
        let out = dir.join(name);
        let st = Command::new(&cc)
            .current_dir(&dir)
            .args(["-O2", "-Wall", "-Wextra", "-Wno-unused-function", "-Wno-unused-variable", "-Werror", "-I."])
            .arg("oxihost.c")
            .arg("oxi_glue.c")
            .arg(&host_lib)
            .args(["-lpthread", "-ldl", "-lm", "-o"])
            .arg(&out)
            .status()
            .unwrap();
        assert!(st.success(), "cc failed for {name}");
        out
    };

    let exe_off = build_mock(false, &info_off, "bench_off");
    let exe_on = build_mock(true, &info_on, "bench_on");

    // 1. fuel: off bench without --timeout-ms arms 60 s ITIMER_REAL.
    let o_def = Command::new(&exe_off).args(["bench", "timer_sec", "0", "0", "1", "0"]).output().unwrap();
    assert!(o_def.status.success(), "{}", String::from_utf8_lossy(&o_def.stderr));
    let j_def = String::from_utf8_lossy(&o_def.stdout);
    let sec_def: u32 = j_def.split("\"checksum\":").nth(1).unwrap().split(',').next().unwrap().parse().unwrap();
    assert!((50..=60).contains(&sec_def), "fuel=off bench without --timeout-ms did not set 60 s timer: {j_def}");

    // 2. Explicit --timeout-ms overrides the 60 s default.
    let o_exp = Command::new(&exe_off).args(["bench", "--timeout-ms", "5000", "timer_sec", "0", "0", "1", "0"]).output().unwrap();
    assert!(o_exp.status.success(), "{}", String::from_utf8_lossy(&o_exp.stderr));
    let j_exp = String::from_utf8_lossy(&o_exp.stdout);
    let sec_exp: u32 = j_exp.split("\"checksum\":").nth(1).unwrap().split(',').next().unwrap().parse().unwrap();
    assert!((3..=5).contains(&sec_exp), "fuel=off bench with --timeout-ms 5000 got {sec_exp}: {j_exp}");

    // 3. Spin under --timeout-ms 250 terminates with exit 124.
    let o_spin = Command::new(&exe_off).args(["bench", "--timeout-ms", "250", "spin", "0", "0", "1", "0"]).output().unwrap();
    assert_eq!(o_spin.status.code(), Some(124), "stderr={}", String::from_utf8_lossy(&o_spin.stderr));

    // 4. fuel: on bench without --timeout-ms does not arm ITIMER_REAL.
    let o_on = Command::new(&exe_on).args(["bench", "timer_sec", "0", "0", "1", "0"]).output().unwrap();
    assert!(o_on.status.success(), "{}", String::from_utf8_lossy(&o_on.stderr));
    let j_on = String::from_utf8_lossy(&o_on.stdout);
    assert!(j_on.contains("\"checksum\":0,"), "fuel=on bench without --timeout-ms should have no timer: {j_on}");

    let _ = std::fs::remove_dir_all(&dir);
}
