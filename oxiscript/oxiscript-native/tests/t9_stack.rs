#![allow(clippy::too_many_lines, clippy::cast_possible_truncation, clippy::needless_raw_string_hashes, clippy::doc_markdown, clippy::case_sensitive_file_extension_comparisons, clippy::format_push_string, clippy::format_collect, clippy::single_char_add_str, clippy::cast_possible_wrap)]
//! Stage 8.2b, task T9: the 512-frame depth bound is a byte bound (BA-2b2r2-08), and Ctrl-C reaches the native child.
//!
//! * Every function frame (`params + results + locals + deepest operand stack`) is at most `MAX_FRAME_VALUES`
//!   (`OXS-E0434` above it, on wasmi's loader and on `build_exe`), wasmi's value stack and the native guest thread's C
//!   stack are sized for `MAX_RECURSION_DEPTH` frames of that size, so a program either traps `OXS-E0421` identically on
//!   both engines (a transcript line, the same fuel) or succeeds identically; it never overflows a C stack.
//! * `forward_signal` / `oxi-native`: SIGINT and SIGTERM reach the child's process group.
//!
//! Needs the w2c2 toolchain (`OXI_W2C2_SRC`, `OXI_REQUIRE_W2C2=1` makes a missing one a failure). Report:
//! `docs/stages/8.2b/stack-t9.md`.

use oxiscript_native::{build_exe, run_native, run_reference, Arg, BuildOptions, Call, NativeExe, Script, Toolchain};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

// ---------------------------------------------------------------- harness (as in bad_actor_8_2b_r2.rs)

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


/// A function whose operand stack, not its locals, is deep: `n` constants pushed, then added up.
fn deep_operand_stack(n: usize) -> String {
    let mut f = String::from("(func $f (export \"f\") (param i32) (result i32)\n");
    for _ in 0..n {
        f.push_str("(i32.const 1)\n");
    }
    for _ in 1..n {
        f.push_str("i32.add\n");
    }
    f.push_str(")");
    f
}

fn frame_of(user: &str) -> u32 {
    oxiscript_runtime::frame::max_frame_values(&metered(&Wat { user, ..Wat::default() })).unwrap()
}

fn build(tc: &Toolchain, wasm: &[u8], opt: &str, dir: &Path) -> NativeExe {
    build_exe(tc, wasm, &BuildOptions { lto: false, opt: opt.into(), ..opts(dir) }).unwrap_or_else(|e| panic!("native build failed: {e}"))
}

const CAP: u32 = oxiscript_abi::exports::MAX_FRAME_VALUES;

/// The `n` of `big_frame_rec` whose metered frame is exactly `want` values (the estimate is `n + const`).
fn n_for_frame(want: u32) -> usize {
    let base = frame_of(&big_frame_rec(10));
    (10 + want - base) as usize
}

// ---------------------------------------------------------------- the frame metric and the loader (no toolchain)

#[test]
fn the_frame_counts_params_results_locals_and_the_deepest_operand_stack() {
    let plain = |user: &str| oxiscript_runtime::frame::frame_values(&module(&Wat { user, ..Wat::default() })).unwrap();
    // (param i32) (result i64) + 7 i64 locals + a 3-deep operand stack
    let f = plain(&big_frame_rec(7));
    let user_fn = f.iter().copied().max().unwrap();
    assert_eq!(user_fn, 1 + 1 + 7 + 3, "{f:?}");
    // the operand stack counts: 300 live constants
    assert_eq!(*plain(&deep_operand_stack(300)).iter().max().unwrap(), 1 + 1 + 300, "(param) (result) + 300 operands");
    // the meter adds locals: a metered frame is larger than the plain one
    assert!(frame_of(&big_frame_rec(7)) > user_fn);
}

#[test]
fn the_loader_refuses_a_frame_above_the_cap_and_admits_the_cap_itself() {
    use oxiscript_runtime::{Error, Grants, Host, HostOptions, Limits};
    let load = |wasm: &[u8]| {
        let host = Host::with_options(Limits::default(), HostOptions::default());
        let caps = oxiscript_native_host::Caps::new();
        host.register(caps.log.clone()).unwrap();
        host.register(caps.state.clone()).unwrap();
        host.instantiate(wasm, Grants::all()).map(|_| ())
    };
    // locals
    let at_cap = metered(&Wat { user: &big_frame_rec(n_for_frame(CAP)), ..Wat::default() });
    assert_eq!(oxiscript_runtime::frame::max_frame_values(&at_cap).unwrap(), CAP);
    assert!(load(&at_cap).is_ok());
    let above = metered(&Wat { user: &big_frame_rec(n_for_frame(CAP + 1)), ..Wat::default() });
    match load(&above) {
        Err(Error::Rejected(r)) => {
            assert_eq!(r.code, "OXS-E0434");
            assert!(r.message.contains(&format!("{}", CAP + 1)), "{}", r.message);
        }
        other => panic!("expected OXS-E0434, got {other:?}"),
    }
    // operand stack
    let deep = metered(&Wat { user: &deep_operand_stack(CAP as usize), ..Wat::default() });
    assert!(matches!(load(&deep), Err(Error::Rejected(r)) if r.code == "OXS-E0434"));
}

// ---------------------------------------------------------------- BA-2b2r2-08 on both engines

/// The BA-2b2r2-08 probe, turned into a parity test: a frame at the cap, recursion on both sides of the 512-frame
/// bound, at `-O0` (the biggest C frames) and `-O1`.
#[test]
fn large_frames_trap_or_succeed_identically_on_wasmi_and_native() {
    let Some(tc) = toolchain() else { return };
    let user = big_frame_rec(n_for_frame(CAP));
    let wasm = metered(&Wat { user: &user, ..Wat::default() });
    assert_eq!(oxiscript_runtime::frame::max_frame_values(&wasm).unwrap(), CAP);
    for opt in ["0", "1"] {
        let dir = scratch(&format!("big{opt}"));
        let exe = build(&tc, &wasm, opt, &dir);
        for (depth, traps) in [(0, false), (100, false), (500, false), (511, false), (512, true), (3000, true)] {
            let s = fueled(&[("f", vec![i(depth)])], 500_000_000);
            let (r, n, code, err) = both(&exe, &wasm, &s);
            assert_eq!(code, Some(0), "-O{opt} depth {depth}: native exit {code:?} {err}");
            assert_eq!(r, n, "-O{opt} depth {depth}: wasmi {r:?} / native {n:?}");
            let trapped = r.iter().any(|l| l == "trap OXS-E0421 stack_overflow");
            assert_eq!(trapped, traps, "-O{opt} depth {depth}: {r:?}");
            assert!(r.iter().any(|l| l.starts_with("fuel f ")), "{r:?}");
            assert_eq!(r.iter().any(|l| l.starts_with("ret f ")), !traps, "{r:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A module with a frame above the cap is refused with the same code by wasmi's loader and by `build_exe`, never
/// compiled into an executable that could overflow its C stack.
#[test]
fn a_frame_above_the_cap_is_refused_on_both_paths() {
    let Some(tc) = toolchain() else { return };
    let wasm = metered(&Wat { user: &big_frame_rec(3000), ..Wat::default() });
    let r = run_reference(&wasm, &fueled(&[("f", vec![i(500)])], 500_000_000)).unwrap();
    assert_eq!(r, vec!["reject OXS-E0434".to_string()], "wasmi");
    let dir = scratch("refuse");
    let e = build_exe(&tc, &wasm, &opts(&dir)).unwrap_err();
    assert!(e.contains("OXS-E0434"), "{e}");
    // fuel off strips the meter first; the refusal does not depend on the mode
    let e = build_exe(&tc, &wasm, &BuildOptions { fuel: false, ..opts(&dir) }).unwrap_err();
    assert!(e.contains("OXS-E0434"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Many mid-sized frames: the sum of the frames of a deep chain (not one big frame) stays inside both stacks.
#[test]
fn many_frames_of_the_cap_size_through_a_call_chain_agree() {
    let Some(tc) = toolchain() else { return };
    let user = big_frame_rec(n_for_frame(CAP / 2));
    let wasm = metered(&Wat { user: &user, ..Wat::default() });
    let dir = scratch("half");
    let exe = build(&tc, &wasm, "0", &dir);
    for depth in [511, 512] {
        let s = fueled(&[("f", vec![i(depth)])], 500_000_000);
        let (r, n, code, err) = both(&exe, &wasm, &s);
        assert_eq!((code, &r), (Some(0), &n), "depth {depth}: {err}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- Ctrl-C / SIGTERM reach the child

extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

/// The direct children of `pid` (Linux `/proc`) that are the native executable running the script (not the C compiler).
fn children(pid: u32, cache: &Path) -> Vec<u32> {
    let all: Vec<u32> = std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children")).unwrap_or_default().split_whitespace().filter_map(|s| s.parse().ok()).collect();
    all.into_iter().filter(|c| std::fs::read(format!("/proc/{c}/cmdline")).is_ok_and(|b| b.split(|x| *x == 0).next().is_some_and(|a0| a0.starts_with(cache.as_os_str().as_encoded_bytes())) && b.split(|x| *x == 0).any(|a| a == b"--call"))).collect()
}

/// Run the real `oxi-native` command line on a program that spins forever with the default 60 s wall clock, send it
/// `sig` once the child is running, and check that the child ends at once, that nothing of its group stays alive and that
/// the shell status is `128 + sig`.
fn signal_reaches_the_child(sig: i32) {
    use std::os::unix::process::ExitStatusExt;
    let Some(_tc) = toolchain() else { return };
    let dir = scratch(&format!("sig{sig}"));
    let src = dir.join("spin.oxs");
    std::fs::write(&src, "import { Log } from \"host:log\";\n\nexport function main(log: Log): void {\n  log.write(2, \"up\");\n}\n\n@host export function spin(): void {\n  let i: i32 = 0;\n  while (true) {\n    i = i +% 1;\n  }\n}\n").unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_oxi-native"));
    cmd.args(["run", src.to_str().unwrap(), "--call", "spin", "--no-deinit"]).env("TMPDIR", &dir).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    let pid = child.id();
    // wait for the native executable to be running: the build takes a while, then `run_native` spawns it
    let t0 = std::time::Instant::now();
    let grandchild = loop {
        if let Some(c) = children(pid, &dir).first() {
            break *c;
        }
        assert!(child.try_wait().unwrap().is_none(), "oxi-native ended before it started the executable");
        assert!(t0.elapsed().as_secs() < 300, "no child after 300 s");
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    // the guest has entered its loop once it has used 50 ms of CPU (field 14 of /proc/PID/stat is utime in 10 ms ticks)
    let t2 = std::time::Instant::now();
    loop {
        let st = std::fs::read_to_string(format!("/proc/{grandchild}/stat")).unwrap_or_default();
        let ticks = st.rsplit(')').next().and_then(|r| r.split_whitespace().nth(11)).and_then(|v| v.parse::<u64>().ok());
        assert!(ticks.is_some(), "the native child {grandchild} is gone before the signal (oxi-native: {:?})", child.try_wait());
        if ticks.unwrap_or(0) >= 5 {
            break;
        }
        assert!(t2.elapsed().as_secs() < 300, "the guest never ran: {st}");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let t1 = std::time::Instant::now();
    // SAFETY: plain syscall wrapper, `pid` is our own child.
    assert_eq!(unsafe { kill(pid as i32, sig) }, 0);
    let status = loop {
        if let Some(st) = child.try_wait().unwrap() {
            break st;
        }
        assert!(t1.elapsed().as_secs() < 15, "oxi-native still running 15 s after signal {sig} (the child's own clock is 60 s)");
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    // the transcript up to the signal is reported as usual
    let mut out = String::new();
    std::io::Read::read_to_string(child.stdout.as_mut().unwrap(), &mut out).unwrap();
    assert!(out.lines().any(|l| l.ends_with("up")), "the log line printed before the signal is lost: {out:?}");
    assert_eq!(status.code(), Some(128 + sig), "status {status:?} ({:?})", status.signal());
    // the child's process group is gone: it was its own group leader
    // SAFETY: signal 0 only tests for existence.
    assert_ne!(unsafe { kill(-(grandchild as i32), 0) }, 0, "the child's process group is still alive");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sigint_reaches_the_native_child() {
    signal_reaches_the_child(2);
}

#[test]
fn sigterm_reaches_the_native_child() {
    signal_reaches_the_child(15);
}
