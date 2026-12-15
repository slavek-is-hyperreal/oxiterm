//! `oxiperf calibrate-classes`: per-instruction-class calibration of wasmi fuel against D-48 units (stage 8.2b,
//! fuel calibration, slice 2: per-instruction-class calibration; design in `docs/stages/8.2b/fuel-calibration.md`).
//!
//! For each corpus program at a few sizes: wasmi's measured fuel and the reference units (as in `calib.rs`) plus a
//! block-entry profile (`profile.rs`: executed D-48 units per class, region entries, and wasmi's charging rule replayed).
//! Then: (1) the replay is checked against the measured fuel and against wasmi configured with the D-48 operator
//! table, exactly; (2) three models are fitted and compared leave-one-program-out: the single factor, per-class
//! weights, per-class plus the structural quantities. Nothing is timed; nothing changes at run time.

// Counts are far below 2^63, so the u64 -> i64 casts of the gap arithmetic cannot wrap.
#![allow(clippy::cast_possible_wrap, clippy::similar_names)]

use crate::calib::{self, Entry};
use crate::fit::{self, Row};
use crate::profile::{self, Summary, CLASSES, NC, REGIONS};
use std::fmt::Write as _;

/// Programs above this many units at a size are not profiled at that size (the profile run is slower than a plain run).
const PROFILE_CAP_UNITS: u64 = 2_000_000_000;

/// One profiled `(program, size)`.
pub struct Obs {
    pub id: String,
    pub class: String,
    pub n: i32,
    pub units: u64,
    pub fuel: u64,
    pub tabled: u64,
    pub s: Summary,
}

impl Obs {
    /// Units the meter charges that the profile does not see (bulk length part), never negative.
    pub fn dyn_units(&self) -> i64 {
        self.units as i64 - self.s.d48_static() as i64
    }
    /// Fuel wasmi charges that the replay does not predict (bulk length, rule gaps).
    pub fn replay_gap(&self) -> i64 {
        self.fuel as i64 - self.s.replay_wasmi as i64
    }
}

/// Feature names of the full model, and the column subsets of the three models.
fn feature_names() -> Vec<String> {
    let mut v: Vec<String> = CLASSES.iter().map(|c| format!("units:{c}")).collect();
    v.push("units:bulk_length".into());
    v.extend(REGIONS.iter().map(|r| format!("entries:{r}")));
    v.push("wasmi_tail".into());
    v.push("units:total".into());
    v.push("entries:total".into());
    v
}

fn features(o: &Obs) -> Vec<f64> {
    let mut v: Vec<f64> = o.s.class_units.iter().map(|u| *u as f64).collect();
    v.push(o.dyn_units().max(0) as f64);
    v.extend(o.s.entries.iter().map(|e| *e as f64));
    v.push(o.s.wasmi_tail as f64);
    v.push(o.units as f64);
    v.push(o.s.entries.iter().sum::<u64>() as f64);
    v
}

fn rows_with(obs: &[Obs], cols: &[usize]) -> Vec<Row> {
    obs.iter().map(|o| Row { id: o.id.clone(), fuel: o.fuel as f64, feats: { let f = features(o); cols.iter().map(|c| f[*c]).collect() } }).collect()
}

pub fn measure_one(e: &Entry) -> Result<Vec<Obs>, String> {
    let (prog, tabled) = calib::measure(e)?;
    let plain = calib::compile(e, false)?;
    let plan = profile::plan(&plain)?;
    let eligible: Vec<usize> = (0..prog.points.len()).filter(|&i| prog.points[i].units <= PROFILE_CAP_UNITS).collect();
    let mut chosen = Vec::new();
    if let (Some(&a), Some(&b)) = (eligible.first(), eligible.last()) {
        chosen.push(a);
        if b != a {
            chosen.push(b);
        }
    }
    let mut out = Vec::new();
    for i in chosen {
        let (p, t) = (&prog.points[i], &tabled.points[i]);
        let t0 = std::time::Instant::now();
        let (_, s) = profile::profile_run(&plain, &plan, p.n)?;
        eprintln!("  profile {} n={} ({} units) {:.1}s", e.id, p.n, p.units, t0.elapsed().as_secs_f64());
        out.push(Obs { id: e.id.clone(), class: e.class.clone(), n: p.n, units: p.units, fuel: p.fuel, tabled: t.fuel, s });
    }
    Ok(out)
}

fn stats_line(name: &str, s: Option<&fit::ErrorStats>) -> String {
    s.map_or(String::new(), |s| format!("| {name} | {} | {:.1}% | {:.1}% | {:.1}% | {} | {:+.1}% / {:+.1}% |\n", s.count, s.median_abs * 100.0, s.p95_abs * 100.0, s.max_abs * 100.0, s.worst, s.max_over * 100.0, s.max_under * 100.0))
}

pub fn report(obs: &[Obs]) -> (String, serde_json::Value) {
    let mut md = String::new();
    let largest: Vec<&Obs> = {
        let mut ids: Vec<&str> = Vec::new();
        for o in obs {
            if !ids.contains(&o.id.as_str()) {
                ids.push(&o.id);
            }
        }
        ids.iter().filter_map(|id| obs.iter().filter(|o| o.id == *id).max_by_key(|o| o.units)).collect()
    };

    // 1. exactness of the replay
    let _ = writeln!(md, "### Replay of wasmi's charging rule against the measurement (largest profiled size)\n");
    let _ = writeln!(md, "| program | n | D-48 units | class sum | bulk length | wasmi fuel | replay | gap | wasmi with D-48 table | replay (D-48 prices) | gap |\n|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|");
    let (mut exact_w, mut exact_d, mut exact_u) = (0, 0, 0);
    for o in &largest {
        let gd = o.tabled as i64 - o.s.replay_d48_regions as i64;
        exact_w += usize::from(o.replay_gap() == 0);
        exact_d += usize::from(gd == 0);
        exact_u += usize::from(o.dyn_units() == 0);
        let _ = writeln!(md, "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |", o.id, o.n, o.units, o.s.d48_static(), o.dyn_units(), o.fuel, o.s.replay_wasmi, o.replay_gap(), o.tabled, o.s.replay_d48_regions, gd);
    }
    let _ = writeln!(md, "\nExact (gap 0): wasmi fuel {exact_w} of {n}; wasmi with D-48 table {exact_d} of {n}; class sum equals units (no bulk length) {exact_u} of {n}.\n", n = largest.len());

    // 2. models
    let class_only: Vec<usize> = (0..=NC).collect(); // classes + bulk length
    let nf = feature_names().len();
    let compact = vec![nf - 2, nf - 1, nf - 3]; // total units, total region entries, wasmi tail
    let full: Vec<usize> = (0..nf - 2).collect();
    let models: Vec<(&str, Vec<usize>)> = vec![
        ("class units + bulk length (per-class)", class_only),
        ("per-class + region entries + wasmi tail (structural)", full),
        ("total units + total region entries + wasmi tail (3 features)", compact),
    ];
    // the single factor is a model on the total units: build it from a combined column
    let single_rows: Vec<Row> = obs.iter().map(|o| Row { id: o.id.clone(), fuel: o.fuel as f64, feats: vec![o.units as f64] }).collect();
    let mut stats: Vec<(String, Option<fit::ErrorStats>, Option<fit::ErrorStats>)> = Vec::new();
    {
        let refs: Vec<&Row> = single_rows.iter().collect();
        let w = fit::fit_relative(&refs);
        let ins = fit::error_stats(&fit::row_errors_in_sample(&single_rows, &w));
        let loo = fit::error_stats(&fit::row_errors_loo(&single_rows, &|t| fit::fit_relative(t)));
        let _ = writeln!(md, "Single factor on these rows (relative least squares): **{:.4}** wasmi fuel per D-48 unit.\n", w[0]);
        stats.push(("single factor".into(), ins, loo));
    }
    let mut weights_js = Vec::new();
    let mut weights_md = String::new();
    let names = feature_names();
    for (name, cols) in models {
        let rows = rows_with(obs, &cols);
        let refs: Vec<&Row> = rows.iter().collect();
        let w = fit::fit_relative(&refs);
        let ins = fit::error_stats(&fit::row_errors_in_sample(&rows, &w));
        let loo = fit::error_stats(&fit::row_errors_loo(&rows, &|t| fit::fit_relative(t)));
        let _ = writeln!(weights_md, "\nWeights of `{name}` (fuel per feature unit; a class weight of 1.00 means wasmi charges what D-48 does):\n\n| feature | weight |\n|---|---:|");
        for (c, wv) in cols.iter().zip(&w) {
            let _ = writeln!(weights_md, "| {} | {:.3} |", names[*c], wv);
        }
        weights_js.push(serde_json::json!({"model": name, "weights": cols.iter().zip(&w).map(|(c, wv)| serde_json::json!({"feature": names[*c], "weight": wv})).collect::<Vec<_>>()}));
        stats.push((name.to_string(), ins, loo));
    }
    let _ = writeln!(md, "### Prediction of wasmi fuel ({} programs, {} observations; error at each program's largest profiled size)\n", largest.len(), obs.len());
    let _ = writeln!(md, "| model | programs | median abs error | p95 | max | worst program | max over / under |\n|---|---:|---:|---:|---:|---|---|");
    for (n, ins, loo) in &stats {
        md.push_str(&stats_line(&format!("{n}, in sample"), ins.as_ref()));
        md.push_str(&stats_line(&format!("{n}, leave one program out"), loo.as_ref()));
    }
    md.push_str(&weights_md);

    // 3. where the fuel goes (shares of wasmi's fuel), per program
    let _ = writeln!(md, "\n### Where wasmi's fuel differs from the D-48 units (share of wasmi fuel, largest profiled size)\n");
    let _ = writeln!(md, "`price` = executed operators priced by wasmi minus by D-48 (calls 1 vs 2, return/nop/drop 0 vs 1, div/sqrt/bulk 1 vs 2-4); `entries` = the 1 each region site starts at, by kind; `tail` = operators charged at region entry but not executed; `other` = bulk length and unexplained.\n");
    let _ = writeln!(md, "| program | fuel/units | price | entries fn | entries loop | entries then+else | tail | other |\n|---|---:|---:|---:|---:|---:|---:|---:|");
    let mut shares: Vec<[f64; 6]> = Vec::new();
    for o in &largest {
        let f = o.fuel as f64;
        let exec_d48 = (o.s.d48_static() - o.s.class_units[NC - 1]) as f64;
        let price = o.s.wasmi_exec_ops as f64 - exec_d48;
        let e = &o.s.entries;
        let other = f - (o.s.replay_wasmi as f64) + (o.dyn_units() as f64) * 0.0;
        let sh = [price / f, e[0] as f64 / f, e[1] as f64 / f, (e[2] + e[3]) as f64 / f, o.s.wasmi_tail as f64 / f, other / f];
        let _ = writeln!(md, "| {} | {:.3} | {:+.1}% | {:.1}% | {:.1}% | {:.1}% | {:.1}% | {:+.1}% |", o.id, f / o.units as f64, sh[0] * 100.0, sh[1] * 100.0, sh[2] * 100.0, sh[3] * 100.0, sh[4] * 100.0, sh[5] * 100.0);
        shares.push(sh);
    }
    let med = |k: usize| crate::stats::median(&shares.iter().map(|s| s[k]).collect::<Vec<_>>()) * 100.0;
    let mx = |k: usize| shares.iter().map(|s| s[k]).fold(f64::MIN, f64::max) * 100.0;
    let _ = writeln!(md, "| **median** | | {:+.1}% | {:.1}% | {:.1}% | {:.1}% | {:.1}% | {:+.1}% |", med(0), med(1), med(2), med(3), med(4), med(5));
    let _ = writeln!(md, "| **max** | | {:+.1}% | {:.1}% | {:.1}% | {:.1}% | {:.1}% | {:+.1}% |", mx(0), mx(1), mx(2), mx(3), mx(4), mx(5));

    let js = serde_json::json!({
        "observations": obs.iter().map(|o| serde_json::json!({
            "id": o.id, "class": o.class, "n": o.n, "units": o.units, "fuel": o.fuel, "wasmi_d48_table_fuel": o.tabled,
            "class_units": CLASSES.iter().zip(o.s.class_units).map(|(c, u)| serde_json::json!({"class": c, "units": u})).collect::<Vec<_>>(),
            "entries": REGIONS.iter().zip(o.s.entries).map(|(c, u)| serde_json::json!({"region": c, "entries": u})).collect::<Vec<_>>(),
            "wasmi_tail": o.s.wasmi_tail, "wasmi_exec_ops": o.s.wasmi_exec_ops, "replay_wasmi": o.s.replay_wasmi, "replay_d48_regions": o.s.replay_d48_regions,
        })).collect::<Vec<_>>(),
        "models": weights_js,
        "errors": stats.iter().map(|(n, i, l)| serde_json::json!({"model": n,
            "in_sample": i.as_ref().map(|s| serde_json::json!({"median_abs": s.median_abs, "p95_abs": s.p95_abs, "max_abs": s.max_abs, "worst": s.worst})),
            "leave_one_out": l.as_ref().map(|s| serde_json::json!({"median_abs": s.median_abs, "p95_abs": s.p95_abs, "max_abs": s.max_abs, "worst": s.worst}))})).collect::<Vec<_>>(),
        "cost_table_version": oxiscript_wasm::cost::COST_TABLE_VERSION,
    });
    (md, js)
}

pub fn run(only: &[String], out: Option<&std::path::Path>) -> Result<(), String> {
    let mut obs = Vec::new();
    for e in calib::corpus(only) {
        let t = std::time::Instant::now();
        obs.extend(measure_one(&e)?);
        eprintln!("calibrate-classes: {} {:.1}s", e.id, t.elapsed().as_secs_f64());
    }
    let (md, js) = report(&obs);
    println!("{md}");
    if let Some(dir) = out {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("calibration-classes.md"), &md).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("calibration-classes.json"), serde_json::to_string_pretty(&js).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kernel_replay_equals_wasmi_fuel_and_the_class_sum_equals_the_reference_units() {
        let e = &calib::corpus(&["k_nested".to_string()])[0];
        let obs = measure_one(e).unwrap();
        assert!(!obs.is_empty());
        for o in &obs {
            assert_eq!(o.dyn_units(), 0, "class units of {} n={}", o.id, o.n);
            assert_eq!(o.replay_gap(), 0, "wasmi fuel replay of {} n={}", o.id, o.n);
            let gap = (o.tabled as f64 - o.s.replay_d48_regions as f64).abs() / o.tabled as f64;
            assert!(gap < 0.03, "D-48-table wasmi replay of {} n={} is off by {gap}", o.id, o.n);
        }
    }
}
