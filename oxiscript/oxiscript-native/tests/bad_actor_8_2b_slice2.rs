#![allow(clippy::needless_raw_string_hashes, clippy::format_push_string, clippy::format_collect, clippy::doc_markdown, clippy::too_many_lines, clippy::cast_possible_truncation, clippy::cast_possible_wrap, clippy::cast_sign_loss, clippy::unreadable_literal, clippy::similar_names, clippy::many_single_char_names)]
//! BAD ACTOR, stage 8.2b slice 2 (D-48: fuel in native code, in-module budget and call-depth counters).
//!
//! Convention: `r_native_*` FAILS today (a finding), `probe_native_*` passes (an attack that held).
//! Report: `docs/stages/8.2b/bad-actor-slice2.md`. Findings are `BA-2b2-NN`.
//!
//! Needs the w2c2 toolchain (`scripts/w2c2/fetch.sh`, `OXI_W2C2_SRC`); without it the tests that need
//! it SKIP loudly (`OXI_REQUIRE_W2C2=1` makes that a failure). Every test that builds uses its own
//! cache directory under `$TMPDIR`, so a stale shared cache cannot decide a result.

use oxiscript_native::{build_exe, compare, run_native, run_reference, Arg, BuildOptions, Call, NativeExe, Script, Toolchain};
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
    let d = std::env::temp_dir().join(format!("ba82b2-{}-{}-{tag}", std::process::id(), SEQ.fetch_add(1, Ordering::SeqCst)));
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

fn build(tc: &Toolchain, wasm: &[u8], tag: &str) -> Built {
    let dir = scratch(tag);
    let exe = build_exe(tc, wasm, &opts(&dir)).unwrap_or_else(|e| panic!("native build failed: {e}"));
    Built { exe, dir }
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

/// The native build must refuse every module the wasmi loader refuses, or run it with the same
/// transcript. `Ok(None)`: refused at build time (fine); `Ok(Some(lines))`: native ran.
fn native_outcome(tc: &Toolchain, wasm: &[u8], s: &Script, tag: &str) -> Option<(Vec<String>, Option<i32>)> {
    let c = scratch(tag);
    match build_exe(tc, wasm, &opts(&c)) {
        Err(e) => {
            eprintln!("  native build refused: {}", e.lines().next().unwrap_or(""));
            let _ = std::fs::remove_dir_all(&c);
            None
        }
        Ok(exe) => {
            let n = run_native(&exe.path, s).unwrap();
            let _ = std::fs::remove_dir_all(&c);
            Some((n.lines, n.exit_code))
        }
    }
}

/// wasmi's answer for a module (`reject ...` / `trap ...` lines, or the run).
fn reference(wasm: &[u8], s: &Script) -> Vec<String> {
    run_reference(wasm, s).expect("reference run")
}

fn fueled(calls: &[(&str, Vec<Arg>)], fuel: u64) -> Script {
    Script { fuel: Some(fuel), report_fuel: true, timeout_ms: 20_000, ..script(calls) }
}

/// `module` put through the compiler's meter, exactly as compiled programs are.
fn metered(w: &Wat) -> Vec<u8> {
    oxiscript_wasm::meter::instrument(&module(w)).unwrap_or_else(|e| panic!("meter: {}", e.message))
}

/// The units a call reported (`fuel NAME N`).
fn units(lines: &[String], name: &str) -> u64 {
    let p = format!("fuel {name} ");
    lines.iter().find_map(|l| l.strip_prefix(&p)).and_then(|v| v.parse().ok()).unwrap_or_else(|| panic!("no `{p}` line in {lines:?}"))
}

fn assert_same_fueled(exe: &NativeExe, wasm: &[u8], s: &Script, what: &str) -> Vec<String> {
    let (r, n, code, err) = both(exe, wasm, s);
    assert_eq!(code, Some(0), "{what}: native exit {code:?}: {err}\nwasmi: {r:?}\nnative: {n:?}");
    compare(&r, &n).unwrap_or_else(|e| panic!("{what}: DIFFERENT: {e}\n  wasmi:  {r:?}\n  native: {n:?}"));
    r
}

const SPIN: &str = "(func (export \"spin\") (loop (br 0)))";

// ---------------------------------------------------------------- BA-2b2-01 / 02: trust in the counters

/// BA-2b2-01 (P0): a module without `oxi_budget`/`oxi_depth` (a hand-made `.wasm`, or one compiled
/// with `instrument_fuel: false`) ran natively with no fuel at all: only a wall clock, and the
/// driver's default is none. The native build must refuse it.
#[test]
fn r_native_refuses_a_module_without_fuel_counters() {
    let Some(tc) = toolchain() else { return };
    let wasm = module(&Wat { user: SPIN, ..Wat::default() });
    let s = fueled(&[("spin", vec![])], 50_000);
    let r = reference(&wasm, &s);
    assert!(r.iter().any(|l| l == "trap OXS-E0420 out_of_fuel"), "wasmi meters it with its own fuel: {r:?}");
    let n = native_outcome(&tc, &wasm, &Script { timeout_ms: 3000, ..s }, "nocounters");
    assert!(n.is_none(), "native build of a module without fuel counters ran: {n:?}");
}

/// BA-2b2-02 (P0 native, P2 wasmi): counters the module brings itself are not evidence of metering.
/// A hand-made `oxi_budget` export that is never charged, and genuine meter output with one block
/// cost edited, must both be refused natively; genuine meter output must be accepted and stop at
/// the same unit on both engines.
#[test]
fn r_native_refuses_forged_fuel_counters() {
    let Some(tc) = toolchain() else { return };
    let forged = "(global (export \"oxi_budget\") (mut i64) (i64.const 0)) (global (export \"oxi_depth\") (mut i32) (i32.const 0)) (func (export \"spin\") (loop (br 0)))";
    let wasm = module(&Wat { user: forged, ..Wat::default() });
    let s = fueled(&[("spin", vec![])], 50_000);
    let n = native_outcome(&tc, &wasm, &Script { timeout_ms: 3000, ..s.clone() }, "forged");
    assert!(n.is_none(), "native build accepted a hand-made oxi_budget export: {n:?}");

    let genuine = metered(&Wat { user: SPIN, ..Wat::default() });
    // edit the loop body subtraction: `i64.const 1; i64.sub` -> 0 (a free loop)
    let mut tampered = genuine.clone();
    let sub = tampered.windows(3).position(|w| w == [0x42, 0x01, 0x7d]).expect("a cost-1 subtraction");
    tampered[sub + 1] = 0;
    assert_ne!(tampered, genuine);
    let n = native_outcome(&tc, &tampered, &Script { timeout_ms: 3000, ..s.clone() }, "tampered");
    assert!(n.is_none(), "native build accepted a module with an edited block cost: {n:?}");

    let exe = build(&tc, &genuine, "genuine");
    let r = assert_same_fueled(&exe, &genuine, &s, "genuine spin");
    assert!(r.iter().any(|l| l == "trap OXS-E0420 out_of_fuel"), "{r:?}");
}

// ---------------------------------------------------------------- BA-2b2-03: bulk memory

const BULK: &str = r#"
import { repeat } from "std/string";
@host export function big(n: i32, k: i32): i32 {
  const s = repeat("abcdefgh", k);
  let total: i32 = 0;
  for (let i = 0; i < n; i++) {
    const t = s.slice(0, s.byteLength);
    total = total + t.byteLength / 1024;
  }
  return total;
}
export function main(): void {}
"#;

/// BA-2b2-03 (P1): `memory.copy`/`memory.fill`/`memory.init`/`memory.grow` had a flat cost, so a
/// 4 MiB copy cost the same few units as a 4-byte one. An ordinary OxiScript program copying a
/// big string in a loop ran about 600 times more native work per unit than normal, and wasmi's
/// own per-byte fuel (the 32x backstop) stopped it first: 3,677,197 units on wasmi against
/// 10,000,000 natively at the trap. Bulk work must be charged by length, identically.
#[test]
fn r_bulk_memory_work_is_charged_by_length() {
    let Some(tc) = toolchain() else { return };
    let wasm = compile(BULK);
    let exe = build(&tc, &wasm, "bulk");
    let k = 524_288; // 4 MiB string
    let one = units(&assert_same_fueled(&exe, &wasm, &fueled(&[("big", vec![i(1), i(k)])], 50_000_000), "1 copy"), "big");
    let two = units(&assert_same_fueled(&exe, &wasm, &fueled(&[("big", vec![i(2), i(k)])], 50_000_000), "2 copies"), "big");
    assert!(two - one >= (4 << 20) >> 6, "a 4 MiB copy costs only {} units", two - one);
    let r = assert_same_fueled(&exe, &wasm, &fueled(&[("big", vec![i(20_000), i(k)])], 10_000_000), "copies until out of fuel");
    assert!(r.iter().any(|l| l == "trap OXS-E0420 out_of_fuel"), "{r:?}");
}

// ---------------------------------------------------------------- BA-2b2-04 / 05: per-call and per-instruction work

/// BA-2b2-04 (P1): every call zeroes the callee's declared locals (wasmi charges `ceil(n / 8)` fuel
/// for it, native C zeroes them too) but the budget charged nothing for it: a call to a function
/// with 1,500 locals (4,000 before the frame cap of OXS-E0434, T9: a frame above 2048 values is refused at load) cost a few units, and wasmi's backstop fired first at a different unit count.
#[test]
fn r_function_entry_pays_for_its_locals() {
    let Some(tc) = toolchain() else { return };
    let locals = " i64".repeat(1500);
    let user = format!(
        "(func $big (local{locals}) (local.set 0 (i64.const 1)))\n\
         (func (export \"calls\") (param i32) (result i32) (local i32)\n\
           (loop (call $big) (local.set 1 (i32.add (local.get 1) (i32.const 1))) (br_if 0 (i32.lt_u (local.get 1) (local.get 0))))\n\
           (local.get 1))"
    );
    let wasm = metered(&Wat { user: &user, ..Wat::default() });
    let exe = build(&tc, &wasm, "locals");
    let ten = units(&assert_same_fueled(&exe, &wasm, &fueled(&[("calls", vec![i(10)])], 1_000_000), "10 calls"), "calls");
    assert!(ten >= 10 * 1500 / 8, "10 calls of a 1500-local function cost {ten} units");
    let r = assert_same_fueled(&exe, &wasm, &fueled(&[("calls", vec![i(1_000_000)])], 1_000_000), "calls until out of fuel");
    assert!(r.iter().any(|l| l == "trap OXS-E0420 out_of_fuel"), "{r:?}");
}

/// BA-2b2-05 (P2): cost table v1 made `local.set`, `local.tee`, `drop` and `nop` free, so a body of
/// such instructions (any module put through the meter) did unbounded work per unit. Table v2
/// charges every executed instruction except the structural `block`/`loop`/`else`/`end`.
#[test]
fn r_every_executed_instruction_costs_at_least_one_unit() {
    let Some(tc) = toolchain() else { return };
    let tees = " local.tee 1".repeat(2000);
    let user = format!(
        "(func (export \"tees\") (param i32) (result i32) (local i32 i32)\n\
           (loop i32.const 0{tees} drop nop (local.set 2 (i32.add (local.get 2) (i32.const 1))) (br_if 0 (i32.lt_u (local.get 2) (local.get 0))))\n\
           (local.get 2))"
    );
    let wasm = metered(&Wat { user: &user, ..Wat::default() });
    let exe = build(&tc, &wasm, "tees");
    let ten = units(&assert_same_fueled(&exe, &wasm, &fueled(&[("tees", vec![i(10)])], 1_000_000), "10 iterations"), "tees");
    assert!(ten >= 10 * 2000, "10 iterations of 2000 local.tee cost {ten} units");
    let r = assert_same_fueled(&exe, &wasm, &fueled(&[("tees", vec![i(1_000_000)])], 1_000_000), "until out of fuel");
    assert!(r.iter().any(|l| l == "trap OXS-E0420 out_of_fuel"), "{r:?}");
}

// ---------------------------------------------------------------- BA-2b2-06: deinit budget

const LIST: &str = r#"
class Node {
  next: Node | null;
  v: i32;
  constructor(next: Node | null, v: i32) { this.next = next; this.v = v; }
}
let keep: Node | null = null;
@host export function build(n: i32): i32 {
  let h: Node | null = null;
  for (let i = 0; i < n; i++) { h = new Node(h, i); }
  keep = h;
  return n;
}
@host export function drop(): i32 { keep = null; return 0; }
@host export function noop(): i32 { return 1; }
export function main(): void {}
"#;

/// BA-2b2-06 (P2): the native driver gave the three deinit steps `max(pump_fuel, fuel)` (30M by
/// default) while `Runtime::deinit` gives each the per-call budget: with `--fuel 300000` a big
/// graph released at deinit trapped `out_of_fuel` on wasmi and finished natively.
#[test]
fn r_native_deinit_uses_the_per_call_budget() {
    let Some(tc) = toolchain() else { return };
    let wasm = compile(LIST);
    let exe = build(&tc, &wasm, "list");
    // the budget is exactly what `build` needs: deinit of the same graph needs more than that
    let need = units(&assert_same_fueled(&exe, &wasm, &fueled(&[("build", vec![i(1000)])], 50_000_000), "measure"), "build");
    let r = assert_same_fueled(&exe, &wasm, &fueled(&[("build", vec![i(1000)])], need), "deinit of 1000 nodes");
    assert!(r.iter().any(|l| l == &format!("fuel build {need}")), "{r:?}");
    assert!(r.last().is_some_and(|l| l == "trap OXS-E0420 out_of_fuel"), "deinit must run out of the per-call budget: {r:?}");
}

/// BA-2b2-09 (P1, fixed): after a successful call the native driver runs the same shared host
/// housekeeping state machine (`oxiscript_runtime::Housekeeping`: drains deferred destruction and
/// steps the cycle collector between calls, never charged to the guest).
#[test]
fn r_native_housekeeping_matches_the_runtime() {
    let Some(tc) = toolchain() else { return };
    let wasm = compile(LIST);
    let exe = build(&tc, &wasm, "housekeeping");
    let calls = [("build", vec![i(25_000)]), ("drop", vec![]), ("noop", vec![]), ("build", vec![i(10)]), ("drop", vec![]), ("build", vec![i(10)])];
    assert_same_fueled(&exe, &wasm, &fueled(&calls, 10_000_000), "calls after a big graph was dropped");
}

// ---------------------------------------------------------------- BA-2b2-07 / 08: driver and CLI

/// BA-2b2-07 (P3): `oxi-native run --fuel 0` (or above `i64::MAX`) was accepted by the Rust CLI,
/// which then built the executable and only the C driver refused the value.
#[test]
fn r_cli_rejects_out_of_range_fuel() {
    let Some(_tc) = toolchain() else { return };
    let dir = scratch("cli");
    let f = dir.join("p.oxs");
    std::fs::write(&f, "@host export function one(): i32 { return 1; }\nexport function main(): void {}\n").unwrap();
    for bad in ["0", "9223372036854775808", "-1", "x"] {
        for opt in ["--fuel", "--max-fuel"] {
            let out = Command::new(env!("CARGO_BIN_EXE_oxi-native"))
                .args(["run", f.to_str().unwrap(), opt, bad, "--call", "one"])
                .env("TMPDIR", &dir)
                .output()
                .unwrap();
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(!out.status.success(), "{opt} {bad} accepted");
            assert!(err.contains("needs a positive number up to"), "{opt} {bad}: not refused by the CLI before building: {err}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// BA-2b2-08 (P3): the driver's operator switch `--unlimited-fuel` without `--timeout-ms` ran with
/// no wall clock at all (the runtime forces 60 s, `Limits::unlimited_wall_micros`). Slow by nature
/// (waits for the 60 s clock), so ignored in the default run.
#[test]
#[ignore = "takes 60 s: waits for the forced wall clock"]
fn r_native_unlimited_fuel_keeps_a_wall_clock() {
    let Some(tc) = toolchain() else { return };
    let wasm = metered(&Wat { user: SPIN, ..Wat::default() });
    let exe = build(&tc, &wasm, "unlimited");
    let t = std::time::Instant::now();
    let mut child = Command::new(&exe.path).args(["run", "--unlimited-fuel", "--call", "spin"]).spawn().unwrap();
    loop {
        if let Some(st) = child.try_wait().unwrap() {
            assert_eq!(st.code(), Some(124), "expected the wall-clock exit");
            break;
        }
        if t.elapsed().as_secs() > 90 {
            let _ = child.kill();
            let _ = child.wait();
            panic!("--unlimited-fuel without --timeout-ms ran past 90 s");
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

// ---------------------------------------------------------------- probes (attacks that held)

const RECUR: &str = r#"
function depth(n: i32): i32 {
  if (n === 0) { return 0; }
  return depth(n - 1) + 1;
}
@host export function d(n: i32): i32 { return depth(n); }
export function main(): void {}
"#;

/// At the limit: for each program, the units N a call needs are measured, then both engines run it
/// with exactly N (must succeed identically) and N - 1 (must give the identical `out_of_fuel`
/// transcript, log lines before the trap included). Catches a backstop that fires first, an
/// off-by-one in the `<` check and a charge placed after its block.
#[test]
fn probe_at_the_limit_units_are_exact() {
    let Some(tc) = toolchain() else { return };
    let cases: Vec<(&str, Vec<u8>, &str, Vec<Arg>)> = vec![
        ("list", compile(LIST), "build", vec![i(500)]),
        ("bulk", compile(BULK), "big", vec![i(3), i(131_072)]),
        ("recur", compile(RECUR), "d", vec![i(509)]),
        ("tees", metered(&Wat { user: "(func (export \"t\") (param i32) (result i32) (local i32) (loop (local.set 1 (i32.add (local.get 1) (i32.const 1))) (br_if 0 (i32.lt_u (local.tee 1 (local.get 1)) (local.get 0)))) (local.get 1))", ..Wat::default() }), "t", vec![i(1000)]),
    ];
    for (tag, wasm, name, args) in cases {
        let exe = build(&tc, &wasm, tag);
        let s = fueled(&[(name, args.clone())], 50_000_000);
        let r = assert_same_fueled(&exe, &wasm, &s, tag);
        let need = units(&r, name);
        let init = units(&r, "init");
        assert!(need > init, "{tag}: the call ({need}) must need more than oxi_init ({init})");
        let ok = assert_same_fueled(&exe, &wasm, &fueled(&[(name, args.clone())], need), &format!("{tag} at {need}"));
        assert!(ok.iter().any(|l| l.starts_with(&format!("ret {name} "))), "{tag}: fuel {need} must be enough: {ok:?}");
        let short = assert_same_fueled(&exe, &wasm, &fueled(&[(name, args.clone())], need - 1), &format!("{tag} at {}", need - 1));
        assert!(short.iter().any(|l| l == "trap OXS-E0420 out_of_fuel"), "{tag}: fuel {} must not be enough: {short:?}", need - 1);
    }
}

/// Static size of the metering (not a benchmark): compares instrumented vs `meter::strip`
/// instruction counts across compiled OxiPerf workloads (including `lib_stackblur`).
#[test]
fn probe_static_metering_overhead() {
    use wasmparser::{Operator, Parser, Payload};
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bench/oxiperf/suites");
    let std_prev = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../std-preview");
    let count_ops = |bytes: &[u8]| -> (usize, usize, usize, usize, usize, usize, usize) {
        let (mut budget, mut depth) = (u32::MAX, u32::MAX);
        let mut total = 0usize;
        let mut budget_gets = 0usize;
        let mut budget_sets = 0usize;
        let mut depth_gets = 0usize;
        let mut depth_sets = 0usize;
        let mut bulk = 0usize;
        let mut calls = 0usize;
        for p in Parser::new(0).parse_all(bytes) {
            match p.unwrap() {
                Payload::ExportSection(r) => {
                    for e in r {
                        let e = e.unwrap();
                        if e.name == oxiscript_abi::exports::BUDGET {
                            budget = e.index;
                        } else if e.name == oxiscript_abi::exports::DEPTH {
                            depth = e.index;
                        }
                    }
                }
                Payload::CodeSectionEntry(b) => {
                    let mut rd = b.get_operators_reader().unwrap();
                    while !rd.eof() {
                        let op = rd.read().unwrap();
                        total += 1;
                        match op {
                            Operator::GlobalGet { global_index } if global_index == budget => budget_gets += 1,
                            Operator::GlobalSet { global_index } if global_index == budget => budget_sets += 1,
                            Operator::GlobalGet { global_index } if global_index == depth => depth_gets += 1,
                            Operator::GlobalSet { global_index } if global_index == depth => depth_sets += 1,
                            Operator::MemoryCopy { .. } | Operator::MemoryFill { .. } | Operator::MemoryInit { .. } | Operator::MemoryGrow { .. } => bulk += 1,
                            Operator::Call { .. } | Operator::CallIndirect { .. } => calls += 1,
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        (total, budget_gets, budget_sets, depth_gets, depth_sets, bulk, calls)
    };
    for id in ["awfy_mandelbrot", "awfy_sieve", "awfy_bounce", "awfy_list", "awfy_richards", "sort", "map_set", "lib_stackblur"] {
        let Ok(src) = std::fs::read_to_string(root.join(id).join("main.oxs")) else { continue };
        let wasm = if let Some(port) = id.strip_prefix("lib_") {
            let Ok(psrc) = std::fs::read_to_string(std_prev.join(port).join(format!("{port}.oxs"))) else { continue };
            let mut loader = oxiscript_check::MapLoader([(port.to_string(), psrc)].into_iter().collect());
            oxiscript_lower::compile_program(
                "main",
                &src,
                &mut loader,
                &oxiscript_native_host::provided_interfaces(),
                &oxiscript_lower::Options {
                    instrument_fuel: true,
                    ..oxiscript_lower::Options::default()
                },
            )
            .unwrap()
            .wasm
        } else {
            compile(&src)
        };
        oxiscript_wasm::meter::verify(&wasm).unwrap_or_else(|e| panic!("{id}: verify failed: {e}"));
        let stripped = oxiscript_wasm::meter::strip(&wasm).unwrap();
        let (inst_ops, b_gets, b_sets, d_gets, d_sets, bulk, calls) = count_ops(&wasm);
        let (prog_ops, _, _, _, _, _, _) = count_ops(&stripped);
        let meter_ops = inst_ops - prog_ops;
        eprintln!(
            "{id}: total={inst_ops} prog={prog_ops} meter={meter_ops} ({:.1}%, {:.2}x size): global.get/set(budget)={b_gets}/{b_sets}, global.get/set(depth)={d_gets}/{d_sets}, bulk={bulk}, calls={calls}",
            100.0 * meter_ops as f64 / inst_ops as f64,
            inst_ops as f64 / prog_ops as f64,
        );
    }
}

/// BA-2b2-03, `memory.grow`: the size part is charged only after a grow succeeded (pages are zeroed
/// only then), so an allocator probing for memory gets `-1` / `out_of_memory`, not `out_of_fuel`.
#[test]
fn r_failed_memory_grow_is_not_charged_by_size() {
    let Some(tc) = toolchain() else { return };
    let wasm = metered(&Wat { user: "(func (export \"g\") (param i32) (result i32) (memory.grow (local.get 0)))", ..Wat::default() });
    let exe = build(&tc, &wasm, "grow");
    let r = assert_same_fueled(&exe, &wasm, &fueled(&[("g", vec![i(60_000)])], 1_000), "failed grow");
    assert!(r.iter().any(|l| l == "ret g i32:-1"), "a refused grow costs its static price only: {r:?}");
    let r = assert_same_fueled(&exe, &wasm, &fueled(&[("g", vec![i(1)])], 1_000), "one page on a small budget");
    assert!(r.iter().any(|l| l == "trap OXS-E0420 out_of_fuel"), "a grown page costs 1024 units: {r:?}");
    let r = assert_same_fueled(&exe, &wasm, &fueled(&[("g", vec![i(1)])], 5_000), "one page");
    assert!(r.iter().any(|l| l == "ret g i32:1"), "{r:?}");
}
