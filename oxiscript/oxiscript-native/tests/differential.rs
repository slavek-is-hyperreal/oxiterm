#![allow(clippy::needless_raw_string_hashes, clippy::format_push_string, clippy::format_collect, clippy::match_same_arms, clippy::implicit_clone, clippy::map_unwrap_or, clippy::case_sensitive_file_extension_comparisons, clippy::redundant_closure_for_method_calls, clippy::used_underscore_binding, clippy::doc_markdown, clippy::needless_pass_by_value, clippy::too_many_lines, clippy::cast_possible_truncation, clippy::cast_possible_wrap, clippy::cast_precision_loss, clippy::cast_sign_loss, clippy::similar_names)]
//! Differential test (D-7): the same compiled module runs under wasmi (the real `oxiscript-runtime`)
//! and as a w2c2 native executable; the transcripts (log lines, exported results, trap code and
//! guest kind, leak count after deinit) must be identical, line for line.
//!
//! Needs the w2c2 toolchain (`scripts/w2c2/fetch.sh`, `OXI_W2C2_SRC`). Without it the tests SKIP
//! loudly; a skip is not gate evidence. `OXI_REQUIRE_W2C2=1` turns a missing toolchain into a failure.

use oxiscript_native::{build_exe, compare, run_reference, Arg, BuildOptions, Call, NativeExe, Script, Toolchain};
use std::sync::Mutex;

/// The board simulators run this suite through `OXI_NATIVE_RUNNER` / `OXI_NATIVE_TIMEOUT_SCALE` (scripts/boards/run-armv6.sh):
/// the harness opts in explicitly, the library never reads them.
fn run_native(exe: &std::path::Path, s: &Script) -> Result<oxiscript_native::NativeRun, String> {
    oxiscript_native::run_native(exe, &s.clone().with_board_env()?)
}

static BUILD_LOCK: Mutex<()> = Mutex::new(());

fn toolchain() -> Option<Toolchain> {
    if std::env::var("OXI_NATIVE_HOST_LIB").is_err() {
        // the staticlib is only uplifted when asked for by name
        let _ = std::process::Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into())).args(["build", "-p", "oxiscript-native-host"]).status();
    }
    match Toolchain::discover() {
        Ok(t) => Some(t),
        Err(e) => {
            assert!(std::env::var("OXI_REQUIRE_W2C2").is_err(), "OXI_REQUIRE_W2C2 is set but the toolchain is missing: {e}");
            eprintln!("SKIPPED (not gate evidence): w2c2 toolchain unavailable: {e}");
            None
        }
    }
}

fn interfaces() -> Vec<oxiscript_abi::idl::Interface> {
    oxiscript_native_host::provided_interfaces()
}

fn compile(src: &str) -> Result<Vec<u8>, String> {
    oxiscript_lower::compile_source(
        src,
        &interfaces(),
        &oxiscript_lower::Options {
            instrument_fuel: true,
            ..oxiscript_lower::Options::default()
        },
    )
    .map_err(|e| e.to_string())
}

fn build(tc: &Toolchain, wasm: &[u8]) -> Result<NativeExe, String> {
    let _g = BUILD_LOCK.lock().unwrap();
    build_exe(tc, wasm, &BuildOptions { fuel: true, ..BuildOptions::default() })
}

#[test]
fn release_flags_and_legacy_flags_produce_identical_transcripts() {
    let Some(tc) = toolchain() else { return };
    let wasm = compile(OBJECTS).unwrap();
    let legacy = {
        let _g = BUILD_LOCK.lock().unwrap();
        build_exe(&tc, &wasm, &BuildOptions::legacy_o2()).unwrap()
    };
    let release_lto = {
        let _g = BUILD_LOCK.lock().unwrap();
        build_exe(&tc, &wasm, &BuildOptions::release()).unwrap()
    };
    let single_file = {
        let _g = BUILD_LOCK.lock().unwrap();
        build_exe(&tc, &wasm, &BuildOptions { lto: false, split: 0, ..BuildOptions::release() }).unwrap()
    };
    let scripts = vec![script(&[("cycle", vec![i(100)]), ("shapes", vec![i(2)]), ("shapes", vec![i(0)]), ("fibo", vec![i(20)]), ("words", vec![i(50)]), ("closure", vec![i(3)])])];
    for (label, exe) in [("legacy -O2", &legacy), ("release -O3 -flto", &release_lto), ("single-file -O3 -f 0", &single_file)] {
        diff(exe, &wasm, &scripts).unwrap_or_else(|e| panic!("{label}: {e}"));
    }
    let float_wasm = compile(IEEE_STEPS).unwrap();
    let float_exe = {
        let _g = BUILD_LOCK.lock().unwrap();
        build_exe(&tc, &float_wasm, &BuildOptions::release()).unwrap()
    };
    let float_scripts = vec![
        script(&[("mulDiv", vec![Arg::f64(1e308), Arg::f64(10.0)])]),
        script(&[("mulMul", vec![Arg::f64(1e-200), Arg::f64(1e-200), Arg::f64(1e200)])]),
        script(&[("sumDiff", vec![Arg::f64(1e16), Arg::f64(1.0)]), ("sumDiff", vec![Arg::f64(0.1), Arg::f64(1e-20)])]),
    ];
    diff(&float_exe, &float_wasm, &float_scripts).unwrap_or_else(|e| panic!("float -O3 -flto: {e}"));
}

/// Run `scripts` on both sides; `Err` describes the first difference.
fn diff(exe: &NativeExe, wasm: &[u8], scripts: &[Script]) -> Result<usize, String> {
    let mut traps = 0;
    for (k, s) in scripts.iter().enumerate() {
        let r = run_reference(wasm, s).map_err(|e| format!("reference: {e}"))?;
        let n = run_native(&exe.path, s)?;
        if n.exit_code != Some(0) {
            return Err(format!("script {k}: native exit {:?}: {} (checked={}, wasmi: {r:?}, native: {:?})", n.exit_code, n.stderr.trim(), exe.checked, n.lines));
        }
        compare(&r, &n.lines).map_err(|e| format!("script {k}: {e}\n  wasmi:  {r:?}\n  native: {:?}", n.lines))?;
        traps += r.iter().filter(|l| l.starts_with("trap ")).count();
    }
    Ok(traps)
}

fn script(calls: &[(&str, Vec<Arg>)]) -> Script {
    Script { calls: calls.iter().map(|(n, a)| Call { name: (*n).to_string(), args: a.clone() }).collect(), ..Script::default() }
}

fn one(src: &str, scripts: &[Script]) -> usize {
    let Some(tc) = toolchain() else { return 0 };
    let wasm = compile(src).unwrap_or_else(|e| panic!("compile failed: {e}\n{src}"));
    let exe = build(&tc, &wasm).unwrap_or_else(|e| panic!("native build failed: {e}"));
    diff(&exe, &wasm, scripts).unwrap_or_else(|e| panic!("DIFFERENT: {e}\n--- source ---\n{src}"))
}

fn i(v: i32) -> Arg {
    Arg::i32(v)
}

// ---------------------------------------------------------------- hand-written cases

const ARITH: &str = r#"
@host export function add(a: i32, b: i32): i32 { return a + b; }
@host export function div(a: i32, b: i32): i32 { return a / b; }
@host export function rem(a: i32, b: i32): i32 { return a % b; }
@host export function at(i: i32): i32 { const a: i32[] = [10, 20, 30]; return a[i]; }
@host export function wrap(a: i32, b: i32): i32 { return a +% b; }
@host export function sat(a: i32, b: i32): i32 { return a +| b; }
@host export function mul64(a: i64, b: i64): i64 { return a * b; }
@host export function fl(x: f64): f64 { return x * x + 1.0; }
@host export function f32op(x: f32): f32 { return x * 0.1f32 + 1.5f32; }
@host export function conv(x: f64): i32 { return x as i32; }
@host export function shl(a: i32, n: i32): i32 { return a << n; }
export function main(): void {}
"#;

#[test]
fn arithmetic_and_traps() {
    let cases: Vec<Vec<(&str, Vec<Arg>)>> = vec![
        vec![("add", vec![i(2), i(3)]), ("div", vec![i(7), i(2)]), ("rem", vec![i(-7), i(3)]), ("at", vec![i(1)]), ("wrap", vec![i(i32::MAX), i(1)]), ("sat", vec![i(i32::MAX), i(1)])],
        vec![("add", vec![i(i32::MAX), i(1)])],
        vec![("div", vec![i(1), i(0)])],
        vec![("div", vec![i(i32::MIN), i(-1)])],
        vec![("rem", vec![i(1), i(0)])],
        vec![("at", vec![i(3)])],
        vec![("at", vec![i(-1)])],
        vec![("mul64", vec![Arg::i64(3_037_000_500), Arg::i64(3_037_000_500)])],
        vec![("mul64", vec![Arg::i64(-4), Arg::i64(5)]), ("fl", vec![Arg::f64(1.5)]), ("fl", vec![Arg::f64(f64::NAN)]), ("fl", vec![Arg::f64(f64::INFINITY)]), ("f32op", vec![Arg::f32(3.25)])],
        vec![("conv", vec![Arg::f64(1e30)])],
        vec![("conv", vec![Arg::f64(-2.9)]), ("conv", vec![Arg::f64(f64::NAN)])],
        vec![("shl", vec![i(1), i(31)]), ("shl", vec![i(1), i(32)])],
        vec![("shl", vec![i(1), i(-1)])],
    ];
    let scripts: Vec<Script> = cases.iter().map(|c| script(c)).collect();
    let traps = one(ARITH, &scripts);
    eprintln!("arithmetic_and_traps: {} scripts, {traps} traps compared", scripts.len());
}

/// x87 excess precision (32-bit x86 gcc without SSE flags): the intermediate of `a * b / b` or `a * b * c` lives in an 80-bit
/// register with a 15-bit exponent, so 1e308 * 10 / 10 stays 1e308 instead of overflowing to infinity and 1e-200 * 1e-200 * 1e200
/// stays 1e-200 instead of underflowing to 0. WebAssembly (wasmi) is IEEE double at every step. Found on the Eee PC
/// (2026-12-05): AWFY Mandelbrot gave 255 natively and 191 under wasmi. Run on a 32-bit x86 machine to cover the regression;
/// on 64-bit hosts it passes trivially.
const IEEE_STEPS: &str = r#"
@host export function mulDiv(a: f64, b: f64): f64 { return a * b / b; }
@host export function mulMul(a: f64, b: f64, c: f64): f64 { return a * b * c; }
@host export function sumDiff(a: f64, b: f64): f64 { return (a + b) - a; }
export function main(): void {}
"#;

#[test]
fn float_steps_are_ieee_double_not_x87() {
    let scripts = vec![
        script(&[("mulDiv", vec![Arg::f64(1e308), Arg::f64(10.0)])]),
        script(&[("mulMul", vec![Arg::f64(1e-200), Arg::f64(1e-200), Arg::f64(1e200)])]),
        script(&[("sumDiff", vec![Arg::f64(1e16), Arg::f64(1.0)]), ("sumDiff", vec![Arg::f64(0.1), Arg::f64(1e-20)])]),
    ];
    one(IEEE_STEPS, &scripts);
}

const FLOAT_TEXT: &str = r#"
import { Log } from "host:log";
export function main(log: Log): void {
  const z: f64 = 0.0;
  const a: f64 = 0.1;
  const b: f64 = 1e21;
  const c: f64 = 5e-324;
  const d: f64 = 1.7976931348623157e308;
  const e: f32 = 0.1f32;
  log.write(2, `${a} ${b} ${c} ${d} ${e} ${-z} ${z / z} ${1.0 / z} ${-1.0 / z} ${3.0} ${1e-7}`);
  log.write(2, (123456.789).toString());
}
"#;

#[test]
fn float_to_text_is_identical_natively() {
    // the reference side needs no toolchain: pin the text so a native run is compared with something meaningful
    let wasm = compile(FLOAT_TEXT).unwrap();
    let r = run_reference(&wasm, &script(&[])).unwrap();
    assert!(r.iter().any(|l| l.contains("0.1 1e21 5e-324 1.7976931348623157e308 0.1 -0 NaN Infinity -Infinity 3 1e-7")), "{r:?}");
    assert!(r.iter().any(|l| l.contains("123456.789")), "{r:?}");
    one(FLOAT_TEXT, &[script(&[])]);
}

const LOGS: &str = r#"
import { Log } from "host:log";
@host export function many(n: i32): i32 {
  return n;
}
export function main(log: Log): void {
  log.write(0, "trace");
  log.write(2, "esc \u{1b}[31mred\u{1b}[0m and nul \u{0} and bell \u{7} del \u{7f}");
  log.write(3, "bidi \u{202e}evil\u{2066} zwj a\u{200d}b zwnj c\u{200c}d ls \u{2028} bom \u{feff} c1 \u{9b}");
  log.write(4, "newline\nsecond\r\tTab");
  log.write(2, "héllo wörld zażółć gęślą jaźń 😀 日本語");
  let long = "";
  for (let i = 0; i < 300; i++) { long += "0123456789"; }
  log.write(2, long);
  let esc = "";
  for (let i = 0; i < 400; i++) { esc += "\u{1b}"; }
  log.write(2, esc);
  for (let i = 0; i < 80; i++) { log.write(2, `line ${i}`); }
}
"#;

#[test]
fn log_sanitising_limits_and_budget() {
    let traps = one(LOGS, &[script(&[]), script(&[("many", vec![i(1)])])]);
    eprintln!("log_sanitising_limits_and_budget: {traps} traps");
    // the comparison above is only meaningful if the interesting things happened
    let wasm = compile(LOGS).unwrap();
    let r = run_reference(&wasm, &script(&[])).unwrap();
    let logs: Vec<&String> = r.iter().filter(|l| l.starts_with("log ")).collect();
    assert_eq!(logs.len(), 64, "the per-turn line budget of host:log drops the rest");
    assert!(logs[1].contains("\\x1b[31mred") && logs[1].contains("\\x00"), "{}", logs[1]);
    assert!(logs[2].contains("\\u{202e}") && logs[2].contains("\u{200d}"), "{}", logs[2]);
    assert!(logs.iter().any(|l| l.len() > 1000 && l.len() < 1040), "a long line is cut at 1024 bytes");
}

const STATE: &str = r#"
import { Log } from "host:log";
import { State } from "host:state";
function put(st: State, key: string, v: i64): Result<i64, i32> {
  const slot = st.open(key)?;
  st.set_i64(slot, v)?;
  return st.get_i64(slot);
}
export function main(log: Log, st: State): void {
  const r = put(st, "answer", 21i64);
  switch (r.kind) {
    case "ok": log.write(2, `ok ${r.value}`);
    case "err": log.write(2, `err ${r.error}`);
  }
  const a = st.open("f");
  if (a.kind === "ok") {
    const s = a.value;
    const w = st.set_f64(s, 2.5);
    log.write(2, `set ${w.kind}`);
    const g = st.get_f64(s);
    log.write(2, g.kind === "ok" ? `f ${(g.value * 2.0) as i32}` : "nof");
    const t = st.get_i64(s);
    log.write(2, t.kind === "ok" ? "i?" : `mismatch ${t.error}`);
    const m = st.read_str(s);
    log.write(2, m.kind === "ok" ? "s?" : `mismatch ${m.error}`);
  }
  const missing = st.open("never");
  if (missing.kind === "ok") {
    const x = st.get_i64(missing.value);
    log.write(2, x.kind === "ok" ? "set?" : `unset ${x.error}`);
  }
  let long = "";
  for (let i = 0; i < 25; i++) { long += "héllo,w"; }
  const sl = st.open("text");
  if (sl.kind === "ok") {
    const wr = st.write_str(sl.value, long);
    log.write(2, `write ${wr.kind}`);
    const rd = st.read_str(sl.value);
    if (rd.kind === "ok") {
      log.write(2, `${rd.value.byteLength} ${rd.value === long}`);
    } else {
      log.write(2, `rd err ${rd.error}`);
    }
  }
  let big = "";
  for (let i = 0; i < 17000; i++) { big += "x"; }
  const bs = st.open("big");
  if (bs.kind === "ok") {
    const wr = st.write_str(bs.value, big);
    log.write(2, wr.kind === "ok" ? "big ok" : `big ${wr.error}`);
  }
  let longKey = "";
  for (let i = 0; i < 300; i++) { longKey += "k"; }
  const lk = st.open(longKey);
  log.write(2, lk.kind === "ok" ? "lk ok" : `lk ${lk.error}`);
  const ek = st.open("");
  log.write(2, ek.kind === "ok" ? "ek ok" : `ek ${ek.error}`);
  let opened = 0;
  let full = 0;
  for (let i = 0; i < 300; i++) {
    const k = st.open(`key${i}`);
    if (k.kind === "ok") { opened += 1; const w = st.set_i64(k.value, i as i64); if (w.kind === "err") { full += 1; } }
  }
  log.write(2, `opened ${opened} full ${full}`);
}
"#;

#[test]
fn state_capability_results_quotas_and_out_buffers() {
    let traps = one(STATE, &[script(&[])]);
    eprintln!("state_capability_results_quotas_and_out_buffers: {traps} traps");
}

const MEM: &str = r#"
@host export function grow(n: i32): i32 {
  const keep: i32[][] = [];
  for (let i = 0; i < n; i++) {
    const a: i32[] = [];
    for (let j = 0; j < 4000; j++) { a.push(j); }
    keep.push(a);
  }
  return keep.length;
}
@host export function churn(n: i32): i32 {
  let total = 0;
  for (let i = 0; i < n; i++) {
    const a: i32[] = [];
    for (let j = 0; j < 1000; j++) { a.push(j); }
    total += a.length;
  }
  return total;
}
export function main(): void {}
"#;

#[test]
fn memory_limit_and_out_of_memory() {
    let Some(tc) = toolchain() else { return };
    let wasm = compile(MEM).unwrap();
    let exe = build(&tc, &wasm).unwrap();
    // 64 pages (4 MiB): the allocation fails inside the guest runtime (kind out_of_memory) on both sides.
    // (A debug wasmi needs about 30 s for it; the native side 0.3 s.)
    let mut s = script(&[("churn", vec![i(50)]), ("grow", vec![i(10)]), ("grow", vec![i(5000)])]);
    s.max_pages = 64;
    diff(&exe, &wasm, &[s]).unwrap_or_else(|e| panic!("max_pages 64: {e}"));
    // the default ceiling (256 pages) is not reached
    let mut s = script(&[("churn", vec![i(200)]), ("grow", vec![i(100)])]);
    s.max_pages = 256;
    diff(&exe, &wasm, &[s]).unwrap_or_else(|e| panic!("max_pages 256: {e}"));
    // a memory ceiling below the module's initial memory: refused on both sides
    let mut s = script(&[("churn", vec![i(1)])]);
    s.max_pages = 1;
    diff(&exe, &wasm, &[s]).unwrap_or_else(|e| panic!("max_pages 1: {e}"));
}

const OBJECTS: &str = r#"
import { Log } from "host:log";
class Node { next: Node | null; v: i32; constructor(v: i32) { this.next = null; this.v = v; } }
struct P { x: f64; y: f64; }
type Shape = { kind: "c"; r: f64 } | { kind: "r"; w: f64; h: f64 };
function area(s: Shape): f64 { switch (s.kind) { case "c": return 3.14159 * s.r * s.r; case "r": return s.w * s.h; } }
function fib(n: i32): i32 { return n < 2 ? n : fib(n - 1) + fib(n - 2); }
@host export function cycle(n: i32): i32 {
  let total = 0;
  for (let i = 0; i < n; i++) {
    const a = new Node(i);
    const b = new Node(i + 1);
    a.next = b;
    b.next = a;
    total += a.v + b.v;
  }
  return total;
}
@host export function shapes(k: i32): f64 {
  const s: Shape = k > 0 ? { kind: "c", r: k as f64 } : { kind: "r", w: 2.0, h: 3.5 };
  return area(s);
}
@host export function fibo(n: i32): i32 { return fib(n); }
@host export function words(n: i32): i32 {
  let s = "";
  for (let i = 0; i < n; i++) { s += `w${i},`; }
  return s.byteLength;
}
@host export function closure(n: i32): i32 {
  const add = (x: i32): i32 => x + n;
  const xs: i32[] = [1, 2, 3, 4];
  return xs.map(add).reduce((a: i32, b: i32): i32 => a + b, 0);
}
export function main(log: Log): void {
  const p: P = { x: 1.5, y: 2.5 };
  log.write(2, `p ${p.x + p.y} ${cycle(3)} ${fibo(15)}`);
}
"#;

#[test]
fn objects_cycles_unions_closures_and_deinit() {
    let traps = one(
        OBJECTS,
        &[script(&[("cycle", vec![i(100)]), ("shapes", vec![i(2)]), ("shapes", vec![i(0)]), ("fibo", vec![i(20)]), ("words", vec![i(50)]), ("closure", vec![i(3)])]), script(&[("fibo", vec![i(5)])])],
    );
    eprintln!("objects_cycles_unions_closures_and_deinit: {traps} traps");
}

const PANICS: &str = r#"
import { Log } from "host:log";
@host export function narrow(n: i32): u8 { return n as u8; }
@host export function conv(n: i64): i32 { return n as i32; }
@host export function slice(n: i32): i32 { const s = "héllo"; return s.slice(0, n).byteLength; }
export function main(log: Log): void { log.write(2, "up"); }
"#;

#[test]
fn guest_traps_keep_their_kind() {
    let cases: Vec<Vec<(&str, Vec<Arg>)>> = vec![vec![("narrow", vec![i(200)])], vec![("narrow", vec![i(300)])], vec![("conv", vec![Arg::i64(1 << 40)])], vec![("conv", vec![Arg::i64(7)])], vec![("slice", vec![i(2)])], vec![("slice", vec![i(1)])], vec![("slice", vec![i(5)])], vec![("slice", vec![i(99)])]];
    let scripts: Vec<Script> = cases.iter().map(|c| script(c)).collect();
    if toolchain().is_none() {
        return; // skipped loudly by toolchain(); without w2c2 nothing ran, so there is nothing to count
    }
    let traps = one(PANICS, &scripts);
    eprintln!("guest_traps_keep_their_kind: {traps} traps compared");
    assert!(traps >= 2, "the guest-trap cases must actually trap");
}

#[test]
fn unsupported_modules_are_refused_not_miscompiled() {
    let Some(tc) = toolchain() else { return };
    // a program that needs a callback interface (host:ticker is not provided; it imports a callback function)
    let ticker = r#"
import { Ticker } from "host:ticker";
export function main(t: Ticker): void { t.fire(1); }
"#;
    let tick_idl = r#"
interface Ticker "host:ticker" @1 {
    callback OnTick(n: i32, label: str);
    fn register(cb: OnTick);
    fn fire(n: i32) -> i32;
}
"#;
    let mut ifs = interfaces();
    ifs.extend(oxiscript_abi::idl::parse(tick_idl).unwrap());
    let wasm = oxiscript_lower::compile_source(ticker, &ifs, &oxiscript_lower::Options::default()).unwrap();
    let e = build_exe(&tc, &wasm, &BuildOptions::default()).unwrap_err();
    assert!(e.contains("does not provide"), "{e}");
    // garbage and a module without the manifest
    assert!(build_exe(&tc, b"\0asm\x01\0\0\0", &BuildOptions::default()).is_err());
    assert!(build_exe(&tc, b"not wasm", &BuildOptions::default()).is_err());
}

const RUNAWAY: &str = r#"
@host export function spin(n: i32): i32 {
  let x = 0;
  while (n > 0) { x = x +% 1; }
  return x;
}
function deep(n: i32): i32 { return deep(n + 1) * 3 - n; }
@host export function recurse(n: i32): i32 { return deep(n); }
export function main(): void {}
"#;

/// Stage 8.2b part 2: under finite fuel, a runaway loop stops with `OXS-E0420 out_of_fuel`
/// matching wasmi (including consumed units). Under `unlimited_fuel`, the wall-clock timer still
/// stops the runaway loop (`124`), and runaway recursion is stopped deterministically at 512 frames
/// with `OXS-E0421 stack_overflow` matching wasmi (including log lines and consumed fuel).
#[test]
fn runaway_programs_are_stopped_without_fuel() {
    let Some(tc) = toolchain() else { return };
    let wasm = compile(RUNAWAY).unwrap();
    let exe = build(&tc, &wasm).unwrap();
    // Finite fuel stops spin cleanly with OXS-E0420 out_of_fuel (exact parity with wasmi).
    let s_fuel = Script { calls: vec![Call { name: "spin".into(), args: vec![i(1)] }], fuel: Some(50_000), report_fuel: true, ..Script::default() };
    let r = run_reference(&wasm, &s_fuel).unwrap();
    let n = run_native(&exe.path, &s_fuel).unwrap();
    assert_eq!(n.exit_code, Some(0), "native finite fuel trap: {n:?}");
    compare(&r, &n.lines).unwrap_or_else(|e| panic!("spin finite fuel: {e}\nwasmi: {r:?}\nnative: {:?}", n.lines));
    assert!(n.lines.iter().any(|l| l == "trap OXS-E0420 out_of_fuel"), "expected out_of_fuel: {:?}", n.lines);
    // Unlimited fuel: wall-clock timeout stops spin cleanly (124).
    let t = std::time::Instant::now();
    let mut s = script(&[("spin", vec![i(1)])]);
    s.unlimited_fuel = true;
    s.timeout_ms = 500;
    let n = run_native(&exe.path, &s).unwrap();
    assert_eq!(n.exit_code, Some(124), "wall-clock timeout: {n:?}");
    assert!(t.elapsed().as_secs_f64() < 10.0);
    // Runaway recursion stops deterministically at 512 frames with OXS-E0421 stack_overflow on both engines.
    let s_rec = Script { calls: vec![Call { name: "recurse".into(), args: vec![i(0)] }], fuel: Some(50_000_000), report_fuel: true, ..Script::default() };
    let r = run_reference(&wasm, &s_rec).unwrap();
    let n = run_native(&exe.path, &s_rec).unwrap();
    assert_eq!(n.exit_code, Some(0), "native deterministic stack overflow trap: {n:?}");
    compare(&r, &n.lines).unwrap_or_else(|e| panic!("recurse stack overflow: {e}\nwasmi: {r:?}\nnative: {:?}", n.lines));
    assert!(n.lines.iter().any(|l| l == "trap OXS-E0421 stack_overflow"), "expected stack_overflow: {:?}", n.lines);
}

/// The OxiPerf workloads, compiled exactly like `compile_oxs` (no interfaces, default options): `run(n_quick)`
/// then deinit, wasmi against native, with default `BuildOptions` (`-O3 -flto`).
#[test]
fn oxiperf_workloads_run_identically() {
    let Some(tc) = toolchain() else { return };
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/oxiperf/suites");
    let sizes = [("awfy_mandelbrot", 50), ("awfy_sieve", 10), ("sort", 500), ("map_set", 200), ("string_template", 100), ("json_tokenize", 50), ("tree", 6), ("matmul", 12)];
    for (id, n) in sizes {
        let src = std::fs::read_to_string(root.join(id).join("main.oxs")).unwrap();
        let wasm = oxiscript_lower::compile_source(
            &src,
            &[],
            &oxiscript_lower::Options {
                instrument_fuel: true,
                ..oxiscript_lower::Options::default()
            },
        )
        .unwrap_or_else(|e| panic!("{id}: {e}"));
        let exe = build(&tc, &wasm).unwrap_or_else(|e| panic!("{id}: {e}"));
        // cost table v2 (BA-2b2-05) charges `local.set`/`local.tee`/`drop`/`nop`: these sizes need more than the
        // default 10M units, so the comparison runs with 50M (both engines, same budget)
        let s = Script { fuel: Some(50_000_000), ..script(&[("run", vec![i(n)])]) };
        let t = diff(&exe, &wasm, std::slice::from_ref(&s)).unwrap_or_else(|e| panic!("{id}: DIFFERENT: {e}"));
        assert_eq!(t, 0, "{id} must not trap");
        let r = run_reference(&wasm, &s).unwrap();
        assert!(r.iter().any(|l| l.starts_with("ret run i32:")) && r.last().is_some_and(|l| l == "deinit live=0"), "{id}: {r:?}");
    }
}

// ---------------------------------------------------------------- the lower test programs

fn extract_programs(max: usize) -> Vec<(String, String)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../oxiscript-lower/tests");
    let mut out = Vec::new();
    for f in ["programs_scalar.rs", "programs_hard.rs", "programs_managed.rs", "programs_types.rs", "programs_host.rs", "std_core.rs", "std_collections.rs", "std_string_num.rs", "fixes_8l.rs", "bad_actor_8l.rs"] {
        let Ok(text) = std::fs::read_to_string(dir.join(f)) else { continue };
        let mut rest = text.as_str();
        let mut k = 0;
        while let Some(a) = rest.find("r#\"") {
            let body_start = a + 3;
            let Some(b) = rest[body_start..].find("\"#") else { break };
            let src = &rest[body_start..body_start + b];
            rest = &rest[body_start + b + 2..];
            k += 1;
            if src.contains("main(") && src.len() < 6000 {
                // the test files prepend their `import { Log }` header in a helper; do the same
                let mut full = String::new();
                if src.contains(": Log") && !src.contains("import { Log }") {
                    full.push_str("import { Log } from \"host:log\";\n");
                }
                if src.contains(": State") && !src.contains("import { State }") {
                    full.push_str("import { State } from \"host:state\";\n");
                }
                full.push_str(src);
                out.push((format!("{f}#{k}"), full));
            }
        }
    }
    // spread the sample over all files, deterministically
    if out.len() > max {
        let step = out.len() as f64 / max as f64;
        out = (0..max).map(|j| out[(j as f64 * step) as usize].clone()).collect();
    }
    out
}

fn default_args(sig: &oxiscript_native::inspect::Sig, v: i32) -> Vec<Arg> {
    sig.params
        .iter()
        .map(|t| match t {
            oxiscript_abi::WasmTy::I32 => Arg::i32(v),
            oxiscript_abi::WasmTy::I64 => Arg::i64(i64::from(v)),
            oxiscript_abi::WasmTy::F32 => Arg::f32(v as f32 + 0.5),
            _ => Arg::f64(f64::from(v) + 0.5),
        })
        .collect()
}

#[test]
fn lower_test_programs_run_identically() {
    let Some(tc) = toolchain() else { return };
    let max: usize = std::env::var("OXI_DIFF_MAX").ok().and_then(|v| v.parse().ok()).unwrap_or(40);
    let progs = extract_programs(max);
    let (mut compared, mut skipped_compile, mut skipped_host, mut scripts_run, mut traps, mut with_logs) = (0, 0, 0, 0, 0, 0);
    let mut failures = String::new();
    for (name, src) in &progs {
        let wasm = match compile(src) {
            Ok(w) => w,
            Err(e) => {
                skipped_compile += 1;
                if std::env::var("OXI_DIFF_VERBOSE").is_ok() {
                    eprintln!("skip {name}: {}", e.lines().next().unwrap_or(""));
                }
                continue;
            }
        };
        let info = oxiscript_native::inspect::inspect(&wasm).unwrap();
        let exe = match build(&tc, &wasm) {
            Ok(e) => e,
            Err(e) if e.contains("does not provide") || e.contains("callback") || e.contains("not in the manifest") => {
                skipped_host += 1;
                continue;
            }
            Err(e) => {
                failures.push_str(&format!("{name}: native build failed: {e}\n"));
                continue;
            }
        };
        // init only, then every exported function with two argument sets (each set one script)
        let mut scripts = vec![script(&[])];
        for v in [5, 0] {
            let calls: Vec<Call> = info.exports.iter().filter(|(n, s)| !n.starts_with("oxi_") && s.params.len() <= 8).map(|(n, s)| Call { name: n.clone(), args: default_args(s, v) }).collect();
            if !calls.is_empty() {
                scripts.push(Script { calls, ..Script::default() });
            }
        }
        match diff(&exe, &wasm, &scripts) {
            Ok(t) => {
                compared += 1;
                scripts_run += scripts.len();
                traps += t;
                if run_reference(&wasm, &scripts[0]).map(|r| r.iter().any(|l| l.starts_with("log "))).unwrap_or(false) {
                    with_logs += 1;
                }
            }
            Err(e) => failures.push_str(&format!("{name}: DIFFERENT: {e}\n--- source ---\n{src}\n")),
        }
    }
    eprintln!("lower programs: {} extracted, {compared} compared identical ({scripts_run} scripts, {traps} traps, {with_logs} with log output), {skipped_compile} did not compile with log+state, {skipped_host} need other host interfaces", progs.len());
    assert!(failures.is_empty(), "\n{failures}");
    assert!(compared >= 10, "too few programs compared ({compared})");
}

#[test]
fn scheduler_differential_wasmi_vs_native() {
    // Pure scheduler + host:log module (no callbacks / host:timer, which need native slice 2 pump).
    let ir = r#"oxiir 1
module "sched_native_diff"

import @log_write = "host:log@1" "write" (i32, u8, str) -> void
import @oxi_sched_spawn = "oxi:rt" "oxi_sched_spawn" (fn() -> i32, fn() -> void) -> u64
import @oxi_sched_wake = "oxi:rt" "oxi_sched_wake" (u32, u32) -> void
import @oxi_sched_cur_id = "oxi:rt" "oxi_sched_cur_id" () -> u32
import @oxi_sched_cur_gen = "oxi:rt" "oxi_sched_cur_gen" () -> u32
import @oxi_sched_live_tasks = "oxi:rt" "oxi_sched_live_tasks" () -> u32

type TaskEnv = closure { step: i32 }
type NoopEnv = closure {}

global @log_cap: i32 = 0
global @parked_id: u32 = 0
global @parked_gen: u32 = 0

data @d_park = "park"
data @d_done1 = "done1"
data @d_done2 = "done2"

func @noop(%env: ref NoopEnv) -> void {
entry:
  ret
}

func @t1_poll(%env: ref TaskEnv) -> i32 #async_poll {
entry:
  %st: i32 = getfield TaskEnv.step %env
  %z: i32 = const 0
  %is0: bool = eq %st, %z
  br_if %is0, park(), finish()
park:
  %id: u32 = call @oxi_sched_cur_id()
  %gen: u32 = call @oxi_sched_cur_gen()
  global.set @parked_id, %id
  global.set @parked_gen, %gen
  %one: i32 = const 1
  setfield TaskEnv.step %env, %one
  %lg: i32 = global.get @log_cap
  %lvl: u8 = const 2
  %m: str = str.const @d_park
  call @log_write(%lg, %lvl, %m)
  %r0: i32 = const 0
  ret %r0
finish:
  %lg2: i32 = global.get @log_cap
  %lvl2: u8 = const 2
  %m2: str = str.const @d_done1
  call @log_write(%lg2, %lvl2, %m2)
  %r1: i32 = const 1
  ret %r1
}

func @t2_poll(%env: ref NoopEnv) -> i32 #async_poll {
entry:
  %lg: i32 = global.get @log_cap
  %lvl: u8 = const 2
  %m: str = str.const @d_done2
  call @log_write(%lg, %lvl, %m)
  %r1: i32 = const 1
  ret %r1
}

func @main(%log: i32) -> void {
entry:
  global.set @log_cap, %log
  %z: i32 = const 0
  %p1: fn() -> i32 = closure.new TaskEnv @t1_poll(%z)
  %c1: fn() -> void = closure.new NoopEnv @noop()
  %p2: fn() -> i32 = closure.new NoopEnv @t2_poll()
  %c2: fn() -> void = closure.new NoopEnv @noop()
  %u1: u64 = call @oxi_sched_spawn(%p1, %c1)
  %u2: u64 = call @oxi_sched_spawn(%p2, %c2)
  ret
}

export func @wake_and_live() -> i32 {
entry:
  %bad_id: u32 = const 99999
  %bad_gen: u32 = const 1
  call @oxi_sched_wake(%bad_id, %bad_gen)
  %id: u32 = global.get @parked_id
  %gen: u32 = global.get @parked_gen
  call @oxi_sched_wake(%id, %gen)
  %live: u32 = call @oxi_sched_live_tasks()
  %r: i32 = conv.wrap %live
  ret %r
}
"#;
    let m = oxiscript_ir::parse::parse_module(ir).expect("parse scheduler diff IR");
    assert_eq!(oxiscript_ir::verify::verify(&m), vec![]);
    let wasm = oxiscript_wasm::compile(
        &m,
        &oxiscript_wasm::CompileOptions {
            interfaces: oxiscript_native_host::provided_interfaces(),
            runtime: oxiscript_wasm::RuntimeMode::Linked,
            debug_runtime: true,
            // `build` is a fuel=on native build, which accepts only genuine meter output
            instrument_fuel: true,
            ..oxiscript_wasm::CompileOptions::default()
        },
    )
    .expect("compile scheduler diff wasm");
    oxiscript_native::inspect::inspect(&wasm).expect("native slice 1 inspects scheduler module");

    let scripts = vec![script(&[("wake_and_live", vec![])])];
    let ref_transcript = run_reference(&wasm, &scripts[0]).expect("wasmi reference run");
    let want = |msg: &str| {
        oxiscript_native_host::log_line(&oxiscript_runtime::caps::log::LogLine {
            level: 2,
            msg: msg.into(),
        })
    };
    assert!(ref_transcript.contains(&want("park")), "{ref_transcript:?}");
    assert!(ref_transcript.contains(&want("done2")), "{ref_transcript:?}");
    assert!(ref_transcript.contains(&want("done1")), "{ref_transcript:?}");

    let Some(tc) = toolchain() else { return };
    let exe = build(&tc, &wasm).expect("build native scheduler executable");
    diff(&exe, &wasm, &scripts).expect("scheduler transcript must match wasmi == native w2c2");
}

#[test]
fn async_state_machines_run_identically_on_wasmi_and_native() {
    // 8.4 A3: the lowered async program (frames, scheduler, spawn, scope exit, cancellation with a `defer`) gives
    // the same transcript on wasmi and on w2c2 (no timer: native has no pump yet)
    let src = r#"
import { Log } from "host:log";
let counter: i32 = 0;
async function nop(): void {
}
async function pause(): void {
  await scope(async (s: Scope): void => {
    const t = s.spawn(nop());
    await t;
  });
}
async function worker(log: Log, by: i32): i32 {
  defer {
    log.write(2, `worker ${by} done`);
  }
  await pause();
  counter = counter + by;
  return counter;
}
@host export async function go(by: i32): void {
  await scope(async (s: Scope): void => {
    const a = s.spawn(worker(log0(), by));
    const b = s.spawn(worker(log0(), by + 1));
    const x = await a;
    b.cancel();
  });
}
@host export function get(): i32 {
  return counter;
}
export function main(): void {}
"#;
    // the log capability is not reachable from a `@host` export: the programs prints nothing, the transcript is the
    // exported results
    let src = src.replace("worker(log0(), by)", "worker(by)").replace("worker(log0(), by + 1)", "worker(by + 1)").replace("async function worker(log: Log, by: i32): i32 {\n  defer {\n    log.write(2, `worker ${by} done`);\n  }\n", "async function worker(by: i32): i32 {\n  defer {\n    counter = counter + 100;\n  }\n");
    one(&src, &[script(&[("go", vec![i(5)]), ("get", vec![]), ("go", vec![i(2)]), ("get", vec![])])]);
}

// ---------------------------------------------------------------- stage 8.4 native async pump differential suite

fn run_pump_diff(src: &str, scripts: &[Script], check_ref: impl Fn(usize, &[String])) {
    let wasm = compile(src).unwrap_or_else(|e| panic!("compile failed: {e}\n{src}"));
    let info = oxiscript_native::inspect::inspect(&wasm).expect("inspect async pump module");
    oxiscript_native::inspect::check_supported(&info, &interfaces())
        .expect("native inspect check_supported must accept host:timer and callbacks");
    for (idx, s) in scripts.iter().enumerate() {
        let r = run_reference(&wasm, s).unwrap_or_else(|e| panic!("reference script {idx}: {e}"));
        check_ref(idx, &r);
    }
    let Some(tc) = toolchain() else { return };
    let exe = build(&tc, &wasm).unwrap_or_else(|e| panic!("native build failed: {e}"));
    diff(&exe, &wasm, scripts).unwrap_or_else(|e| panic!("DIFFERENT: {e}\n--- source ---\n{src}"));
}

#[test]
fn native_pump_timers_virtual_clock() {
    let src = r#"
import { Log } from "host:log";
import { Timer } from "host:timer";

async function ping(log: Log, timer: Timer, label: string, ms: u32): void {
  const r = await timer.sleep_async(ms);
  switch (r.kind) {
    case "ok":
      log.write(2, label);
    case "err":
      log.write(4, `err ${r.error}`);
  }
}

export async function main(log: Log, timer: Timer): void {
  log.write(2, "start");
  await scope(async (s: Scope): void => {
    const t20 = s.spawn(ping(log, timer, "t20", 20u32));
    const t5a = s.spawn(ping(log, timer, "t5a", 5u32));
    const t5b = s.spawn(ping(log, timer, "t5b", 5u32));
    await t20;
    await t5a;
    await t5b;
  });
  log.write(2, "done");
}
"#;
    let s_vclock = Script { virtual_clock: true, ..Script::default() };
    let s_real = Script { virtual_clock: false, ..Script::default() };
    run_pump_diff(src, &[s_vclock, s_real], |_idx, r| {
        assert_eq!(
            r,
            &vec![
                "log 2 start".to_string(),
                "log 2 t5a".to_string(),
                "log 2 t5b".to_string(),
                "log 2 t20".to_string(),
                "log 2 done".to_string(),
                "deinit live=0".to_string(),
            ]
        );
    });
}

#[test]
fn native_pump_deep_await_chain_over_1000() {
    // Resolves F2 open item #5 on native: awaits deeper than AWAIT_INLINE_LIMIT (= 64) hand off
    // through oxi_tick and finish cleanly without early exit or stack overflow.
    let src = r#"
import { Log } from "host:log";

async function nop(): void {}

async function pause(): void {
  await scope(async (s: Scope): void => {
    const t = s.spawn(nop());
    await t;
  });
}

async function chain(n: i32): i32 {
  if (n === 0) {
    await pause();
    return 0;
  }
  return (await chain(n - 1)) + 1;
}

@limits(fuel: 50000000, pump_fuel: 50000000)
export async function main(log: Log): void {
  const depth = await chain(1050);
  log.write(2, `depth=${depth}`);
}
"#;
    let s = Script {
        virtual_clock: true,
        max_fuel: Some(50_000_000),
        limits_mode: oxiscript_runtime::PolicyMode::Grant,
        ..Script::default()
    };
    run_pump_diff(src, &[s], |_idx, r| {
        assert_eq!(r, &vec!["log 2 depth=1050".to_string(), "deinit live=0".to_string()]);
    });
}

#[test]
fn native_pump_many_tasks() {
    let src = r#"
import { Log } from "host:log";
import { Timer } from "host:timer";

async function fan(timer: Timer, depth: i32, id: i32): i32 {
  if (depth === 0) {
    if (id % 3 === 0) {
      const _ = await timer.sleep_async(1u32);
    }
    return 1;
  }
  return await scope(async (s: Scope): i32 => {
    const left = s.spawn(fan(timer, depth - 1, id * 2));
    const right = s.spawn(fan(timer, depth - 1, id * 2 + 1));
    return (await left) + (await right);
  });
}

@limits(fuel: 50000000, pump_fuel: 50000000)
export async function main(log: Log, timer: Timer): void {
  const count = await fan(timer, 7, 1);
  log.write(2, `leaves=${count}`);
}
"#;
    let s = Script {
        virtual_clock: true,
        max_fuel: Some(50_000_000),
        limits_mode: oxiscript_runtime::PolicyMode::Grant,
        ..Script::default()
    };
    run_pump_diff(src, &[s], |_idx, r| {
        assert_eq!(r, &vec!["log 2 leaves=128".to_string(), "deinit live=0".to_string()]);
    });
}

#[test]
fn native_pump_cancellation_with_defer() {
    let src = r#"
import { Log } from "host:log";
import { Timer } from "host:timer";

async function sleeper(log: Log, timer: Timer, name: string, ms: u32): Result<void, i32> {
  defer {
    log.write(2, `${name}:defer`);
  }
  await timer.sleep_async(ms)?;
  log.write(2, `${name}:woke`);
  return Ok();
}

export async function main(log: Log, timer: Timer): void {
  await scope(async (s: Scope): void => {
    const fast = s.spawn(sleeper(log, timer, "fast", 15u32));
    const slow = s.spawn(sleeper(log, timer, "slow", 10000u32));
    await fast;
    slow.cancel();
  });
  await scope(async (s: Scope): void => {
    const other = s.spawn(sleeper(log, timer, "other", 5000u32));
    select {
      case _ = await timer.sleep_async(10u32):
        log.write(2, "select:timeout");
      case _ = await other:
        log.write(2, "select:other");
    }
  });
}
"#;
    let s = Script { virtual_clock: true, ..Script::default() };
    run_pump_diff(src, &[s], |_idx, r| {
        assert_eq!(
            r,
            &vec![
                "log 2 fast:woke".to_string(),
                "log 2 fast:defer".to_string(),
                "log 2 slow:defer".to_string(),
                "log 2 other:defer".to_string(),
                "log 2 select:timeout".to_string(),
                "deinit live=0".to_string(),
            ]
        );
    });
}

#[test]
fn native_pump_host_async_fn() {
    let src = r#"
import { Log } from "host:log";
import { Timer } from "host:timer";

let total: i32 = 0;

async function add_later(x: i32): void {
  total = total + x;
}

@host export async function bump_async(x: i32): void {
  await scope(async (s: Scope): void => {
    const t = s.spawn(add_later(x));
    await t;
  });
  total = total + 1;
}

@host export function read_total(): i32 {
  return total;
}

export async function main(log: Log, timer: Timer): void {
  const _ = await timer.sleep_async(5u32);
  log.write(2, "booted");
}
"#;
    let s = Script {
        virtual_clock: true,
        calls: vec![
            Call { name: "bump_async".into(), args: vec![i(10)] },
            Call { name: "read_total".into(), args: vec![] },
            Call { name: "bump_async".into(), args: vec![i(30)] },
            Call { name: "read_total".into(), args: vec![] },
        ],
        ..Script::default()
    };
    run_pump_diff(src, &[s], |_idx, r| {
        assert_eq!(
            r,
            &vec![
                "log 2 booted".to_string(),
                "ret bump_async void".to_string(),
                "ret read_total i32:11".to_string(),
                "ret bump_async void".to_string(),
                "ret read_total i32:42".to_string(),
                "deinit live=0".to_string(),
            ]
        );
    });
}

#[test]
fn native_pump_budget_exceeded() {
    // 1. Finite per-call / pump_fuel budget slices callback delivery across turns and traps identically
    // with OXS-E0420 when a timer callback consumes more than `fuel_per_call`.
    let src_fuel = r#"
import { Log } from "host:log";
import { Timer } from "host:timer";

async function heavy(log: Log, timer: Timer, id: i32): void {
  const _ = await timer.sleep_async(5u32);
  let acc: i32 = 0;
  for (const k of range(0, 5000)) {
    acc = acc + k;
  }
  log.write(2, `heavy=${id}:${acc}`);
}

@limits(fuel: 1000, pump_fuel: 1000)
export async function main(log: Log, timer: Timer): void {
  await scope(async (s: Scope): void => {
    const a = s.spawn(heavy(log, timer, 1));
    const b = s.spawn(heavy(log, timer, 2));
    await a;
    await b;
  });
}
"#;
    let s_fuel = Script {
        virtual_clock: true,
        report_fuel: true,
        ..Script::default()
    };
    run_pump_diff(src_fuel, &[s_fuel], |_idx, r| {
        assert!(r.iter().any(|l| l == "trap OXS-E0420 out_of_fuel"), "{r:?}");
    });

    // 2. Pump turn cap (`--max-pump-turns`) stops identically with OXS-E0427 on both engines.
    let src_turns = r#"
import { Log } from "host:log";
import { Timer } from "host:timer";

export async function main(log: Log, timer: Timer): void {
  for (const k of range(0, 20)) {
    const _ = await timer.sleep_async(5u32);
  }
  log.write(2, "finished");
}
"#;
    let s_turns = Script {
        virtual_clock: true,
        max_pump_turns: Some(3),
        deinit: false,
        ..Script::default()
    };
    run_pump_diff(src_turns, &[s_turns], |_idx, r| {
        assert_eq!(r, &vec!["error OXS-E0427".to_string()]);
    });

    // 3. `pump_fuel: 1` slices two due timers across separate pump turns without trapping.
    let src_slice = r#"
import { Log } from "host:log";
import { Timer } from "host:timer";

async function ping(log: Log, timer: Timer, label: string): void {
  const _ = await timer.sleep_async(5u32);
  log.write(2, label);
}

@limits(fuel: 50000, pump_fuel: 1)
export async function main(log: Log, timer: Timer): void {
  await scope(async (s: Scope): void => {
    const a = s.spawn(ping(log, timer, "first"));
    const b = s.spawn(ping(log, timer, "second"));
    await a;
    await b;
  });
}
"#;
    let s_slice = Script { virtual_clock: true, ..Script::default() };
    run_pump_diff(src_slice, &[s_slice], |_idx, r| {
        assert_eq!(
            r,
            &vec![
                "log 2 first".to_string(),
                "log 2 second".to_string(),
                "deinit live=0".to_string(),
            ]
        );
    });
}

#[test]
fn native_pump_infinite_loop_in_timer_callback() {
    let src = r#"
import { Log } from "host:log";
import { Timer } from "host:timer";

export async function main(log: Log, timer: Timer): void {
  const _ = await timer.sleep_async(5u32);
  log.write(2, "entering loop");
  while (true) {}
}
"#;
    // Finite fuel stops identically on both wasmi and w2c2 with OXS-E0420 out_of_fuel.
    let s_finite = Script {
        virtual_clock: true,
        fuel: Some(20_000),
        honour_limits: false,
        ..Script::default()
    };
    run_pump_diff(src, &[s_finite], |_idx, r| {
        assert_eq!(
            r,
            &vec![
                "log 2 entering loop".to_string(),
                "trap OXS-E0420 out_of_fuel".to_string(),
            ]
        );
    });

    // Unlimited fuel with bounded wall clock stops both engines quickly (wasmi: host_failure trap;
    // w2c2 native: SIGALRM exit 124).
    let wasm = compile(src).expect("compile");
    let s_unl = Script {
        virtual_clock: false,
        unlimited_fuel: true,
        allow_unlimited: true,
        timeout_ms: 300,
        deinit: false,
        ..Script::default()
    };
    let r = run_reference(&wasm, &s_unl).expect("wasmi unlimited reference");
    assert!(
        r.iter().any(|l| l == "trap OXS-E0428 host_failure"),
        "wasmi should stop infinite timer callback by wall limit: {r:?}"
    );
    let Some(tc) = toolchain() else { return };
    let exe = build(&tc, &wasm).expect("build");
    let t0 = std::time::Instant::now();
    let n = run_native(&exe.path, &s_unl).expect("run native");
    assert!(t0.elapsed().as_secs_f64() < 5.0, "native took too long: {n:?}");
    assert_eq!(n.exit_code, Some(124), "expected wall-clock exit 124: {n:?}");
    assert!(n.stderr.contains("wall-clock timeout"), "stderr={}", n.stderr);
}
