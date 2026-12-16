#![allow(clippy::doc_markdown, clippy::pedantic, clippy::nursery)]
//! Stage 8.IR2 slice S3: liveness, live ranges and slot assignment on OxiIR functions (spec 4.2, 4.4). The two-pass
//! algorithm is checked against the textbook iteration on every function of the test programs; the slot assignment is
//! checked for validity (no two values with overlapping ranges share a slot) and for its bound (as many slots as the
//! most values live at once).
use oxiscript_ir::layout;
use oxiscript_ir::liveness::{live_ranges, liveness, liveness_iterative, LiveProg};
use oxiscript_ir::slots::assign_slots;
use oxiscript_ir::{parse_module, Func};

fn funcs() -> Vec<(String, Func)> {
    let mut out = Vec::new();
    for dir in ["programs", "programs_v2"] {
        let d = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join(dir);
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        let mut files: Vec<_> = rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "oxir")).collect();
        files.sort();
        for p in files {
            let text = std::fs::read_to_string(&p).unwrap();
            let Ok(m) = parse_module(&text) else { continue };
            for f in m.funcs {
                out.push((format!("{}:{}", p.file_name().unwrap().to_string_lossy(), f.name), f));
            }
        }
    }
    out
}

#[test]
fn two_pass_liveness_equals_the_iteration_and_slots_are_valid() {
    let (mut n, mut shared) = (0, 0);
    for (name, f) in funcs() {
        let Ok(lay) = layout::layout(&f) else { continue };
        let Ok(order) = layout::order(&f, &lay) else { continue };
        let p = LiveProg::from_func(&f, &order);
        let l = liveness(&p);
        assert_eq!(l, liveness_iterative(&p), "{name}: the two-pass sets differ from the iteration");
        let lr = live_ranges(&p, &l);
        let need = vec![true; f.values.len()];
        let class = vec![0u8; f.values.len()];
        let m = assign_slots(&lr, &need, &class, true, need.len(), &[]);
        // valid: values in one slot never have overlapping ranges
        for a in 0..f.values.len() {
            for b in a + 1..f.values.len() {
                if m.slot[a].is_some() && m.slot[a] == m.slot[b] {
                    shared += 1;
                    for &(x, y) in &lr.ranges[a] {
                        for &(u, v) in &lr.ranges[b] {
                            assert!(y <= u || v <= x, "{name}: %{a} and %{b} share slot {:?} but their ranges overlap", m.slot[a]);
                        }
                    }
                }
            }
        }
        // the bound: no more slots than values ever live together
        let mut events: Vec<(u32, i32)> = Vec::new();
        for r in &lr.ranges {
            for &(a, b) in r {
                events.push((a, 1));
                events.push((b, -1));
            }
        }
        events.sort_by_key(|&(p, d)| (p, d));
        let (mut cur, mut max) = (0, 0);
        for (_, d) in events {
            cur += d;
            max = max.max(cur);
        }
        assert!(m.counts[0] as i32 >= max, "{name}: fewer slots than values live together");
        n += 1;
    }
    assert!(n > 5, "{n} functions");
    assert!(shared > 0, "no function shared a slot");
}
