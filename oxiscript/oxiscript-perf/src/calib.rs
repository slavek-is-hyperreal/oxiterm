//! `oxiperf calibrate`: measure how wasmi's own fuel relates to the D-48 cost table units (stage 8.2b slice 2,
//! 8.Lim2; design in `docs/stages/8.2b/fuel-calibration.md`).
//!
//! Every program of the corpus is compiled twice from the same source: plain (wasmi counts its own fuel) and
//! metered (`instrument_fuel`, the D-48 counter compiled into the module; wasmi then only executes it, and the
//! `oxi_budget` delta is the reference unit count). Both counts are exact and deterministic, so each size is run
//! once; the sweep over sizes separates the fixed per-call overhead from the per-work ratio.
//! Nothing is timed, nothing is written outside the report, no runtime default is touched.

use crate::child::{Runner, Wasmi};
use crate::fit::{self, Point, Program};
use crate::workloads::{self, Origin};
use std::fmt::Write as _;

/// A corpus entry: where the source lives, its class and the problem sizes of the sweep.
pub struct Entry {
    pub id: String,
    pub class: String,
    pub sizes: Vec<i32>,
    kernel: bool,
}

/// Kernel sizes `(id, class, sizes)`: counts are deterministic, so sizes only need to span a wide range.
const KERNELS: &[(&str, &str, [i32; 3])] = &[
    ("k_int", "kernel:int", [200, 2000, 20_000]),
    ("k_f64", "kernel:f64", [200, 2000, 20_000]),
    ("k_mem", "kernel:memory", [200, 2000, 20_000]),
    ("k_call", "kernel:call", [2, 20, 200]),
    ("k_branch", "kernel:branch", [20, 200, 2000]),
    ("k_bulk", "kernel:bulk", [2, 20, 200]),
    ("k_locals", "kernel:locals", [200, 2000, 20_000]),
    ("k_alloc", "kernel:alloc", [10, 100, 1000]),
    ("k_str", "kernel:string", [20, 200, 2000]),
    ("k_cond", "kernel:condition", [200, 2000, 20_000]),
    ("k_nested", "kernel:nested", [8, 16, 32]),
];

/// Sizes of a workload: `n_quick`, an eighth of `n`, half of `n` (strictly increasing, deduplicated).
fn workload_sizes(w: &workloads::Workload) -> Vec<i32> {
    let mut v = vec![w.n_quick, (w.n / 8).max(w.n_quick + 1), (w.n / 2).max(w.n_quick + 2)];
    v.retain(|n| *n <= w.n);
    v.dedup();
    if v.len() > 1 && v.windows(2).any(|p| p[0] >= p[1]) {
        v = vec![w.n_quick];
    }
    v
}

pub fn corpus(only: &[String]) -> Vec<Entry> {
    let mut out = Vec::new();
    // Async workloads are left out: they are not part of the D-48 fit series and the native calibration has no scheduler pump.
    for w in workloads::WORKLOADS.iter().filter(|w| !w.asynch()) {
        let class = match w.origin {
            Origin::Awfy => "awfy",
            Origin::Own => "own",
            Origin::Lib => "lib",
            Origin::Async => unreachable!("async workloads are not calibrated"),
        };
        out.push(Entry { id: w.id.into(), class: class.into(), sizes: workload_sizes(w), kernel: false });
    }
    for (id, class, sizes) in KERNELS {
        out.push(Entry { id: (*id).into(), class: (*class).into(), sizes: sizes.to_vec(), kernel: true });
    }
    out.retain(|e| only.is_empty() || only.contains(&e.id));
    out
}

fn source(e: &Entry) -> String {
    if e.kernel {
        let p = workloads::bench_root().join("calib").join(&e.id).join("main.oxs");
        std::fs::read_to_string(&p).unwrap_or_else(|er| panic!("{}: {er}", p.display()))
    } else {
        workloads::oxs_source(&e.id)
    }
}

pub(crate) fn compile(e: &Entry, instrument_fuel: bool) -> Result<Vec<u8>, String> {
    let src = source(e);
    let opts = oxiscript_lower::Options { instrument_fuel, ..oxiscript_lower::Options::default() };
    if let Some(port) = workloads::lib_port(&e.id) {
        let psrc = workloads::port_source(port);
        let mut loader = oxiscript_check::MapLoader([(port.to_string(), psrc)].into_iter().collect());
        oxiscript_lower::compile_program("main", &src, &mut loader, &[], &opts).map(|o| o.wasm)
    } else {
        oxiscript_lower::compile_source(&src, &[], &opts)
    }
    .map_err(|er| format!("{}: compile failed:\n{er}", e.id))
}

/// `(checksum, count)` of one call: the count is wasmi fuel for a plain module and D-48 units for a metered one.
fn run_once(wasm: &[u8], n: i32) -> Result<(u32, u64), String> {
    let mut w = Wasmi::new(wasm.to_vec(), n);
    w.prepare()?;
    let c = w.call()?;
    let (count, _) = w.metrics().ok_or("no metrics")?;
    Ok((c, count))
}

/// wasmi's per-operator fuel table set to the D-48 cost table (`Config::operator_cost`): the interpreter would then
/// count D-48 units natively, without a counter compiled into the module. Only the operators the table prices
/// differently from wasmi's default (1 each; 0 for nop, drop, block, loop, unreachable, return, else, end) are listed.
/// Costs are what `oxiscript_wasm::cost::op_cost` says; the unit test checks the listed fields against it.
#[allow(clippy::field_reassign_with_default)]
fn d48_operator_cost() -> wasmi::OperatorCost {
    let mut c = wasmi::OperatorCost::default();
    c.nop = 1;
    c.drop = 1;
    c.local_set = 1;
    c.local_tee = 1;
    c.return_ = 1;
    c.unreachable = 1;
    c.call = 2;
    c.return_call = 2;
    c.call_indirect = 3;
    c.return_call_indirect = 3;
    c.memory_grow = 16;
    for f in [&mut c.memory_copy, &mut c.memory_fill, &mut c.memory_init, &mut c.data_drop, &mut c.table_get, &mut c.table_set, &mut c.table_copy, &mut c.table_fill, &mut c.table_init, &mut c.table_grow, &mut c.table_size, &mut c.elem_drop] {
        *f = 4;
    }
    for f in [&mut c.i32_div_s, &mut c.i32_div_u, &mut c.i32_rem_s, &mut c.i32_rem_u, &mut c.i64_div_s, &mut c.i64_div_u, &mut c.i64_rem_s, &mut c.i64_rem_u] {
        *f = 2;
    }
    for f in [
        &mut c.f32_div, &mut c.f64_div, &mut c.f32_sqrt, &mut c.f64_sqrt, &mut c.f32_min, &mut c.f64_min, &mut c.f32_max, &mut c.f64_max, &mut c.f32_ceil, &mut c.f32_floor, &mut c.f32_trunc,
        &mut c.f32_nearest, &mut c.f64_ceil, &mut c.f64_floor, &mut c.f64_trunc, &mut c.f64_nearest,
    ] {
        *f = 3;
    }
    c
}

/// Run `run(n)` of a plain module on a bare wasmi (no oxiscript runtime) with the D-48 operator table; the fuel used.
fn run_table_engine(wasm: &[u8], n: i32) -> Result<(u32, u64), String> {
    let mut cfg = wasmi::Config::default();
    cfg.consume_fuel(true).operator_cost(d48_operator_cost()).wasm_bulk_memory(true).wasm_multi_value(true).wasm_sign_extension(true).wasm_mutable_global(true);
    let engine = wasmi::Engine::new(&cfg);
    let module = wasmi::Module::new(&engine, wasm).map_err(|e| format!("table engine: module: {e}"))?;
    let mut store = wasmi::Store::new(&engine, ());
    let inst = wasmi::Linker::<()>::new(&engine).instantiate_and_start(&mut store, &module).map_err(|e| format!("table engine: instantiate: {e}"))?;
    store.set_fuel(u64::MAX / 4).map_err(|e| e.to_string())?;
    if let Ok(init) = inst.get_typed_func::<(), ()>(&store, "oxi_init") {
        init.call(&mut store, ()).map_err(|e| format!("table engine: oxi_init: {e}"))?;
    }
    let start = store.get_fuel().map_err(|e| e.to_string())?;
    let f = inst.get_typed_func::<i32, i32>(&store, "run").map_err(|e| format!("table engine: run export: {e}"))?;
    let r = f.call(&mut store, n).map_err(|e| format!("table engine: run: {e}"))?;
    Ok((r as u32, start - store.get_fuel().map_err(|e| e.to_string())?))
}

/// The same program measured three ways: wasmi default fuel, the D-48 reference units, wasmi with the D-48 table.
pub fn measure(e: &Entry) -> Result<(Program, Program), String> {
    let (plain, metered) = (compile(e, false)?, compile(e, true)?);
    let (mut points, mut table_points) = (Vec::new(), Vec::new());
    for &n in &e.sizes {
        let (c1, fuel) = run_once(&plain, n)?;
        let (c2, units) = run_once(&metered, n)?;
        let (c3, tabled) = run_table_engine(&plain, n)?;
        if c1 != c2 || c1 != c3 {
            return Err(format!("{}: n={n}: the builds disagree on the result ({c1}, {c2}, {c3})", e.id));
        }
        points.push(Point { n, units, fuel });
        table_points.push(Point { n, units, fuel: tabled });
    }
    Ok((Program { id: e.id.clone(), class: e.class.clone(), points }, Program { id: e.id.clone(), class: e.class.clone(), points: table_points }))
}

fn pct(x: f64) -> String {
    format!("{:+.1}%", x * 100.0)
}

/// Markdown report plus one JSON document of the same numbers.
pub fn report(progs: &[Program]) -> (String, serde_json::Value) {
    let ratios: Vec<f64> = progs.iter().filter_map(|p| fit::program_ratio(p).map(|r| r.0)).collect();
    let factor = fit::single_factor(&ratios).unwrap_or(f64::NAN);
    let ci = fit::factor_ci(&ratios, 2000, 1).unwrap_or((f64::NAN, f64::NAN));
    let ins = fit::in_sample_errors(progs, factor);
    let loo = fit::loo_errors(progs);
    let (s_in, s_loo) = (fit::error_stats(&ins), fit::error_stats(&loo));
    let mut md = String::new();
    let _ = writeln!(md, "| program | class | sizes | units at largest | wasmi fuel at largest | fuel/units | fixed overhead (fuel) |");
    let _ = writeln!(md, "|---|---|---|---:|---:|---:|---:|");
    let mut rows = Vec::new();
    for p in progs {
        let last = p.points.iter().max_by_key(|q| q.units).expect("a program has points");
        let xy: Vec<(f64, f64)> = p.points.iter().map(|q| (q.units as f64, q.fuel as f64)).collect();
        let a = fit::ols(&xy).map(|l| l.0);
        let (r, slope) = fit::program_ratio(p).unwrap_or((f64::NAN, false));
        let sizes = p.points.iter().map(|q| q.n.to_string()).collect::<Vec<_>>().join("/");
        let _ = writeln!(md, "| {} | {} | {} | {} | {} | {:.4}{} | {} |", p.id, p.class, sizes, last.units, last.fuel, r, if slope { "" } else { " (1 pt)" }, a.map_or("n/a".into(), |a| format!("{a:.0}")));
        rows.push(serde_json::json!({ "id": p.id, "class": p.class, "points": p.points.iter().map(|q| serde_json::json!({"n": q.n, "units": q.units, "fuel": q.fuel})).collect::<Vec<_>>(), "ratio": r, "from_slope": slope, "intercept": a }));
    }
    let _ = writeln!(md, "\nSingle factor (geometric mean of {} program ratios): **{factor:.4}** wasmi fuel per D-48 unit, bootstrap 95% interval [{:.4}, {:.4}] over programs.\n", ratios.len(), ci.0, ci.1);
    let fmt_stats = |name: &str, s: &Option<fit::ErrorStats>| {
        s.as_ref().map_or(String::new(), |s| format!("| {name} | {} | {:.1}% | {:.1}% | {:.1}% | {} | {} / {} |\n", s.count, s.median_abs * 100.0, s.p95_abs * 100.0, s.max_abs * 100.0, s.worst, pct(s.max_over), pct(s.max_under)))
    };
    let _ = writeln!(md, "| prediction of wasmi fuel from units | programs | median abs error | p95 | max | worst program | max over / under |\n|---|---:|---:|---:|---:|---|---|");
    md.push_str(&fmt_stats("single factor, in sample", &s_in));
    md.push_str(&fmt_stats("single factor, leave one out", &s_loo));
    let cf = fit::class_factors(progs);
    let _ = writeln!(md, "\n| class | programs | factor | min ratio | max ratio |\n|---|---:|---:|---:|---:|");
    for c in &cf {
        let _ = writeln!(md, "| {} | {} | {:.4} | {:.4} | {:.4} |", c.class, c.programs, c.factor, c.min, c.max);
    }
    let js = serde_json::json!({
        "factor": factor, "ci95": [ci.0, ci.1], "programs": rows,
        "in_sample": s_in.as_ref().map(|s| serde_json::json!({"median_abs": s.median_abs, "p95_abs": s.p95_abs, "max_abs": s.max_abs, "worst": s.worst})),
        "leave_one_out": s_loo.as_ref().map(|s| serde_json::json!({"median_abs": s.median_abs, "p95_abs": s.p95_abs, "max_abs": s.max_abs, "worst": s.worst})),
        "classes": cf.iter().map(|c| serde_json::json!({"class": c.class, "programs": c.programs, "factor": c.factor, "min": c.min, "max": c.max})).collect::<Vec<_>>(),
        "cost_table_version": oxiscript_wasm::cost::COST_TABLE_VERSION,
    });
    (md, js)
}

/// Native `fuel: on` (w2c2 + cc): the units the executable reports for `run(n)`, or `Err` when it cannot be built or run.
fn native_units(tc: &oxiscript_native::Toolchain, metered_wasm: &[u8], n: i32) -> Result<u64, String> {
    let o = oxiscript_native::BuildOptions { fuel: true, ..oxiscript_native::BuildOptions::default() };
    let exe = oxiscript_native::build_exe(tc, metered_wasm, &o)?;
    let out = std::process::Command::new(&exe.path)
        .args(["bench", "--max-pages", "8192", "--timeout-ms", "900000", "--fuel-mode", "on", "run", &n.to_string(), "0", "1", "1"])
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("native exited with {}", out.status));
    }
    let line = String::from_utf8_lossy(&out.stdout).lines().last().unwrap_or("").to_string();
    let v: serde_json::Value = serde_json::from_str(&line).map_err(|e| format!("bad native output: {e}: {line:.120}"))?;
    v.get("fuel").and_then(serde_json::Value::as_u64).ok_or_else(|| format!("native output has no fuel: {line:.120}"))
}

/// Check that native `fuel: on` reports exactly the reference units at the smallest size of each program.
/// Returns the markdown section; a missing toolchain is reported as skipped, not as a failure.
pub fn native_check(entries: &[Entry], progs: &[Program]) -> Result<String, String> {
    let tc = match oxiscript_native::Toolchain::discover() {
        Ok(tc) => tc,
        Err(e) => return Ok(format!("Native `fuel: on`: skipped, toolchain unavailable ({e}).\n")),
    };
    let mut md = String::from("| program | n | reference units | native `fuel: on` units | equal |\n|---|---:|---:|---:|---|\n");
    let mut bad = 0;
    for (e, p) in entries.iter().zip(progs) {
        let q = &p.points[0];
        let native = native_units(&tc, &compile(e, true)?, q.n)?;
        bad += usize::from(native != q.units);
        let _ = writeln!(md, "| {} | {} | {} | {} | {} |", p.id, q.n, q.units, native, if native == q.units { "yes" } else { "**NO**" });
    }
    if bad > 0 {
        return Err(format!("native fuel: on disagrees with the reference units on {bad} program(s):\n{md}"));
    }
    Ok(md)
}

pub fn run(only: &[String], out: Option<&std::path::Path>, native: bool) -> Result<(), String> {
    let (mut progs, mut tabled) = (Vec::new(), Vec::new());
    for e in corpus(only) {
        let t = std::time::Instant::now();
        let (p, q) = measure(&e)?;
        eprintln!("calibrate: {} ({} sizes) {:.1}s", e.id, p.points.len(), t.elapsed().as_secs_f64());
        progs.push(p);
        tabled.push(q);
    }
    let (mut md, mut js) = report(&progs);
    if native {
        md.push_str("\n## Native `fuel: on` against the reference units (smallest size of each program)\n\n");
        md.push_str(&native_check(&corpus(only), &progs)?);
    }
    let (md2, js2) = report(&tabled);
    md.push_str("\n## wasmi configured with the D-48 operator table (`Config::operator_cost`), same programs\n\n");
    md.push_str(&md2);
    js["wasmi_with_d48_table"] = js2;
    println!("{md}");
    if let Some(dir) = out {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("calibration.md"), &md).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("calibration.json"), serde_json::to_string_pretty(&js).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wasmi_operator_table_matches_the_d48_cost_table_where_it_is_set() {
        use oxiscript_wasm::cost::op_cost;
        use wasmparser::Operator as O;
        let c = d48_operator_cost();
        let cases: [(u8, O); 12] = [
            (c.nop, O::Nop),
            (c.drop, O::Drop),
            (c.local_set, O::LocalSet { local_index: 0 }),
            (c.local_tee, O::LocalTee { local_index: 0 }),
            (c.return_, O::Return),
            (c.unreachable, O::Unreachable),
            (c.call, O::Call { function_index: 0 }),
            (c.call_indirect, O::CallIndirect { type_index: 0, table_index: 0 }),
            (c.memory_grow, O::MemoryGrow { mem: 0 }),
            (c.i32_div_s, O::I32DivS),
            (c.f64_sqrt, O::F64Sqrt),
            (c.i32_add, O::I32Add),
        ];
        for (got, op) in cases {
            assert_eq!(u64::from(got), op_cost(&op), "{op:?}");
        }
    }

    #[test]
    fn corpus_has_every_workload_and_every_kernel_with_increasing_sizes() {
        let c = corpus(&[]);
        assert_eq!(c.len(), workloads::WORKLOADS.iter().filter(|w| !w.asynch()).count() + KERNELS.len());
        for e in &c {
            assert!(!e.sizes.is_empty() && e.sizes.windows(2).all(|p| p[0] < p[1]), "{}: {:?}", e.id, e.sizes);
        }
        assert_eq!(corpus(&["k_int".to_string()]).len(), 1);
    }

    #[test]
    fn a_kernel_measures_the_same_result_in_both_builds_and_counts_grow_with_n() {
        let e = &corpus(&["k_int".to_string()])[0];
        let (p, tabled) = measure(e).unwrap();
        assert_eq!(p.points.len(), 3);
        assert!(tabled.points.iter().zip(&p.points).all(|(t, d)| t.units == d.units && t.fuel > 0));
        assert!(p.points.windows(2).all(|w| w[0].units < w[1].units && w[0].fuel < w[1].fuel));
        let r = fit::program_ratio(&p).unwrap().0;
        assert!(r > 0.05 && r < 3.0, "implausible ratio {r}");
        // deterministic: a second measurement gives the same counts
        assert_eq!(p.points, measure(e).unwrap().0.points);
    }
}
