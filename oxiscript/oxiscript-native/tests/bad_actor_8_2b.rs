#![allow(clippy::needless_raw_string_hashes, clippy::format_push_string, clippy::format_collect, clippy::doc_markdown, clippy::too_many_lines, clippy::cast_possible_truncation, clippy::cast_possible_wrap, clippy::cast_sign_loss, clippy::unreadable_literal, clippy::similar_names, clippy::many_single_char_names)]
//! BAD ACTOR, stage 8.2b slice 1 (OxiScript -> Wasm -> w2c2 -> C -> native executable).
//!
//! Convention: `r_native_*` FAILS today (a finding), `probe_native_*` passes (an attack that held).
//! Report: `docs/stages/8.2b/bad-actor-slice1.md`.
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
    let d = std::env::temp_dir().join(format!("ba82b-{}-{}-{tag}", std::process::id(), SEQ.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn opts(cache: &Path) -> BuildOptions {
    BuildOptions { opt: "1".into(), cache_dir: Some(cache.to_path_buf()), fuel: true, ..Default::default() }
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

fn build_fueled(tc: &Toolchain, wasm: &[u8], tag: &str) -> Built {
    let dir = scratch(tag);
    let exe = build_exe(tc, wasm, &BuildOptions { fuel: true, ..opts(&dir) }).unwrap_or_else(|e| panic!("native build failed: {e}"));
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

fn assert_same(exe: &NativeExe, wasm: &[u8], s: &Script) -> Vec<String> {
    let (r, n, code, err) = both(exe, wasm, s);
    assert_eq!(code, Some(0), "native exit {code:?}: {err}\nwasmi: {r:?}\nnative: {n:?}");
    compare(&r, &n).unwrap_or_else(|e| panic!("DIFFERENT: {e}\n  wasmi:  {r:?}\n  native: {n:?}"));
    r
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
    let raw = wat::parse_str(&m).unwrap_or_else(|e| panic!("wat: {e}\n{m}"));
    // Slice 2 (BA-2b2-01): native builds refuse modules without the meter's fuel counters, so the
    // hand-made modules go through the compiler's meter like compiled programs (a module the meter
    // cannot take stays raw: the native build then refuses it, which `native_outcome` accepts).
    oxiscript_wasm::meter::instrument(&raw).unwrap_or(raw)
}

#[test]
fn probe_native_harness_stub_module_runs_identically() {
    let Some(tc) = toolchain() else { return };
    let wasm = module(&Wat { user: "(func (export \"add\") (param i32 i32) (result i32) (i32.add (local.get 0) (local.get 1)))", ..Wat::default() });
    let exe = build(&tc, &wasm, "stub");
    let r = assert_same(&exe, &wasm, &script(&[("add", vec![i(2), i(40)])]));
    assert!(r.iter().any(|l| l == "ret add i32:42"), "{r:?}");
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

// ---------------------------------------------------------------- 1. start section

/// wasmi loads with `allow_start_fn(false)`; `check_supported` never looks at the start section, and
/// w2c2's `Instantiate` runs it inside `do_instantiate`, BEFORE `oxi_glue_clamp_memory`: guest code
/// runs before `oxi_init`, and its `memory.grow` is not limited by `--max-pages`.
#[test]
fn r_native_start_function_is_refused_like_wasmi() {
    let Some(tc) = toolchain() else { return };
    let user = r#"
  (func $s (drop (memory.grow (i32.const 200))))
  (start $s)
  (func (export "pages") (result i32) (memory.size))"#;
    let wasm = module(&Wat { user, ..Wat::default() });
    let mut s = script(&[("pages", vec![])]);
    s.max_pages = 16;
    let r = reference(&wasm, &s);
    eprintln!("wasmi: {r:?}");
    assert!(r.iter().any(|l| l.starts_with("reject") || l.starts_with("error")), "wasmi refuses a start function: {r:?}");
    let n = native_outcome(&tc, &wasm, &s, "start");
    eprintln!("native: {n:?}");
    assert!(n.is_none(), "native ran a module with a start section (memory.size after start with --max-pages 16): {n:?}");
}

// ---------------------------------------------------------------- 2. the loader's ABI contract

/// wasmi's loader (load.rs, runtime.rs) checks the whole export table, `oxi_abi_version`, the scratch
/// region and reserved names; the native build checks only `memory`, `oxi_trap_kind` and `oxi_init`.
#[test]
fn r_native_refuses_what_the_wasmi_loader_refuses() {
    let Some(tc) = toolchain() else { return };
    let add = "(func (export \"add\") (param i32 i32) (result i32) (i32.add (local.get 0) (local.get 1)))";
    let s = script(&[("add", vec![i(1), i(2)])]);
    let mut accepted = Vec::new();
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("wrong oxi_abi_version (E0403)", module(&Wat { user: add, abi_version: 0x0007_0000, ..Wat::default() })),
        ("missing oxi_alloc (E0406)", module(&Wat { user: add, skip: &["oxi_alloc"], ..Wat::default() })),
        ("missing oxi_scratch_ptr (E0406)", module(&Wat { user: add, skip: &["oxi_scratch_ptr", "oxi_scratch_cap"], ..Wat::default() })),
        ("reserved export name oxi_backdoor (E0407)", module(&Wat { user: &format!("{add} (func (export \"oxi_backdoor\"))"), ..Wat::default() })),
        ("user export that is a global (E0407)", module(&Wat { user: &format!("{add} (global (export \"g\") i32 (i32.const 1))"), ..Wat::default() })),
    ];
    for (what, wasm) in &cases {
        let r = reference(wasm, &s);
        assert!(r.iter().any(|l| l.starts_with("reject")), "{what}: wasmi should refuse: {r:?}");
        if let Some((n, code)) = native_outcome(&tc, wasm, &s, "abi") {
            accepted.push(format!("{what}: wasmi {r:?}, native exit {code:?} {n:?}"));
        }
    }
    assert!(accepted.is_empty(), "native accepted modules wasmi refuses:\n  {}", accepted.join("\n  "));
}

// ---------------------------------------------------------------- 3. table limit

/// `Limits::max_table_elements` (10 000) is enforced by wasmi, not by the native build.
#[test]
fn r_native_table_limit_is_enforced() {
    let Some(tc) = toolchain() else { return };
    let user = r#"
  (type $t (func (result i32)))
  (table 2000000 funcref)
  (func (export "probe") (param i32) (result i32) (call_indirect (type $t) (local.get 0)))"#;
    let wasm = module(&Wat { user, ..Wat::default() });
    let s = script(&[("probe", vec![i(1_999_999)])]);
    let r = reference(&wasm, &s);
    eprintln!("wasmi: {r:?}");
    let n = native_outcome(&tc, &wasm, &s, "table");
    eprintln!("native: {n:?}");
    assert!(n.is_none() || n.as_ref().is_some_and(|(l, c)| *c == Some(0) && *l == r), "table of 2M elements: wasmi {r:?} / native {n:?}");
}

// ---------------------------------------------------------------- 4. instantiation failures

/// A data segment past the initial memory: both refuse with the same line (held; note that the
/// native driver prints `OXS-E0409` for ANY trap during instantiation, which only matches here
/// because wasmi also files this case under E0409).
#[test]
fn probe_native_data_segment_out_of_bounds_is_rejected_alike() {
    let Some(tc) = toolchain() else { return };
    let user = r#"(data (i32.const 65530) "0123456789")"#;
    let wasm = module(&Wat { user, ..Wat::default() });
    let s = script(&[]);
    let r = reference(&wasm, &s);
    let n = native_outcome(&tc, &wasm, &s, "data");
    eprintln!("wasmi: {r:?}\nnative: {n:?}");
    assert!(n.is_none() || n.as_ref().is_some_and(|(l, _)| *l == r), "data segment out of bounds: wasmi {r:?} / native {n:?}");
}

// ---------------------------------------------------------------- 5. recursion that returns

/// Fixed in slice 2 (N5): compiler inserts `oxi_depth` matching wasmi's 512-frame limit so
/// `depth(510)` returns 510, `depth(511)` and `depth(600)` trap `OXS-E0421 stack_overflow` at
/// the exact same frame with identical prior logs and identical fuel consumption on both sides.
#[test]
fn r_native_moderate_recursion_gives_the_same_result() {
    let Some(tc) = toolchain() else { return };
    let src = r#"
import { Log } from "host:log";
function depth(log: Log, n: i32): i32 {
  if (n <= 2) { log.write(2, `near ${n}`); }
  if (n === 0) { return 0; }
  return depth(log, n - 1) + 1;
}
@host export function d(n: i32): i32 { return 0; }
export function main(log: Log): void {
  log.write(2, `d510=${depth(log, 509)}`);
}
"#;
    let rec_src = r#"
function depth(n: i32): i32 { if (n === 0) { return 0; } return depth(n - 1) + 1; }
@host export function d(n: i32): i32 { return depth(n); }
export function main(): void {}
"#;
    let wasm = compile(rec_src);
    let exe = build_fueled(&tc, &wasm, "rec");
    for n_arg in [510, 511, 600] {
        let s = Script { calls: vec![Call { name: "d".into(), args: vec![i(n_arg)] }], report_fuel: true, ..Script::default() };
        let (r, n, code, err) = both(&exe, &wasm, &s);
        assert_eq!(code, Some(0), "d({n_arg}) exit {code:?}: {err}");
        assert_eq!(r, n, "d({n_arg})");
    }
    let wasm_log = compile(src);
    let exe_log = build_fueled(&tc, &wasm_log, "reclog");
    let s_log = Script { report_fuel: true, ..Script::default() };
    let (r, n, code, err) = both(&exe_log, &wasm_log, &s_log);
    assert_eq!(code, Some(0), "reclog exit {code:?}: {err}");
    assert_eq!(r, n, "reclog");
}

// ---------------------------------------------------------------- 6. NaN sign

/// wasmi runs with `deterministic` (canonical positive NaN); x86 produces the negative default NaN.
/// A typed program cannot see the difference: `std/math` canonicalises in `bitsOf`, `copysign` and
/// `hash` (held). The raw reinterpret below is the hand-made-wasm finding.
#[test]
fn probe_native_nan_sign_is_invisible_to_typed_programs() {
    let Some(tc) = toolchain() else { return };
    let src = r#"
import { copysign, bitsOf } from "std/math";
@host export function sgn(a: f64, b: f64): f64 { return copysign(1.0, a / b); }
@host export function bits(a: f64, b: f64): i64 { return bitsOf(a / b) as i64; }
@host export function h(a: f64, b: f64): u64 { return (a / b).hash(); }
@host export function neg(a: f64, b: f64): bool { return copysign(1.0, a / b) < 0.0; }
export function main(): void {}
"#;
    let wasm = compile(src);
    let exe = build(&tc, &wasm, "nan");
    let z = Arg::f64(0.0);
    let mut diffs = Vec::new();
    for f in ["bits", "h", "sgn", "neg"] {
        let (r, n, code, _) = both(&exe, &wasm, &script(&[(f, vec![z, z])]));
        eprintln!("{f}: wasmi {r:?} / native (exit {code:?}) {n:?}");
        if r != n {
            diffs.push(format!("{f}: wasmi {r:?} / native {n:?}"));
        }
    }
    assert!(diffs.is_empty(), "0.0 / 0.0 seen by the program:\n  {}", diffs.join("\n  "));
}

/// Without the standard library the raw reinterpret of a computed NaN differs: wasmi gives
/// 0x7ff8000000000000, x86 0xfff8000000000000. The `nan` folding of the transcript hides it in `ret`
/// lines of float type; an integer result shows it. x86-specific: the ARM default NaN is positive,
/// so on the Raspberry Pi target this test is expected to pass without a fix.
#[test]
#[ignore = "slice 2 (N11): canonical NaN after every float op needs a decision in 8.2b proper (a compare per op in the generated C, or a compiler guarantee); typed OxiScript cannot observe it (probe_native_nan_sign_is_invisible_to_typed_programs holds)"]
fn r_native_nan_bits_reinterpret_matches_wasmi() {
    let Some(tc) = toolchain() else { return };
    let user = r#"
  (func (export "div") (param f64 f64) (result i64) (i64.reinterpret_f64 (f64.div (local.get 0) (local.get 1))))
  (func (export "sqrtneg") (param f64) (result i64) (i64.reinterpret_f64 (f64.sqrt (local.get 0))))
  (func (export "divf") (param f32 f32) (result i32) (i32.reinterpret_f32 (f32.div (local.get 0) (local.get 1))))"#;
    let wasm = module(&Wat { user, ..Wat::default() });
    let exe = build(&tc, &wasm, "nanraw");
    let (r, n, code, _) = both(&exe, &wasm, &script(&[("div", vec![Arg::f64(0.0), Arg::f64(0.0)]), ("sqrtneg", vec![Arg::f64(-1.0)]), ("divf", vec![Arg::f32(0.0), Arg::f32(0.0)])]));
    eprintln!("wasmi: {r:?}\nnative (exit {code:?}): {n:?}");
    assert_eq!(r, n);
}

// ---------------------------------------------------------------- 7. the C driver's command line

const CLI_USER: &str = r#"
  (func (export "id") (param i32) (result i32) (local.get 0))
  (func (export "id64") (param i64) (result i64) (local.get 0))
  (func (export "f32bits") (param f32) (result i32) (i32.reinterpret_f32 (local.get 0)))
  (func (export "nine") (param i32 i32 i32 i32 i32 i32 i32 i32 i32) (result i32) (local.get 8))
  (func (export "eight") (param i32 i32 i32 i32 i32 i32 i32 i32) (result i32) (local.get 7))
  (func (export "grow") (param i32) (result i32) (memory.grow (local.get 0)))"#;

fn cli_exe(tc: &Toolchain, tag: &str) -> Built {
    build(tc, &module(&Wat { user: CLI_USER, ..Wat::default() }), tag)
}

fn exe_run(exe: &NativeExe, args: &[&str]) -> (Option<i32>, String, String) {
    let o = Command::new(&exe.path).args(args).output().unwrap();
    (o.status.code(), String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string())
}

/// `parse_arg` must refuse what does not fit: an empty value, an i32 outside i32, f32 bits wider than
/// 32, values with leading blanks. Today they are silently truncated / read as 0.
#[test]
fn r_native_cli_rejects_malformed_and_out_of_range_arguments() {
    let Some(tc) = toolchain() else { return };
    let exe = cli_exe(&tc, "cli");
    let mut accepted = Vec::new();
    for (f, a) in [("id", "i32:"), ("id", "i32:4294967296"), ("id", "i32:2147483648"), ("id", "i32: 7"), ("id64", "i64:"), ("id64", "i64:99999999999999999999"), ("f32bits", "f32:0x1ffffffff"), ("f32bits", "f32:0x")] {
        let (code, out, _) = exe_run(&exe, &["run", "--call", f, a]);
        if code != Some(2) {
            accepted.push(format!("`{f} {a}` -> exit {code:?}, {}", out.trim().replace('\n', " | ")));
        }
    }
    assert!(accepted.is_empty(), "accepted:\n  {}", accepted.join("\n  "));
}

/// `--max-pages` / `--timeout-ms` are read with `strtoul`/`strtol` and never validated: `-1` turns the
/// memory ceiling into 4294967295 (no clamp), `abc` into 0, a negative timeout silently disables it.
#[test]
fn r_native_cli_validates_limits() {
    let Some(tc) = toolchain() else { return };
    let exe = cli_exe(&tc, "limits");
    let mut accepted = Vec::new();
    for args in [
        vec!["run", "--max-pages", "-1", "--call", "grow", "i32:300"],
        vec!["run", "--max-pages", "abc", "--call", "id", "i32:1"],
        vec!["run", "--max-pages", "4294967297", "--call", "grow", "i32:300"],
        vec!["run", "--timeout-ms", "-5", "--call", "id", "i32:1"],
        vec!["run", "--timeout-ms", "soon", "--call", "id", "i32:1"],
        vec!["run", "--call", "id", "i32:1", "--max-pages"],
    ] {
        let (code, out, _) = exe_run(&exe, &args);
        if code != Some(2) {
            accepted.push(format!("{args:?} -> exit {code:?}, {}", out.trim().replace('\n', " | ")));
        }
    }
    assert!(accepted.is_empty(), "accepted:\n  {}", accepted.join("\n  "));
}

/// `OxiArg args[8]`: a ninth argument is refused before it is written (exit 2), eight are fine; the
/// glue skips exports with more than 8 parameters (no such export).
#[test]
fn probe_native_cli_argument_array_is_bounded() {
    let Some(tc) = toolchain() else { return };
    let exe = cli_exe(&tc, "args8");
    let eight: Vec<String> = (1..=8).map(|k| format!("i32:{k}")).collect();
    let mut a = vec!["run".to_string(), "--call".into(), "eight".into()];
    a.extend(eight.iter().cloned());
    let (code, out, _) = exe_run(&exe, &a.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(code, Some(0));
    assert!(out.contains("ret eight i32:8"), "{out}");
    let mut a = vec!["run".to_string(), "--call".into(), "nine".into()];
    a.extend((1..=9).map(|k| format!("i32:{k}")));
    let (code, _, err) = exe_run(&exe, &a.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(code, Some(2), "{err}");
    let mut a = vec!["run".to_string(), "--call".into(), "id".into()];
    a.extend((1..=200).map(|k| format!("i32:{k}")));
    let (code, _, err) = exe_run(&exe, &a.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(code, Some(2), "{err}");
    let (code, _, err) = exe_run(&exe, &["run", "--call", "nine"]);
    assert_eq!(code, Some(2), "nine-parameter export is not dispatched: {err}");
    let (code, _, _) = exe_run(&exe, &["bogus"]);
    assert_eq!(code, Some(2));
}

/// memory.grow: exactly to the ceiling succeeds, one more page returns -1, on both sides; with a
/// declared maximum below the ceiling, the declared maximum wins on both sides.
#[test]
fn probe_native_memory_grow_stops_at_the_limit() {
    let Some(tc) = toolchain() else { return };
    let wasm = module(&Wat { user: CLI_USER, ..Wat::default() });
    let exe = build(&tc, &wasm, "grow");
    let mut s = script(&[("grow", vec![i(15)]), ("grow", vec![i(1)]), ("grow", vec![i(0)]), ("grow", vec![i(-1)])]);
    s.max_pages = 16;
    let r = assert_same(&exe, &wasm, &s);
    assert_eq!(r[0], "ret grow i32:1");
    assert_eq!(r[1], "ret grow i32:-1");
    let wasm = module(&Wat { user: CLI_USER, max_pages: Some(4), ..Wat::default() });
    let exe = build(&tc, &wasm, "growmax");
    let mut s = script(&[("grow", vec![i(3)]), ("grow", vec![i(1)])]);
    s.max_pages = 256;
    let r = assert_same(&exe, &wasm, &s);
    assert_eq!(r[1], "ret grow i32:-1", "{r:?}");
    // initial memory above the ceiling: refused before anything is allocated, same line
    let wasm = module(&Wat { user: CLI_USER, pages: 300, ..Wat::default() });
    let exe = build(&tc, &wasm, "init300");
    let r = assert_same(&exe, &wasm, &script(&[("id", vec![i(1)])]));
    assert_eq!(r, vec!["reject OXS-E0409".to_string()]);
}

// ---------------------------------------------------------------- 8. the acceptance rule of differential.rs

/// The rule of `differential.rs::diff`, copied verbatim: native exit 125 + wasmi's last line E0421 passes.
fn accepted_as_known_divergence(reference: &[String], exit: Option<i32>) -> bool {
    exit == Some(125) && reference.last().is_some_and(|l| l.contains("OXS-E0421"))
}

/// A program that recurses 600 frames (wasmi: E0421 at 512) and then does a wild store. Natively the
/// recursion is fine and the STORE crashes (unchecked build: SIGSEGV on a non-stack address). The
/// rule accepts it as "the known stack-overflow divergence"; the driver prints the same message for
/// both. A real memory-safety crash passes the differential test silently.
///
/// The predicate is a COPY of the rule, so this test turns green only through the driver-side half
/// of the fix (a distinct exit code for a fault that is not a stack overflow, report N4 step 1); a
/// fix made only in `differential.rs` (prefix comparison, checked builds only) leaves it red. Update
/// the copy together with the rule.
#[test]
fn r_native_acceptance_rule_does_not_accept_a_non_stack_crash() {
    let Some(tc) = toolchain() else { return };
    let user = r#"
  (func $f (export "f") (param i32) (result i32)
    (if (result i32) (i32.eqz (local.get 0))
      (then (i32.store (i32.const 0xfffffff0) (i32.const 1)) (i32.const 0))
      (else (i32.add (call $f (i32.sub (local.get 0) (i32.const 1))) (i32.const 1)))))"#;
    let wasm = module(&Wat { user, ..Wat::default() });
    let c = scratch("rule");
    // BA-2b2r2-11: slice-1 test deliberately builds unchecked with `opts(&c)` (`fuel: true`).
    let exe = build_exe(&tc, &wasm, &BuildOptions { checks: false, allow_unchecked_untrusted: true, ..opts(&c) }).unwrap();
    let s = script(&[("f", vec![i(600)])]);
    let r = reference(&wasm, &s);
    let n = run_native(&exe.path, &s).unwrap();
    eprintln!("wasmi: {r:?}\nnative: exit {:?} stdout {:?} stderr {:?}", n.exit_code, n.lines, n.stderr.trim());
    assert!(r.last().is_some_and(|l| l.contains("OXS-E0421")), "wasmi stops the recursion: {r:?}");
    let _ = std::fs::remove_dir_all(&c);
    assert!(!accepted_as_known_divergence(&r, n.exit_code), "a SIGSEGV that is not a stack overflow is accepted as the known divergence (stderr: {})", n.stderr.trim());
}

// ---------------------------------------------------------------- 9. the cache

fn plant(path: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, format!("#!/bin/sh\necho '{text}'\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A cache hit is `exe.is_file()`: no hash, no owner check. Whoever can write the cache directory
/// decides what runs (the default root is `std::env::temp_dir()`, i.e. `/tmp` when TMPDIR is unset).
#[test]
fn r_native_cache_hit_is_verified() {
    let Some(tc) = toolchain() else { return };
    let wasm = module(&Wat { user: CLI_USER, ..Wat::default() });
    let c = scratch("plant");
    let exe = build_exe(&tc, &wasm, &opts(&c)).unwrap();
    plant(&exe.path, "planted");
    let again = build_exe(&tc, &wasm, &opts(&c)).unwrap();
    let out = Command::new(&again.path).args(["run", "--call", "id", "i32:1"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let _ = std::fs::remove_dir_all(&c);
    assert!(!text.contains("planted"), "build_exe served a planted executable (cached={}): {text}", again.cached);
}

/// The key covers the git HEAD of the w2c2 checkout, not the translator binary that runs
/// (`OXI_W2C2` can point anywhere), not `w2c2_base.h` (a dirty checkout), not the include path, and
/// not the glue generator (`glue::mangle("fixed")` is a constant). Here the translator is replaced by
/// `/bin/false` and the headers by an empty directory: the old executable is served.
#[test]
fn r_native_cache_key_covers_the_translator_and_headers() {
    let Some(tc) = toolchain() else { return };
    let wasm = module(&Wat { user: CLI_USER, ..Wat::default() });
    let c = scratch("key");
    build_exe(&tc, &wasm, &opts(&c)).unwrap();
    let empty = scratch("noinclude");
    let tc2 = Toolchain { w2c2: PathBuf::from("/bin/false"), include: empty.clone(), ..tc.clone() };
    let r = build_exe(&tc2, &wasm, &opts(&c));
    let _ = std::fs::remove_dir_all(&c);
    let _ = std::fs::remove_dir_all(&empty);
    assert!(!r.as_ref().is_ok_and(|e| e.cached), "a different translator and header directory hit the old cache entry: {r:?}");
}

/// The entry directory and the executable are created with the process umask (0002 here:
/// group-writable), and a pre-existing world-writable root is used as is.
#[test]
fn r_native_cache_directory_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let Some(tc) = toolchain() else { return };
    let wasm = module(&Wat { user: CLI_USER, ..Wat::default() });
    let c = scratch("perm");
    let exe = build_exe(&tc, &wasm, &opts(&c)).unwrap();
    let mut loose = Vec::new();
    for p in [exe.path.parent().unwrap().to_path_buf(), exe.path.clone()] {
        let m = std::fs::metadata(&p).unwrap().permissions().mode();
        if m & 0o022 != 0 {
            loose.push(format!("{} mode {:o}", p.display(), m & 0o777));
        }
    }
    let open = scratch("perm777");
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o777)).unwrap();
    let r = build_exe(&tc, &wasm, &opts(&open));
    if r.is_ok() {
        loose.push(format!("a world-writable cache root {} was used", open.display()));
    }
    let _ = std::fs::remove_dir_all(&c);
    let _ = std::fs::remove_dir_all(&open);
    assert!(loose.is_empty(), "cache is writable by others:\n  {}", loose.join("\n  "));
}

/// Two threads of one process building the same module share the work directory `<key>.tmp<pid>`:
/// the second `remove_dir_all`s the first one's files mid-build. (`differential.rs` hides this with
/// a global `BUILD_LOCK`; OxiPerf builds sequentially.)
#[test]
fn r_native_concurrent_builds_in_one_process() {
    let Some(tc) = toolchain() else { return };
    let wasm = module(&Wat { user: CLI_USER, ..Wat::default() });
    let c = scratch("race");
    let errs: Vec<String> = std::thread::scope(|sc| {
        let hs: Vec<_> = (0..3).map(|_| sc.spawn(|| build_exe(&tc, &wasm, &opts(&c)))).collect();
        hs.into_iter().filter_map(|h| h.join().unwrap().err()).collect()
    });
    let _ = std::fs::remove_dir_all(&c);
    assert!(errs.is_empty(), "{} of 3 concurrent builds failed:\n{}", errs.len(), errs.iter().map(|e| e.lines().take(3).collect::<Vec<_>>().join(" / ")).collect::<Vec<_>>().join("\n"));
}

/// An entry directory without its executable (deleted by a cleaner, a half-copied cache, ...) is
/// never repaired: the rename onto the non-empty directory fails and every later build errors.
#[test]
fn r_native_cache_recovers_from_a_broken_entry() {
    let Some(tc) = toolchain() else { return };
    let wasm = module(&Wat { user: CLI_USER, ..Wat::default() });
    let c = scratch("broken");
    let exe = build_exe(&tc, &wasm, &opts(&c)).unwrap();
    std::fs::remove_file(&exe.path).unwrap();
    let r = build_exe(&tc, &wasm, &opts(&c));
    let _ = std::fs::remove_dir_all(&c);
    assert!(r.is_ok(), "a broken cache entry is never rebuilt: {r:?}");
}

// ---------------------------------------------------------------- 10. the log sink and the transcript (no toolchain)

mod sink {
    use oxiscript_native_host::{oxih_begin_turn, oxih_call, oxih_end_turn, oxih_open, transcript, SINK_CAPACITY};
    use std::ffi::{c_char, CString};
    use std::time::Instant;

    /// Open a host with `host:log@1` and its `write` import; returns the log handle.
    pub fn open_log() -> (u32, Vec<CString>) {
        let keep: Vec<CString> = ["host:log@1", "host:log@1", "write"].iter().map(|s| CString::new(*s).unwrap()).collect();
        let needs: [*const c_char; 1] = [keep[0].as_ptr()];
        let mods: [*const c_char; 1] = [keep[1].as_ptr()];
        let names: [*const c_char; 1] = [keep[2].as_ptr()];
        let mut h = [0u32; 1];
        let mut ids = [0u32; 1];
        let rc = unsafe { oxih_open(needs.as_ptr(), 1, mods.as_ptr(), names.as_ptr(), 1, h.as_mut_ptr(), ids.as_mut_ptr()) };
        assert_eq!(rc, 0);
        (h[0], keep)
    }

    /// One guest entry that logs `n` lines.
    pub fn turn(h: u32, mem: &mut [u8], n: usize) {
        oxih_begin_turn();
        for _ in 0..n {
            let args = [u64::from(h), 2, 2048, 4];
            let mut res = [0u64; 1];
            let rc = unsafe { oxih_call(0, mem.as_mut_ptr(), mem.len() as u64, args.as_ptr(), 4, res.as_mut_ptr(), 0) };
            assert_eq!(rc, 0);
        }
        oxih_end_turn();
    }

    /// The sink keeps the newest SINK_CAPACITY lines; `oxih_end_turn` (and the reference runner's
    /// `drain`) take `lines().iter().skip(consumed)` with `consumed = lines.len()`. Once the sink is
    /// full its length stays at the capacity, so every later line is skipped: the transcript silently
    /// stops growing at 100 000 log lines, on BOTH sides, so the differential test compares nothing.
    #[test]
    fn r_native_transcript_keeps_log_lines_past_the_sink_capacity() {
        let (h, _keep) = open_log();
        let mut mem = vec![0u8; 65536];
        mem[2048..2052].copy_from_slice(b"line");
        let turns = SINK_CAPACITY / 64 + 20;
        for _ in 0..turns {
            turn(h, &mut mem, 64);
        }
        let logged = transcript().iter().filter(|l| l.starts_with("log ")).count();
        assert_eq!(logged, turns * 64, "the transcript stopped at {logged} of {} log lines", turns * 64);
    }

    /// `oxih_end_turn` clones the whole sink at every guest entry: its cost grows with every line
    /// logged before (quadratic over a run), and in `bench` mode it runs inside the timed call.
    /// Asserted as scaling, not as an absolute time: an entry that logs nothing must not cost 2x more
    /// after 51 200 earlier lines than after 12 800 (today about 4x in any build profile).
    #[test]
    fn r_native_end_turn_cost_does_not_grow_with_the_log() {
        let (h, _keep) = open_log();
        let mut mem = vec![0u8; 65536];
        mem[2048..2052].copy_from_slice(b"line");
        let fill = |n: usize, mem: &mut Vec<u8>| {
            for _ in 0..n {
                turn(h, mem, 64);
            }
        };
        fill(200, &mut mem);
        let small = min_quiet(h, &mut mem);
        fill(600, &mut mem);
        let large = min_quiet(h, &mut mem);
        eprintln!("zero-log entry after 12 800 lines {small:?}, after 51 200 lines {large:?}");
        assert!(large.as_nanos() <= 2 * small.as_nanos().max(1000), "an entry that logs nothing costs {large:?} after 51 200 lines and {small:?} after 12 800: it scales with the log");
    }

    fn min_quiet(h: u32, mem: &mut [u8]) -> std::time::Duration {
        let mut best = std::time::Duration::MAX;
        for _ in 0..7 {
            let t = Instant::now();
            turn(h, mem, 0);
            best = best.min(t.elapsed());
        }
        best
    }
}

// ---------------------------------------------------------------- 11. supply chain: scripts/w2c2/fetch.sh

/// A copy of the existing checkout (`OXI_W2C2_SRC`, built, at the pin) whose `origin` points nowhere,
/// so `fetch.sh` cannot reach the network; `edit` tampers with it before the script runs.
fn fetch_sh_on_tampered_copy(tag: &str, edit: impl FnOnce(&Path)) -> Option<(Option<i32>, String)> {
    toolchain()?;
    let src = PathBuf::from(std::env::var("OXI_W2C2_SRC").ok()?);
    if !src.join(".git").is_dir() {
        assert!(std::env::var("OXI_REQUIRE_W2C2").is_err(), "OXI_REQUIRE_W2C2 is set but OXI_W2C2_SRC is not a git checkout");
        eprintln!("SKIPPED (not evidence): OXI_W2C2_SRC is not a git checkout");
        return None;
    }
    let d = scratch(tag);
    let dest = d.join("w2c2-src");
    assert!(Command::new("cp").arg("-a").arg(&src).arg(&dest).status().unwrap().success());
    assert!(Command::new("git").arg("-C").arg(&dest).args(["remote", "set-url", "origin"]).arg(d.join("nowhere")).status().unwrap().success());
    edit(&dest);
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/w2c2/fetch.sh");
    let o = Command::new("bash").arg(script).arg(&dest).env("JOBS", "3").output().unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    let _ = std::fs::remove_dir_all(&d);
    Some((o.status.code(), text))
}

/// The licence gate is three greps: the reviewed MIT text with an extra clause appended passes.
#[test]
fn r_native_fetch_sh_licence_gate_is_exact() {
    let Some((code, text)) = fetch_sh_on_tampered_copy("lic", |d| {
        let p = d.join("LICENSE");
        let mut t = std::fs::read_to_string(&p).unwrap();
        t.push_str("\nAdditional term: this software may only be distributed under the GNU GPL v3.\n");
        std::fs::write(p, t).unwrap();
    }) else {
        return;
    };
    assert_ne!(code, Some(0), "fetch.sh accepted a LICENSE with an added GPL term:\n{text}");
}

/// `git checkout PIN` keeps local modifications: a checkout at the pin whose sources were edited is
/// built and reported as "w2c2 <PIN> built". (The cache key, `git rev-parse HEAD`, has the same hole.)
#[test]
fn r_native_fetch_sh_refuses_a_modified_checkout() {
    let Some((code, text)) = fetch_sh_on_tampered_copy("dirty", |d| {
        let p = d.join("w2c2/w2c2_base.h");
        let mut t = std::fs::read_to_string(&p).unwrap();
        t.push_str("\n/* tampered */\n");
        std::fs::write(p, t).unwrap();
    }) else {
        return;
    };
    assert_ne!(code, Some(0), "fetch.sh accepted a modified checkout at the pin:\n{text}");
}

// ---------------------------------------------------------------- 12. engine semantics (held)

/// Runs every call as its own script (a trap ends a script) and collects the differences.
fn diff_each(exe: &NativeExe, wasm: &[u8], calls: &[(&str, Vec<Arg>)]) -> (usize, Vec<String>) {
    let mut diffs = Vec::new();
    let mut traps = 0;
    for (f, a) in calls {
        let s = Script { deinit: false, ..script(&[(f, a.clone())]) };
        let (r, n, code, err) = both(exe, wasm, &s);
        traps += r.iter().filter(|l| l.starts_with("trap")).count();
        if code != Some(0) || r != n {
            diffs.push(format!("{f}{:?}: wasmi {r:?} / native exit {code:?} {n:?} {}", a.iter().map(|x| x.cli()).collect::<Vec<_>>(), err.trim()));
        }
    }
    (traps, diffs)
}

const NUM_USER: &str = r#"
  (func (export "rems") (param i32 i32) (result i32) (i32.rem_s (local.get 0) (local.get 1)))
  (func (export "rems64") (param i64 i64) (result i64) (i64.rem_s (local.get 0) (local.get 1)))
  (func (export "divs") (param i32 i32) (result i32) (i32.div_s (local.get 0) (local.get 1)))
  (func (export "divu64") (param i64 i64) (result i64) (i64.div_u (local.get 0) (local.get 1)))
  (func (export "divs64") (param i64 i64) (result i64) (i64.div_s (local.get 0) (local.get 1)))
  (func (export "shl64") (param i64 i64) (result i64) (i64.shl (local.get 0) (local.get 1)))
  (func (export "shrs") (param i32 i32) (result i32) (i32.shr_s (local.get 0) (local.get 1)))
  (func (export "rotl") (param i32 i32) (result i32) (i32.rotl (local.get 0) (local.get 1)))
  (func (export "rotr64") (param i64 i64) (result i64) (i64.rotr (local.get 0) (local.get 1)))
  (func (export "clz") (param i32) (result i32) (i32.clz (local.get 0)))
  (func (export "ctz64") (param i64) (result i64) (i64.ctz (local.get 0)))
  (func (export "popcnt64") (param i64) (result i64) (i64.popcnt (local.get 0)))
  (func (export "ext8") (param i32) (result i32) (i32.extend8_s (local.get 0)))
  (func (export "ext32") (param i64) (result i64) (i64.extend32_s (local.get 0)))
  (func (export "wrap") (param i64) (result i32) (i32.wrap_i64 (local.get 0)))
  (func (export "truncs") (param f64) (result i32) (i32.trunc_f64_s (local.get 0)))
  (func (export "truncu") (param f64) (result i32) (i32.trunc_f64_u (local.get 0)))
  (func (export "truncs64") (param f64) (result i64) (i64.trunc_f64_s (local.get 0)))
  (func (export "truncu64f32") (param f32) (result i64) (i64.trunc_f32_u (local.get 0)))
  (func (export "min") (param f64 f64) (result f64) (f64.min (local.get 0) (local.get 1)))
  (func (export "max") (param f64 f64) (result f64) (f64.max (local.get 0) (local.get 1)))
  (func (export "minf") (param f32 f32) (result f32) (f32.min (local.get 0) (local.get 1)))
  (func (export "nearest") (param f64) (result f64) (f64.nearest (local.get 0)))
  (func (export "ceil") (param f64) (result f64) (f64.ceil (local.get 0)))
  (func (export "floorf") (param f32) (result f32) (f32.floor (local.get 0)))
  (func (export "truncf") (param f64) (result f64) (f64.trunc (local.get 0)))
  (func (export "copysign") (param f64 f64) (result f64) (f64.copysign (local.get 0) (local.get 1)))
  (func (export "neg") (param f64) (result i64) (i64.reinterpret_f64 (f64.neg (local.get 0))))
  (func (export "abs") (param f64) (result i64) (i64.reinterpret_f64 (f64.abs (local.get 0))))
  (func (export "demote") (param f64) (result f32) (f32.demote_f64 (local.get 0)))
  (func (export "promote") (param f32) (result f64) (f64.promote_f32 (local.get 0)))
  (func (export "cvtu64") (param i64) (result f64) (f64.convert_i64_u (local.get 0)))
  (func (export "cvtu64f32") (param i64) (result f32) (f32.convert_i64_u (local.get 0)))
  (func (export "cvts32f32") (param i32) (result f32) (f32.convert_i32_s (local.get 0)))
  (func (export "fma_like") (param f64 f64 f64) (result f64) (f64.add (f64.mul (local.get 0) (local.get 1)) (local.get 2)))
  (func (export "eqnan") (param f64) (result i32) (f64.eq (local.get 0) (local.get 0)))
  (func (export "ltf") (param f64 f64) (result i32) (f64.lt (local.get 0) (local.get 1)))
  (func (export "mv") (param i32) (result i32 i64) (local.get 0) (i64.extend_i32_s (local.get 0)))"#;

/// Integer and float edge cases, op by op: identical on wasmi and checked w2c2 (C `%` of INT_MIN by
/// -1 would be SIGFPE; w2c2 special-cases it; float min/max/nearest follow Wasm, not C).
#[test]
fn probe_native_integer_and_float_edge_cases_match_wasmi() {
    let Some(tc) = toolchain() else { return };
    let wasm = module(&Wat { user: NUM_USER, ..Wat::default() });
    let exe = build(&tc, &wasm, "num");
    let (i64a, f64a, f32a) = (Arg::i64, Arg::f64, Arg::f32);
    let calls: Vec<(&str, Vec<Arg>)> = vec![
        ("rems", vec![i(i32::MIN), i(-1)]),
        ("rems", vec![i(-7), i(2)]),
        ("rems", vec![i(1), i(0)]),
        ("rems64", vec![i64a(i64::MIN), i64a(-1)]),
        ("divs", vec![i(i32::MIN), i(-1)]),
        ("divs64", vec![i64a(i64::MIN), i64a(-1)]),
        ("divu64", vec![i64a(-1), i64a(3)]),
        ("divu64", vec![i64a(1), i64a(0)]),
        ("shl64", vec![i64a(1), i64a(65)]),
        ("shl64", vec![i64a(1), i64a(-1)]),
        ("shrs", vec![i(i32::MIN), i(33)]),
        ("rotl", vec![i(0x1234_5678), i(-4)]),
        ("rotr64", vec![i64a(1), i64a(129)]),
        ("clz", vec![i(0)]),
        ("ctz64", vec![i64a(0)]),
        ("popcnt64", vec![i64a(-1)]),
        ("ext8", vec![i(0x80)]),
        ("ext32", vec![i64a(0x8000_0000)]),
        ("wrap", vec![i64a(0x1_8000_0000)]),
        ("truncs", vec![f64a(-2_147_483_648.9)]),
        ("truncs", vec![f64a(2_147_483_647.9)]),
        ("truncs", vec![f64a(2_147_483_648.0)]),
        ("truncs", vec![f64a(-2_147_483_649.0)]),
        ("truncs", vec![f64a(f64::NAN)]),
        ("truncu", vec![f64a(-0.9)]),
        ("truncu", vec![f64a(-1.0)]),
        ("truncu", vec![f64a(4_294_967_295.9)]),
        ("truncu", vec![f64a(4_294_967_296.0)]),
        ("truncs64", vec![f64a(9.223_372_036_854_776e18)]),
        ("truncs64", vec![f64a(-9.223_372_036_854_776e18)]),
        ("truncu64f32", vec![f32a(1.844_674_4e19)]),
        ("truncu64f32", vec![f32a(-0.5)]),
        ("min", vec![f64a(0.0), f64a(-0.0)]),
        ("min", vec![f64a(-0.0), f64a(0.0)]),
        ("max", vec![f64a(-0.0), f64a(0.0)]),
        ("min", vec![f64a(f64::NAN), f64a(1.0)]),
        ("max", vec![f64a(1.0), f64a(f64::NAN)]),
        ("minf", vec![f32a(-0.0), f32a(0.0)]),
        ("nearest", vec![f64a(0.5)]),
        ("nearest", vec![f64a(2.5)]),
        ("nearest", vec![f64a(-0.5)]),
        ("nearest", vec![f64a(4_503_599_627_370_497.0)]),
        ("ceil", vec![f64a(-0.5)]),
        ("floorf", vec![f32a(-0.0)]),
        ("truncf", vec![f64a(-0.7)]),
        ("copysign", vec![f64a(2.0), f64a(-0.0)]),
        ("neg", vec![f64a(0.0)]),
        ("abs", vec![f64a(-0.0)]),
        ("neg", vec![Arg { ty: 3, bits: 0x7ff0_0000_0000_0001 }]),
        ("abs", vec![Arg { ty: 3, bits: 0xfff4_0000_0000_0001 }]),
        ("demote", vec![f64a(3.402_823_466_385_289e38)]),
        ("demote", vec![f64a(3.402_823_669_209_385e38)]),
        ("demote", vec![f64a(1.0e-46)]),
        ("promote", vec![f32a(f32::MIN_POSITIVE / 4.0)]),
        ("cvtu64", vec![i64a(-1)]),
        ("cvtu64", vec![i64a(0x0020_0000_0000_0001)]),
        ("cvtu64f32", vec![i64a(-1)]),
        ("cvtu64f32", vec![i64a(0x0000_0000_0100_0001)]),
        ("cvts32f32", vec![i(16_777_217)]),
        ("fma_like", vec![f64a(0.1), f64a(10.0), f64a(-1.0)]),
        ("fma_like", vec![f64a(1.000_000_000_000_000_2), f64a(1.000_000_000_000_000_2), f64a(-1.0)]),
        ("eqnan", vec![f64a(f64::NAN)]),
        ("ltf", vec![f64a(f64::NAN), f64a(1.0)]),
    ];
    let (traps, diffs) = diff_each(&exe, &wasm, &calls);
    eprintln!("{} calls, {traps} traps compared", calls.len());
    assert!(traps >= 10, "the interesting traps happened: {traps}");
    assert!(diffs.is_empty(), "different:\n  {}", diffs.join("\n  "));
}

const MEM_USER: &str = r#"
  (type $v (func (result i32)))
  (type $w (func (param i32) (result i32)))
  (table 4 funcref)
  (elem (i32.const 1) $one)
  (func $one (result i32) (i32.const 1))
  (data $p "passive-bytes")
  (func (export "ld") (param i32) (result i32) (i32.load (local.get 0)))
  (func (export "ldoff") (param i32) (result i32) (i32.load offset=4294967295 (local.get 0)))
  (func (export "ld64") (param i32) (result i64) (i64.load (local.get 0)))
  (func (export "ld8") (param i32) (result i32) (i32.load8_u offset=65535 (local.get 0)))
  (func (export "st") (param i32 i32) (i32.store (local.get 0) (local.get 1)))
  (func (export "st16") (param i32) (i32.store16 offset=2 (local.get 0) (i32.const 7)))
  (func (export "fill") (param i32 i32 i32) (memory.fill (local.get 0) (local.get 1) (local.get 2)))
  (func (export "copy") (param i32 i32 i32) (memory.copy (local.get 0) (local.get 1) (local.get 2)))
  (func (export "init") (param i32 i32 i32) (memory.init $p (local.get 0) (local.get 1) (local.get 2)))
  (func (export "dropinit") (param i32 i32 i32) (data.drop $p) (memory.init $p (local.get 0) (local.get 1) (local.get 2)))
  (func (export "ci") (param i32) (result i32) (call_indirect (type $v) (local.get 0)))
  (func (export "cibad") (param i32) (result i32) (call_indirect (type $w) (i32.const 0) (local.get 0)))
  (func (export "growld") (param i32) (result i32) (drop (memory.grow (i32.const 1))) (i32.load (local.get 0)))"#;

/// Out-of-bounds loads and stores (with and without the u32 offset carry), bulk memory at the edge,
/// memory.init after data.drop, call_indirect to null / wrong type / past the table: same traps.
#[test]
fn probe_native_memory_and_table_traps_match_wasmi() {
    let Some(tc) = toolchain() else { return };
    let wasm = module(&Wat { user: MEM_USER, ..Wat::default() });
    let exe = build(&tc, &wasm, "mem");
    let calls: Vec<(&str, Vec<Arg>)> = vec![
        ("ld", vec![i(65532)]),
        ("ld", vec![i(65533)]),
        ("ld", vec![i(-1)]),
        ("ldoff", vec![i(0)]),
        ("ldoff", vec![i(1)]),
        ("ld64", vec![i(65528)]),
        ("ld64", vec![i(65529)]),
        ("ld8", vec![i(0)]),
        ("ld8", vec![i(1)]),
        ("st", vec![i(65533), i(1)]),
        ("st16", vec![i(65532)]),
        ("st16", vec![i(65533)]),
        ("fill", vec![i(65536), i(1), i(0)]),
        ("fill", vec![i(65537), i(1), i(0)]),
        ("fill", vec![i(65535), i(1), i(2)]),
        ("fill", vec![i(0), i(1), i(-1)]),
        ("copy", vec![i(65536), i(0), i(0)]),
        ("copy", vec![i(0), i(65530), i(7)]),
        ("copy", vec![i(65530), i(0), i(7)]),
        ("copy", vec![i(1024), i(1020), i(64)]),
        ("init", vec![i(2048), i(0), i(13)]),
        ("init", vec![i(2048), i(0), i(14)]),
        ("init", vec![i(2048), i(13), i(0)]),
        ("init", vec![i(2048), i(14), i(0)]),
        ("dropinit", vec![i(2048), i(0), i(0)]),
        ("dropinit", vec![i(2048), i(0), i(1)]),
        ("ci", vec![i(1)]),
        ("ci", vec![i(0)]),
        ("ci", vec![i(4)]),
        ("ci", vec![i(-1)]),
        ("cibad", vec![i(1)]),
        ("growld", vec![i(65536)]),
        ("growld", vec![i(131_068)]),
        ("growld", vec![i(131_069)]),
    ];
    let (traps, diffs) = diff_each(&exe, &wasm, &calls);
    eprintln!("{} calls, {traps} traps compared", calls.len());
    assert!(traps >= 15, "{traps}");
    assert!(diffs.is_empty(), "different:\n  {}", diffs.join("\n  "));
}

// ---------------------------------------------------------------- 13. host calls from hand-made wasm (held)

const HOST_USER: &str = r#"
  (import "host:log@1" "write" (func $write (param i32 i32 i32 i32)))
  (global $h (mut i32) (i32.const 0))
  (data (i32.const 2048) "hello\ff\fe")
  (func (export "w") (param i32 i32 i32) (call $write (global.get $h) (local.get 0) (local.get 1) (local.get 2)))
  (func (export "wh") (param i32 i32 i32 i32) (call $write (local.get 0) (local.get 1) (local.get 2) (local.get 3)))
  (func (export "handle") (result i32) (global.get $h))"#;

/// Raw arguments a typed program cannot produce: reserved low memory, wrap-around regions, the
/// payload cap, invalid UTF-8, non-canonical u8, forged and zero handles: the same trap lines.
#[test]
fn probe_native_hostile_host_call_arguments_match_wasmi() {
    let Some(tc) = toolchain() else { return };
    let wasm = module(&Wat { needs: &["host:log@1"], user: HOST_USER, init_body: "(global.set $h (local.get 0))", ..Wat::default() });
    let exe = build(&tc, &wasm, "host");
    let r = assert_same(&exe, &wasm, &script(&[("handle", vec![]), ("w", vec![i(2), i(2048), i(5)])]));
    assert!(r.iter().any(|l| l == "log 2 hello"), "{r:?}");
    let h = r.iter().find_map(|l| l.strip_prefix("ret handle i32:")).unwrap().parse::<i32>().unwrap();
    let calls: Vec<(&str, Vec<Arg>)> = vec![
        ("w", vec![i(2), i(16), i(5)]),
        ("w", vec![i(2), i(1023), i(1)]),
        ("w", vec![i(2), i(0), i(0)]),
        ("w", vec![i(2), i(65535), i(2)]),
        ("w", vec![i(2), i(-1), i(2)]),
        ("w", vec![i(2), i(2048), i(-1)]),
        ("w", vec![i(2), i(2048), i(70_000)]),
        ("w", vec![i(2), i(2048), i(7)]),
        ("w", vec![i(256), i(2048), i(5)]),
        ("w", vec![i(-1), i(2048), i(5)]),
        ("w", vec![i(9), i(2048), i(5)]),
        ("wh", vec![i(0), i(2), i(2048), i(5)]),
        ("wh", vec![i(h ^ 1), i(2), i(2048), i(5)]),
        ("wh", vec![i(h.wrapping_add(1 << 16)), i(2), i(2048), i(5)]),
        ("wh", vec![i(h), i(2), i(2048), i(5)]),
    ];
    let (traps, diffs) = diff_each(&exe, &wasm, &calls);
    eprintln!("{} calls, {traps} traps compared", calls.len());
    assert!(traps >= 9, "{traps}");
    assert!(diffs.is_empty(), "different:\n  {}", diffs.join("\n  "));
}

// ---------------------------------------------------------------- 14. glue generation (held)

/// Nothing of the module's free text reaches the C compiler: hostile export and import names, an
/// import the host does not provide, an import outside `needs`, a signature that differs from the
/// IDL, the callback-taking `watch`, too many needs, non-numeric export names are refused before
/// any C is written.
#[test]
fn probe_native_hostile_names_and_imports_are_refused_before_c() {
    let Some(tc) = toolchain() else { return };
    let long = "a".repeat(97);
    let cases: Vec<(String, Vec<u8>)> = vec![
        ("export with a quote".into(), module(&Wat { user: r#"(func (export "x\"); system(\"id\"); //") (result i32) (i32.const 0))"#, ..Wat::default() })),
        ("export with a newline".into(), module(&Wat { user: "(func (export \"a\\0a#include </etc/passwd>\") (result i32) (i32.const 0))", ..Wat::default() })),
        ("export with non-ASCII".into(), module(&Wat { user: "(func (export \"\u{0105}\") (result i32) (i32.const 0))", ..Wat::default() })),
        ("97-byte export name".into(), module(&Wat { user: &format!("(func (export \"{long}\") (result i32) (i32.const 0))"), ..Wat::default() })),
        ("hostile import module".into(), module(&Wat { needs: &["host:log@1"], user: r#"(import "host:log@1\"; int x = (" "write" (func (param i32 i32 i32 i32)))"#, ..Wat::default() })),
        ("import not in the interface".into(), module(&Wat { needs: &["host:log@1"], user: r#"(import "host:log@1" "system" (func (param i32 i32 i32 i32)))"#, ..Wat::default() })),
        ("import outside needs".into(), module(&Wat { needs: &["host:log@1"], user: r#"(import "host:state@1" "open" (func (param i32 i32 i32) (result i32 i32)))"#, ..Wat::default() })),
        ("import from env".into(), module(&Wat { user: r#"(import "env" "system" (func (param i32) (result i32)))"#, ..Wat::default() })),
        ("signature differs from the IDL".into(), module(&Wat { needs: &["host:log@1"], user: r#"(import "host:log@1" "write" (func (param i32 i32 i32)))"#, ..Wat::default() })),
        ("non-function import".into(), module(&Wat { user: r#"(import "env" "g" (global i32))"#, ..Wat::default() })),
    ];
    let mut built = Vec::new();
    for (what, wasm) in &cases {
        let c = scratch("names");
        match build_exe(&tc, wasm, &opts(&c)) {
            Ok(_) => built.push(what.clone()),
            Err(e) => {
                eprintln!("  {what}: refused: {}", e.lines().next().unwrap_or(""));
                assert!(!e.contains("cc failed") && !e.contains("w2c2 failed"), "{what}: refused only by the C compiler: {e}");
            }
        }
        let _ = std::fs::remove_dir_all(&c);
    }
    assert!(built.is_empty(), "built: {built:?}");
}

/// The same host function imported twice: wasmi refuses it with a reason (`reject OXS-E0408`); the
/// native check lets it through and the glue emits two C functions with the same name, so the build
/// fails only in the C compiler (fail-closed by accident, with a C error instead of a reason).
#[test]
fn r_native_duplicate_import_is_handled_like_wasmi() {
    let Some(tc) = toolchain() else { return };
    let user = r#"
  (import "host:log@1" "write" (func $a (param i32 i32 i32 i32)))
  (import "host:log@1" "write" (func $b (param i32 i32 i32 i32)))
  (global $h (mut i32) (i32.const 0))
  (data (i32.const 2048) "hi")
  (func (export "w") (call $a (global.get $h) (i32.const 2) (i32.const 2048) (i32.const 2)) (call $b (global.get $h) (i32.const 2) (i32.const 2048) (i32.const 2)))"#;
    let wasm = module(&Wat { needs: &["host:log@1"], user, init_body: "(global.set $h (local.get 0))", ..Wat::default() });
    let s = script(&[("w", vec![])]);
    let r = reference(&wasm, &s);
    let c = scratch("dup");
    let b = build_exe(&tc, &wasm, &opts(&c));
    let outcome = match &b {
        Ok(exe) => Ok(run_native(&exe.path, &s).unwrap().lines),
        Err(e) => Err(e.lines().take(2).collect::<Vec<_>>().join(" / ")),
    };
    let _ = std::fs::remove_dir_all(&c);
    eprintln!("wasmi: {r:?}\nnative: {outcome:?}");
    match outcome {
        Ok(n) => assert_eq!(r, n),
        Err(e) => assert!(r.iter().any(|l| l.starts_with("reject")) && !e.contains("cc failed"), "wasmi {r:?} / native build: {e}"),
    }
}

/// `bench` mode: a module refused before it runs (initial memory above `--max-pages`) exits 3, the
/// code documented as "the module needs a host interface this driver does not provide", and the
/// `reject` line is never printed.
#[test]
fn r_native_bench_reports_a_reject_as_a_reject() {
    let Some(tc) = toolchain() else { return };
    let wasm = module(&Wat { user: CLI_USER, pages: 4, ..Wat::default() });
    let exe = build(&tc, &wasm, "benchrej");
    let (code, out, err) = exe_run(&exe, &["bench", "--max-pages", "2", "id", "1", "0", "1", "1"]);
    eprintln!("exit {code:?} stdout {out:?} stderr {err:?}");
    assert!(code != Some(3) && out.contains("reject OXS-E0409"), "bench reject: exit {code:?}, stdout {out:?}");
}
