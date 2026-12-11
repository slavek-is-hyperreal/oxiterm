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
    for w in workloads::WORKLOADS {
        let class = match w.origin {
            Origin::Awfy => "awfy",
            Origin::Own => "own",
            Origin::Lib => "lib",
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

fn compile(e: &Entry, instrument_fuel: bool) -> Result<Vec<u8>, String> {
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

pub fn measure(e: &Entry) -> Result<Program, String> {
    let (plain, metered) = (compile(e, false)?, compile(e, true)?);
    let mut points = Vec::new();
    for &n in &e.sizes {
        let (c1, fuel) = run_once(&plain, n)?;
        let (c2, units) = run_once(&metered, n)?;
        if c1 != c2 {
            return Err(format!("{}: n={n}: the plain and the metered build disagree on the result ({c1} vs {c2})", e.id));
        }
        points.push(Point { n, units, fuel });
    }
    Ok(Program { id: e.id.clone(), class: e.class.clone(), points })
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

pub fn run(only: &[String], out: Option<&std::path::Path>) -> Result<(), String> {
    let mut progs = Vec::new();
    for e in corpus(only) {
        let t = std::time::Instant::now();
        let p = measure(&e)?;
        eprintln!("calibrate: {} ({} sizes) {:.1}s", e.id, p.points.len(), t.elapsed().as_secs_f64());
        progs.push(p);
    }
    let (md, js) = report(&progs);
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
    fn corpus_has_every_workload_and_every_kernel_with_increasing_sizes() {
        let c = corpus(&[]);
        assert_eq!(c.len(), workloads::WORKLOADS.len() + KERNELS.len());
        for e in &c {
            assert!(!e.sizes.is_empty() && e.sizes.windows(2).all(|p| p[0] < p[1]), "{}: {:?}", e.id, e.sizes);
        }
        assert_eq!(corpus(&["k_int".to_string()]).len(), 1);
    }

    #[test]
    fn a_kernel_measures_the_same_result_in_both_builds_and_counts_grow_with_n() {
        let e = &corpus(&["k_int".to_string()])[0];
        let p = measure(e).unwrap();
        assert_eq!(p.points.len(), 3);
        assert!(p.points.windows(2).all(|w| w[0].units < w[1].units && w[0].fuel < w[1].fuel));
        let r = fit::program_ratio(&p).unwrap().0;
        assert!(r > 0.05 && r < 3.0, "implausible ratio {r}");
        // deterministic: a second measurement gives the same counts
        assert_eq!(p.points, measure(e).unwrap().points);
    }
}
