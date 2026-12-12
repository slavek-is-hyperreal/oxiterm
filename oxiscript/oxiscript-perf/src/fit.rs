//! Fuel unit calibration (stage 8.2b slice 2 / 8.Lim2, D-48 / D-54): the pure fitting and error statistics.
//!
//! One measurement is a triple `(n, units, fuel)` of one program at one problem size: `units` are the D-48
//! cost table units (the reference counter: a metered module run on wasmi), `fuel` is what an engine counts
//! natively for the same program (wasmi's own fuel). Both are exact and deterministic, so nothing here
//! averages repeated runs; the statistics are over programs, not over repetitions.

use crate::stats;

/// One program at one problem size.
#[derive(Clone, Debug, PartialEq)]
pub struct Point {
    pub n: i32,
    pub units: u64,
    pub fuel: u64,
}

/// One corpus program: several sizes of the same source.
#[derive(Clone, Debug)]
pub struct Program {
    pub id: String,
    /// Corpus class (`kernel:int`, `awfy`, `lib`, ...): the unit of the per-class report.
    pub class: String,
    pub points: Vec<Point>,
}

/// Ordinary least squares `fuel = a + b * units`; `None` when fewer than two distinct x values.
pub fn ols(xy: &[(f64, f64)]) -> Option<(f64, f64)> {
    let n = xy.len() as f64;
    if xy.len() < 2 {
        return None;
    }
    let mx = xy.iter().map(|p| p.0).sum::<f64>() / n;
    let my = xy.iter().map(|p| p.1).sum::<f64>() / n;
    let sxx: f64 = xy.iter().map(|p| (p.0 - mx) * (p.0 - mx)).sum();
    if sxx <= 0.0 {
        return None;
    }
    let sxy: f64 = xy.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    let b = sxy / sxx;
    Some((my - b * mx, b))
}

/// The ratio `fuel / units` of one program: the slope of the size sweep (so a fixed per-call overhead does
/// not bias it) when there are two distinct sizes, else the ratio at the only point. The `bool` says which.
pub fn program_ratio(p: &Program) -> Option<(f64, bool)> {
    let xy: Vec<(f64, f64)> = p.points.iter().map(|q| (q.units as f64, q.fuel as f64)).collect();
    if let Some((_, b)) = ols(&xy) {
        if b > 0.0 {
            return Some((b, true));
        }
    }
    let last = p.points.iter().max_by_key(|q| q.units)?;
    (last.units > 0 && last.fuel > 0).then(|| (last.fuel as f64 / last.units as f64, false))
}

/// Geometric mean of the ratios: the single conversion factor (log-space, so a big program does not outvote
/// a small one). `None` for an empty list.
pub fn single_factor(ratios: &[f64]) -> Option<f64> {
    if ratios.is_empty() || ratios.iter().any(|r| r.is_nan() || *r <= 0.0) {
        return None;
    }
    Some(stats::geomean(ratios))
}

/// Signed relative error of a prediction: `(predicted - actual) / actual`.
pub fn rel_err(predicted: f64, actual: f64) -> f64 {
    (predicted - actual) / actual
}

/// Summary of absolute relative errors.
#[derive(Clone, Debug, PartialEq)]
pub struct ErrorStats {
    pub count: usize,
    pub median_abs: f64,
    pub p95_abs: f64,
    pub max_abs: f64,
    /// Largest signed errors (over / under prediction), for the "which direction is dangerous" question.
    pub max_over: f64,
    pub max_under: f64,
    pub worst: String,
}

/// Statistics of `(program id, signed relative error)` pairs. `None` when empty.
pub fn error_stats(errs: &[(String, f64)]) -> Option<ErrorStats> {
    if errs.is_empty() {
        return None;
    }
    let abs: Vec<f64> = errs.iter().map(|e| e.1.abs()).collect();
    let worst = errs.iter().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))?;
    Some(ErrorStats {
        count: errs.len(),
        median_abs: stats::median(&abs),
        p95_abs: stats::percentile(&abs, 95.0),
        max_abs: worst.1.abs(),
        max_over: errs.iter().map(|e| e.1).fold(f64::MIN, f64::max),
        max_under: errs.iter().map(|e| e.1).fold(f64::MAX, f64::min),
        worst: worst.0.clone(),
    })
}

/// Error of the single factor fitted on all programs, predicting each program's fuel at its largest size.
pub fn in_sample_errors(progs: &[Program], factor: f64) -> Vec<(String, f64)> {
    progs
        .iter()
        .filter_map(|p| {
            let last = p.points.iter().max_by_key(|q| q.units)?;
            (last.fuel > 0).then(|| (p.id.clone(), rel_err(factor * last.units as f64, last.fuel as f64)))
        })
        .collect()
}

/// Leave-one-out: each program is predicted with the factor fitted on all the others (honest out-of-sample).
pub fn loo_errors(progs: &[Program]) -> Vec<(String, f64)> {
    let ratios: Vec<Option<(f64, bool)>> = progs.iter().map(program_ratio).collect();
    let mut out = Vec::new();
    for (i, p) in progs.iter().enumerate() {
        let others: Vec<f64> = ratios.iter().enumerate().filter(|(j, _)| *j != i).filter_map(|(_, r)| r.map(|x| x.0)).collect();
        let (Some(f), Some(last)) = (single_factor(&others), p.points.iter().max_by_key(|q| q.units)) else { continue };
        if last.fuel > 0 {
            out.push((p.id.clone(), rel_err(f * last.units as f64, last.fuel as f64)));
        }
    }
    out
}

/// Per-class geometric-mean factor with the class's ratio spread (min, max).
#[derive(Clone, Debug, PartialEq)]
pub struct ClassFactor {
    pub class: String,
    pub programs: usize,
    pub factor: f64,
    pub min: f64,
    pub max: f64,
}

pub fn class_factors(progs: &[Program]) -> Vec<ClassFactor> {
    let mut classes: Vec<String> = progs.iter().map(|p| p.class.clone()).collect();
    classes.sort();
    classes.dedup();
    classes
        .into_iter()
        .filter_map(|c| {
            let r: Vec<f64> = progs.iter().filter(|p| p.class == c).filter_map(|p| program_ratio(p).map(|x| x.0)).collect();
            let factor = single_factor(&r)?;
            Some(ClassFactor { class: c, programs: r.len(), factor, min: r.iter().copied().fold(f64::MAX, f64::min), max: r.iter().copied().fold(f64::MIN, f64::max) })
        })
        .collect()
}

/// Bootstrap interval (seeded, deterministic) of the single factor over programs: `(lo, hi)` at 95%.
pub fn factor_ci(ratios: &[f64], resamples: usize, seed: u64) -> Option<(f64, f64)> {
    if ratios.is_empty() {
        return None;
    }
    let mut rng = stats::Rng::new(seed);
    let mut fs = Vec::with_capacity(resamples);
    for _ in 0..resamples {
        let s: Vec<f64> = (0..ratios.len()).map(|_| ratios[rng.below(ratios.len())]).collect();
        fs.push(single_factor(&s)?);
    }
    Some((stats::percentile(&fs, 2.5), stats::percentile(&fs, 97.5)))
}


// ---- multi-feature models (stage 8.2b fuel calibration, slice 2: per-instruction-class calibration) ----

/// One observation of a multi-feature model: a program at one size, its engine fuel and its feature vector
/// (executed D-48 units per class, region entries, ...). Several rows may share a program id.
#[derive(Clone, Debug)]
pub struct Row {
    pub id: String,
    pub fuel: f64,
    pub feats: Vec<f64>,
}

/// Solve the normal equations `m x = v` (symmetric, small) by Gaussian elimination with partial pivoting.
fn solve(mut m: Vec<Vec<f64>>, mut v: Vec<f64>) -> Option<Vec<f64>> {
    let n = v.len();
    for c in 0..n {
        let p = (c..n).max_by(|a, b| m[*a][c].abs().total_cmp(&m[*b][c].abs()))?;
        if m[p][c].abs() < 1e-14 {
            return None;
        }
        m.swap(c, p);
        v.swap(c, p);
        for r in c + 1..n {
            let f = m[r][c] / m[c][c];
            for k in c..n {
                m[r][k] -= f * m[c][k];
            }
            v[r] -= f * v[c];
        }
    }
    let mut x = vec![0.0; n];
    for r in (0..n).rev() {
        let s: f64 = (r + 1..n).map(|k| m[r][k] * x[k]).sum();
        x[r] = (v[r] - s) / m[r][r];
    }
    Some(x)
}

/// Unconstrained least squares restricted to the columns `p` of `a`.
fn ls_on(a: &[Vec<f64>], b: &[f64], p: &[usize]) -> Vec<f64> {
    let k = p.len();
    let mut m = vec![vec![0.0; k]; k];
    let mut v = vec![0.0; k];
    for (row, bi) in a.iter().zip(b) {
        for (i, &ci) in p.iter().enumerate() {
            v[i] += row[ci] * bi;
            for (j, &cj) in p.iter().enumerate() {
                m[i][j] += row[ci] * row[cj];
            }
        }
    }
    for (i, row) in m.iter_mut().enumerate() {
        row[i] += 1e-12; // a rank-deficient pair of columns must not make the solve fail
    }
    solve(m, v).unwrap_or_else(|| vec![0.0; k])
}

/// Non-negative least squares `min |a x - b|, x >= 0` (Lawson and Hanson, 1974, active set). `a` is row-major.
/// Columns are scaled to unit norm internally, so features of very different magnitude are fine.
pub fn nnls(a: &[Vec<f64>], b: &[f64]) -> Vec<f64> {
    let n = a.first().map_or(0, Vec::len);
    let scale: Vec<f64> = (0..n).map(|j| a.iter().map(|r| r[j] * r[j]).sum::<f64>().sqrt()).map(|s| if s > 0.0 { s } else { 1.0 }).collect();
    let a: Vec<Vec<f64>> = a.iter().map(|r| r.iter().zip(&scale).map(|(x, s)| x / s).collect()).collect();
    let mut x = vec![0.0; n];
    let mut passive: Vec<usize> = Vec::new();
    for _ in 0..(3 * n + 10) {
        let resid: Vec<f64> = a.iter().zip(b).map(|(r, bi)| bi - r.iter().zip(&x).map(|(u, v)| u * v).sum::<f64>()).collect();
        let w: Vec<f64> = (0..n).map(|j| a.iter().zip(&resid).map(|(r, e)| r[j] * e).sum()).collect();
        let Some(t) = (0..n).filter(|j| !passive.contains(j)).max_by(|i, j| w[*i].total_cmp(&w[*j])) else { break };
        if w[t] <= 1e-10 {
            break;
        }
        passive.push(t);
        for _ in 0..(2 * n + 10) {
            let z = ls_on(&a, b, &passive);
            if z.iter().all(|v| *v > 0.0) {
                for (i, &c) in passive.iter().enumerate() {
                    x[c] = z[i];
                }
                break;
            }
            let alpha = passive.iter().enumerate().filter(|(i, _)| z[*i] <= 0.0).map(|(i, &c)| x[c] / (x[c] - z[i])).fold(f64::MAX, f64::min);
            for (i, &c) in passive.iter().enumerate() {
                x[c] += alpha * (z[i] - x[c]);
            }
            passive.retain(|&c| x[c] > 1e-12);
            for (c, xc) in x.iter_mut().enumerate() {
                if !passive.contains(&c) {
                    *xc = 0.0;
                }
            }
        }
    }
    x.iter().zip(&scale).map(|(v, s)| v / s).collect()
}

/// Fit `fuel = sum(w_i * feature_i)`, `w >= 0`, minimising the squared **relative** error (every row is divided
/// by its own fuel, so a large program does not outvote a small one).
pub fn fit_relative(rows: &[&Row]) -> Vec<f64> {
    let a: Vec<Vec<f64>> = rows.iter().map(|r| r.feats.iter().map(|f| f / r.fuel).collect()).collect();
    nnls(&a, &vec![1.0; rows.len()])
}

pub fn predict(w: &[f64], feats: &[f64]) -> f64 {
    w.iter().zip(feats).map(|(a, b)| a * b).sum()
}

/// Error of each program at its row with the most fuel, in sample (weights fitted on all rows).
pub fn row_errors_in_sample(rows: &[Row], w: &[f64]) -> Vec<(String, f64)> {
    largest_rows(rows).into_iter().map(|r| (r.id.clone(), rel_err(predict(w, &r.feats), r.fuel))).collect()
}

/// Leave-one-program-out: the weights are fitted on every row of the other programs (so no size of the held-out
/// program leaks in), then the held-out program's largest row is predicted. `fit` maps training rows to weights.
pub fn row_errors_loo(rows: &[Row], fit: &dyn Fn(&[&Row]) -> Vec<f64>) -> Vec<(String, f64)> {
    largest_rows(rows)
        .into_iter()
        .map(|held| {
            let train: Vec<&Row> = rows.iter().filter(|r| r.id != held.id).collect();
            let w = fit(&train);
            (held.id.clone(), rel_err(predict(&w, &held.feats), held.fuel))
        })
        .collect()
}

fn largest_rows(rows: &[Row]) -> Vec<&Row> {
    let mut ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    ids.dedup();
    let mut seen = std::collections::HashSet::new();
    ids.retain(|i| seen.insert(*i));
    ids.into_iter().filter_map(|id| rows.iter().filter(|r| r.id == id).max_by(|a, b| a.fuel.total_cmp(&b.fuel))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prog(id: &str, class: &str, a: f64, b: f64, ns: &[i32]) -> Program {
        // units = 1000 * n, fuel = a + b * units (exact synthetic engine)
        Program {
            id: id.into(),
            class: class.into(),
            points: ns.iter().map(|&n| Point { n, units: 1000 * n as u64, fuel: (a + b * 1000.0 * f64::from(n)).round() as u64 }).collect(),
        }
    }

    #[test]
    fn ols_recovers_a_line() {
        let (a, b) = ols(&[(1.0, 5.0), (2.0, 7.0), (4.0, 11.0)]).unwrap();
        assert!((a - 3.0).abs() < 1e-9 && (b - 2.0).abs() < 1e-9);
        assert!(ols(&[(1.0, 1.0)]).is_none());
        assert!(ols(&[(2.0, 1.0), (2.0, 3.0)]).is_none());
    }

    #[test]
    fn slope_ignores_fixed_overhead_but_single_point_cannot() {
        let p = prog("p", "c", 5000.0, 0.5, &[1, 10, 100]);
        let (r, from_slope) = program_ratio(&p).unwrap();
        assert!(from_slope && (r - 0.5).abs() < 1e-6);
        let one = prog("q", "c", 5000.0, 0.5, &[100]);
        let (r1, s1) = program_ratio(&one).unwrap();
        assert!(!s1 && r1 > 0.5, "the overhead biases a single point upwards");
    }

    #[test]
    fn single_factor_is_the_geometric_mean_and_rejects_bad_input() {
        assert!((single_factor(&[0.25, 1.0]).unwrap() - 0.5).abs() < 1e-12);
        assert!(single_factor(&[]).is_none());
        assert!(single_factor(&[1.0, 0.0]).is_none());
        assert!(single_factor(&[1.0, f64::NAN]).is_none());
    }

    #[test]
    fn error_stats_report_worst_program_and_direction() {
        let e = vec![("a".to_string(), 0.01), ("b".to_string(), -0.30), ("c".to_string(), 0.05), ("d".to_string(), 0.0)];
        let s = error_stats(&e).unwrap();
        assert_eq!(s.worst, "b");
        assert!((s.max_abs - 0.30).abs() < 1e-12 && (s.max_under + 0.30).abs() < 1e-12 && (s.max_over - 0.05).abs() < 1e-12);
        assert!((s.median_abs - 0.03).abs() < 1e-12);
        assert!(s.p95_abs > 0.05 && s.p95_abs <= 0.30);
        assert!(error_stats(&[]).is_none());
    }

    #[test]
    fn a_perfectly_proportional_engine_has_zero_error_even_leave_one_out() {
        let progs: Vec<Program> = (0..5).map(|i| prog(&format!("p{i}"), "c", 0.0, 0.62, &[2, 20])).collect();
        let f = single_factor(&progs.iter().filter_map(|p| program_ratio(p).map(|r| r.0)).collect::<Vec<_>>()).unwrap();
        assert!((f - 0.62).abs() < 1e-6);
        assert!(in_sample_errors(&progs, f).iter().all(|e| e.1.abs() < 1e-6));
        assert!(loo_errors(&progs).iter().all(|e| e.1.abs() < 1e-6));
    }

    #[test]
    fn loo_exposes_an_outlier_that_in_sample_hides_in_the_mean() {
        let mut progs: Vec<Program> = (0..6).map(|i| prog(&format!("p{i}"), "c", 0.0, 0.6, &[2, 20])).collect();
        progs.push(prog("odd", "c", 0.0, 1.2, &[2, 20]));
        let loo = loo_errors(&progs);
        let s = error_stats(&loo).unwrap();
        assert_eq!(s.worst, "odd");
        assert!((s.max_abs - 0.5).abs() < 0.01, "held out, `odd` is predicted with 0.6 instead of 1.2: {}", s.max_abs);
    }

    #[test]
    fn class_factors_split_by_class() {
        let progs = vec![prog("a", "x", 0.0, 0.5, &[1, 9]), prog("b", "x", 0.0, 0.5, &[1, 9]), prog("c", "y", 0.0, 2.0, &[1, 9])];
        let cf = class_factors(&progs);
        assert_eq!(cf.len(), 2);
        assert!((cf[0].factor - 0.5).abs() < 1e-6 && cf[0].programs == 2);
        assert!((cf[1].factor - 2.0).abs() < 1e-6);
    }

    #[test]
    fn bootstrap_interval_is_deterministic_and_brackets_the_factor() {
        let r = [0.5, 0.55, 0.6, 0.65, 0.7];
        let a = factor_ci(&r, 500, 7).unwrap();
        assert_eq!(a, factor_ci(&r, 500, 7).unwrap());
        let f = single_factor(&r).unwrap();
        assert!(a.0 <= f && f <= a.1);
        assert!(factor_ci(&[], 10, 1).is_none());
    }

    #[test]
    fn nnls_recovers_exact_nonnegative_weights_and_never_goes_negative() {
        let truth = [2.0, 0.0, 0.5];
        let a: Vec<Vec<f64>> = (1..30).map(|i| vec![f64::from(i), f64::from((i * i) % 7), 1000.0 * f64::from(i % 5)]).collect();
        let b: Vec<f64> = a.iter().map(|r| r.iter().zip(&truth).map(|(x, w)| x * w).sum()).collect();
        let x = nnls(&a, &b);
        assert!(x.iter().all(|v| *v >= 0.0));
        for (got, want) in x.iter().zip(&truth) {
            assert!((got - want).abs() < 1e-6, "{x:?}");
        }
        // a column whose best unconstrained weight is negative is clamped to zero
        let a2: Vec<Vec<f64>> = (1..20).map(|i| vec![f64::from(i), f64::from(i * i)]).collect();
        let b2: Vec<f64> = a2.iter().map(|r| 10.0 * r[0] - 0.3 * r[1] + 1e-3).collect();
        assert!(nnls(&a2, &b2).iter().all(|v| *v >= 0.0));
    }

    fn row(id: &str, _n: i32, f: [f64; 3], w: [f64; 3]) -> Row {
        Row { id: id.into(), fuel: f.iter().zip(&w).map(|(a, b)| a * b).sum(), feats: f.to_vec() }
    }

    #[test]
    fn a_relative_fit_matches_a_linear_engine_exactly_even_leave_one_program_out() {
        let w = [1.0, 2.5, 0.0];
        let mut rows = Vec::new();
        for i in 1..9 {
            let k = f64::from(i);
            rows.push(row(&format!("p{i}"), 1, [1000.0 * k, 50.0 * k * k, 7.0 + k], w));
            rows.push(row(&format!("p{i}"), 2, [8000.0 * k, 400.0 * k * k, 9.0 + k], w));
        }
        let all: Vec<&Row> = rows.iter().collect();
        let fitted = fit_relative(&all);
        assert!(row_errors_in_sample(&rows, &fitted).iter().all(|e| e.1.abs() < 1e-6));
        let loo = row_errors_loo(&rows, &|t| fit_relative(t));
        assert_eq!(loo.len(), 8);
        assert!(loo.iter().all(|e| e.1.abs() < 1e-5), "{loo:?}");
    }
}
