#![allow(clippy::pedantic, clippy::nursery)]
//! Stage 8.IR2 slice S1: the differential harness `ir2_diff` (spec 10.1), minimal form for a representation change.
//!
//! The oracle of S1 (PG-1) is byte equality of the final linked Wasm against the compiler before the slice.
//! This test compiles an explicit corpus (the syntax corpus, the OxiPerf suites, the std modules, the programs in
//! `tests/ir2/`) at opt 0 and opt 1, for the targets device, web and server, plain and metered, with and without
//! local reuse (`reuse_locals`, the `|noreuse` rows: the reference of slice S2), and writes one line per compilation:
//! `name|opt|target|fuel[|noreuse] <TAB> length:hash <TAB> roundtrip`. `OXI_IR2_DIFF_ONLY=<substring>` limits the corpus to
//! the programs whose name contains it.
//!
//! * `OXI_IR2_DIFF_OUT=<file>`: write the manifest there, with the full matrix (otherwise a reduced matrix runs, opt 0 and 1 on the device target, and the test only checks that every module
//!   round-trips through the text form, SG-8, and that nothing panics).
//! * `OXI_IR2_ORIGINS=1`: record the IR origins of every compilation and check that they tile the bodies (S6).
//! * `OXI_IR2_DIFF_BASE=<file>`: compare against a manifest written by the compiler before the change; every line
//!   must be identical.
//!
//! Run it on the old compiler first (`git worktree add <dir> <commit>`), then on the new one, and compare. The
//! recorder of `oxiscript-wasm` (feature `ir2-diff`, `OXI_IR2_DIFF_DIR`) additionally covers every compilation
//! done by the other test suites.
mod common;
use common::*;
use oxiscript_check::{check_program, CheckOptions, MapLoader};
use oxiscript_lower::{compile_program, Options};
use oxiscript_wasm::{RuntimeMode, Target};
use std::fmt::Write as _;

fn fnv(data: &[u8], seed: u64) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    for &b in data {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn hash(data: &[u8]) -> String {
    format!("{}:{:016x}{:016x}", data.len(), fnv(data, 1), fnv(data, 2))
}

fn root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn files(dir: &std::path::Path, ext: &str) -> Vec<std::path::PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == ext)).collect())
        .unwrap_or_default();
    v.sort();
    v
}

fn loader() -> MapLoader {
    let mut m = MapLoader::default();
    m.0.insert(
        "util".into(),
        "export function a(): i32 { return 1; }\nexport const b: i32 = 2;\nexport struct d { x: i32; }\nexport struct Box<T> { v: T; }\n".into(),
    );
    m.0.insert("std/math".into(), "export function sqrt(x: f64): f64 { return x; }\n".into());
    // the std-preview ports the OxiPerf `lib_*` workloads import as `./<port>`
    if let Ok(rd) = std::fs::read_dir(root().join("std-preview")) {
        for e in rd.filter_map(|e| e.ok()) {
            let port = e.file_name().to_string_lossy().to_string();
            if let Ok(src) = std::fs::read_to_string(e.path().join(format!("{port}.oxs"))) {
                m.0.insert(port.clone(), src);
            }
        }
    }
    m
}

/// A program that imports every export of a bundled std module, so that `lower_all` lowers all of it.
fn std_program(path: &std::path::Path) -> Option<(String, String)> {
    let stem = path.file_stem()?.to_string_lossy().to_string();
    let text = std::fs::read_to_string(path).ok()?;
    let mut names = Vec::new();
    for line in text.lines() {
        let l = line.trim_start();
        let Some(rest) = l.strip_prefix("export ") else { continue };
        let rest = rest.strip_prefix("async ").unwrap_or(rest);
        for kw in ["function ", "struct ", "class ", "const ", "enum ", "type ", "interface "] {
            if let Some(r) = rest.strip_prefix(kw) {
                let n: String = r.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
                if !n.is_empty() && !names.contains(&n) {
                    names.push(n);
                }
                break;
            }
        }
    }
    if names.is_empty() {
        return None;
    }
    let src = format!("import {{ {} }} from \"std/{stem}\";\nexport function main(): void {{}}\n", names.join(", "));
    Some((format!("std_{stem}"), src))
}

fn corpus() -> Vec<(String, String, bool)> {
    let r = root();
    let mut v: Vec<(String, String, bool)> = Vec::new();
    for p in files(&r.join("oxiscript/oxiscript-syntax/tests/corpus/valid"), "oxs") {
        v.push((format!("syntax_{}", p.file_stem().unwrap().to_string_lossy()), std::fs::read_to_string(&p).unwrap(), true));
    }
    if let Ok(rd) = std::fs::read_dir(r.join("bench/oxiperf/suites")) {
        let mut dirs: Vec<_> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        dirs.sort();
        for d in dirs {
            let f = d.join("main.oxs");
            if let Ok(s) = std::fs::read_to_string(&f) {
                v.push((format!("perf_{}", d.file_name().unwrap().to_string_lossy()), s, false));
            }
        }
    }
    for p in files(&r.join("oxiscript/std"), "oxs") {
        if let Some((n, s)) = std_program(&p) {
            v.push((n, s, true));
        }
    }
    for p in files(&r.join("oxiscript/oxiscript-lower/tests/ir2"), "oxs") {
        v.push((format!("ir2_{}", p.file_stem().unwrap().to_string_lossy()), std::fs::read_to_string(&p).unwrap(), false));
    }
    v
}

fn all_interfaces() -> Vec<oxiscript_abi::idl::Interface> {
    let mut v = interfaces();
    for src in [
        include_str!("../../oxiscript-abi/idl/timer.idl"),
        include_str!("../../oxiscript-abi/idl/clock.idl"),
        include_str!("../../oxiscript-abi/idl/fs.idl"),
        include_str!("../../oxiscript-abi/idl/net.idl"),
        include_str!("../../oxiscript-abi/idl/proc.idl"),
        include_str!("../../oxiscript-abi/idl/iso.idl"),
        include_str!("../../oxiscript-abi/idl/tx.idl"),
        include_str!("../../oxiscript-abi/idl/rx.idl"),
    ] {
        v.extend(oxiscript_abi::idl::parse(src).expect("bundled idl"));
    }
    v
}

#[test]
fn ir2_diff_corpus() {
    let ifaces = all_interfaces();
    let targets = [("device", Target::Device), ("web", Target::Web), ("server", Target::Server)];
    let full = std::env::var("OXI_IR2_DIFF_OUT").is_ok() || std::env::var("OXI_IR2_DIFF_BASE").is_ok();
    let mut out = String::new();
    let (mut n_prog, mut n_compiled, mut n_err, mut n_roundtrip_fail, mut n_caps, mut n_merged) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let mut failures = String::new();
    let only = std::env::var("OXI_IR2_DIFF_ONLY").ok();
    // the oracle of slice S3 (alpha-equivalence of every function body against the v1 pipeline): counts of
    // equal / shorter with v1's round limit / shorter without / longer / different, instructions and locals
    let alpha_out = std::env::var("OXI_IR2_ALPHA_OUT").ok();
    // `OXI_IR2_DIFF_PIPELINE=v1`: compile with the v1 pipeline of the tree under test; its manifest must equal the one the
    // compiler before the slice wrote (this is what shows the v1 pipeline of this tree is still v1)
    let pipeline = if std::env::var("OXI_IR2_DIFF_PIPELINE").is_ok_and(|v| v == "v1") { oxiscript_wasm::Pipeline::V1 } else { oxiscript_wasm::Pipeline::V2 };
    let (mut alpha_n, mut alpha_instrs, mut alpha_locals, mut alpha_more_locals) = ([0usize; 5], [0usize; 2], [0usize; 2], 0usize);
    let mut alpha_lines = String::new();
    // slice S4: the Ownership level on every module (device, plain rows), the effect table against v1's predicates
    let own_out = std::env::var("OXI_IR2_OWN_OUT").ok();
    let (mut own_mods, mut own_checked, mut own_exempt, mut own_answers) = (0usize, 0usize, 0usize, 0u64);
    // S6: the IR origins of the emitted bytes tile every program function body
    let (mut org_funcs, mut org_ranges, mut org_bytes) = (0usize, 0usize, 0usize);
    let mut own_errors = [0usize; 2];
    // S6: the exempt functions by kind, and the async runtime functions that are checked since O-4b
    let (mut own_ex_poll, mut own_ex_cancel, mut own_thunks) = (0usize, 0usize, 0usize);
    // what the exempt bodies would say if they were checked (the async follow-up of spec 5.6): functions with a model
    // error, with an extended report, and the rules of the reports
    let (mut own_un_fn_err, mut own_un_fn_ext, mut own_un_checked) = (0usize, 0usize, 0usize);
    let mut own_un_rules: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    let mut own_ext: std::collections::BTreeMap<String, [usize; 2]> = std::collections::BTreeMap::new();
    let mut own_lines = String::new();
    for (name, src, lower_all) in corpus() {
        if only.as_ref().is_some_and(|o| !name.contains(o.as_str())) {
            continue;
        }
        n_prog += 1;
        let ck = check_program("main", &src, &mut loader(), &CheckOptions { hosts: ifaces.clone(), ..CheckOptions::default() });
        if !ck.ok() {
            if name.starts_with("ir2_") {
                failures.push_str(&format!("{name}: the program of this harness does not check: {:?}\n", ck.diagnostics));
            }
            let _ = writeln!(out, "{name}\tCHECK_ERR\t-");
            n_err += 1;
            continue;
        }
        for opt in [0u8, 1] {
            for (tn, target) in targets {
                for (fuel, reuse) in [(false, true), (true, true), (false, false), (true, false)] {
                    // the full matrix is for the gate runs (a manifest is written or compared); a plain `cargo test`
                    // keeps opt 0 and 1 on the device target, unmetered, which still covers the round trip and erasure
                    if !full && (tn != "device" || fuel || !reuse) {
                        continue;
                    }
                    let o = Options { record_origins: std::env::var_os("OXI_IR2_ORIGINS").is_some(), runtime: RuntimeMode::Linked, lower_all, opt_level: opt, target, instrument_fuel: fuel, reuse_locals: reuse, pipeline, ..Options::default() };
                    let key = format!("{name}|{opt}|{tn}|{}{}", if fuel { "metered" } else { "plain" }, if reuse { "" } else { "|noreuse" });
                    let (res, reps) = if alpha_out.is_some() {
                        oxiscript_wasm::alpha::collect(|| std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| compile_program("main", &src, &mut loader(), &ifaces, &o))))
                    } else {
                        (std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| compile_program("main", &src, &mut loader(), &ifaces, &o))), Vec::new())
                    };
                    for r in &reps {
                        use oxiscript_wasm::alpha::Relation::*;
                        let cap = r.v1_cap_hit;
                        let idx = match (r.relation, cap) { (Equal, _) => 0, (Shorter, true) => 1, (Shorter, false) => 2, (Longer, _) => 3, (Different, _) => 4 };
                        alpha_n[idx] += 1;
                        alpha_instrs[0] += r.v1_instrs;
                        alpha_instrs[1] += r.v2_instrs;
                        alpha_locals[0] += r.v1_locals;
                        alpha_locals[1] += r.v2_locals;
                        if r.v2_locals > r.v1_locals {
                            alpha_more_locals += 1;
                            failures.push_str(&format!("{key} {}: v2 declares more locals ({} > {}; i32/i64/f32/f64 v1 {:?} v2 {:?})\n", r.name, r.v2_locals, r.v1_locals, r.v1_types, r.v2_types));
                        }
                        if idx >= 2 {
                            let _ = writeln!(alpha_lines, "{key}\t{}\t{:?}\tcap={cap}\tinstrs {} -> {}\tlocals {} -> {}\tfirst_diff {:?} fell_back [{}] {}", r.name, r.relation, r.v1_instrs, r.v2_instrs, r.v1_locals, r.v2_locals, r.first_diff, r.fell_back, r.detail);
                        }
                        if idx >= 3 {
                            failures.push_str(&format!("{key} {}: {:?} (v1 {} instructions, v2 {}) {}\n", r.name, r.relation, r.v1_instrs, r.v2_instrs, r.detail));
                        }
                    }
                    match res {
                        Err(_) => {
                            let _ = writeln!(out, "{key}\tPANIC\t-");
                            failures.push_str(&format!("{key}: panic\n"));
                        }
                        Ok(Err(e)) => {
                            let code = e.0.first().map_or(String::new(), |d| d.code.clone());
                            let _ = writeln!(out, "{key}\tERR:{code}\t-");
                            n_err += 1;
                        }
                        Ok(Ok(c)) => {
                            n_compiled += 1;
                            if c.module.uses_caps() {
                                n_caps += 1;
                                let e = oxiscript_wasm::erase::erase_caps(&c.module);
                                if e.types.len() != c.module.types.len() || e.funcs.len() != c.module.funcs.len() {
                                    n_merged += 1;
                                    if opt == 0 && tn == "device" && !fuel {
                                        eprintln!("ir2_diff: {name}: erasure merged {} types and {} functions", c.module.types.len() - e.types.len(), c.module.funcs.len() - e.funcs.len());
                                    }
                                }
                            }
                            if tn == "device" && !fuel && reuse {
                                // the origin records cover every byte of every program function body (spec 11, S6)
                                let mut bodies: Vec<usize> = Vec::new();
                                for p in wasmparser::Parser::new(0).parse_all(&c.wasm) {
                                    if let Ok(wasmparser::Payload::CodeSectionEntry(b)) = p {
                                        let mut ops = b.get_operators_reader().unwrap();
                                        let mut n = 0usize;
                                        while !ops.eof() {
                                            ops.read().unwrap();
                                            n += 1;
                                        }
                                        bodies.push(n);
                                    }
                                }
                                for (i, fo) in c.ir_origins.iter().enumerate() {
                                    org_funcs += 1;
                                    org_ranges += fo.ranges.len();
                                    org_bytes += fo.ops as usize;
                                    let mut at = 0u32;
                                    let tiled = fo.ranges.iter().all(|(a, b, _)| {
                                        let ok = *a == at && b > a;
                                        at = *b;
                                        ok
                                    });
                                    if !tiled || at != fo.ops || bodies.get(i) != Some(&(fo.ops as usize)) {
                                        failures.push_str(&format!("{key}: IR origins of `{}` do not tile its body (tiled {tiled}, to {at} of {}, body {:?} operators)\n", fo.name, fo.ops, bodies.get(i)));
                                    }
                                }
                            }
                            if own_out.is_some() && tn == "device" && !fuel && reuse {
                                own_mods += 1;
                                let (n, bad) = oxiscript_ir::ownership::v1_oracle::compare(&c.module);
                                own_answers += n;
                                for b in bad {
                                    failures.push_str(&format!("{key}: effect table differs from v1: {b}\n"));
                                }
                                let rep = oxiscript_ir::ownership_ext::ownership_report(&c.module);
                                own_checked += rep.checked;
                                own_exempt += rep.exempt;
                                for f in &c.module.funcs {
                                    if f.has_attr("async_poll") {
                                        own_ex_poll += 1;
                                    } else if f.name.ends_with("__cancel") {
                                        own_ex_cancel += 1;
                                    } else if f.name.starts_with("async.") || ["__pollc", "__drvpoll", "__drvcancel", "__cancelc", "__takec"].iter().any(|x| f.name.ends_with(x)) {
                                        own_thunks += 1;
                                    }
                                }
                                if c.module.funcs.iter().any(|f| f.has_attr("async_poll")) {
                                    // the exempt bodies as the strict checks would see them (measurement only)
                                    let un = oxiscript_ir::ownership_ext::ownership_report_with(&c.module, false);
                                    let mut bad_fns = std::collections::BTreeSet::new();
                                    for e in &un.errors {
                                        bad_fns.insert(("model", e.func.clone()));
                                        *own_un_rules.entry(format!("model {}", e.rule)).or_default() += 1;
                                    }
                                    for e in &un.extended {
                                        bad_fns.insert(("ext", e.func.clone()));
                                        *own_un_rules.entry(format!("ext {}", e.rule)).or_default() += 1;
                                    }
                                    own_un_fn_err += bad_fns.iter().filter(|(k, _)| *k == "model").count();
                                    own_un_fn_ext += bad_fns.iter().filter(|(k, _)| *k == "ext").count();
                                    own_un_checked += un.checked - rep.checked;
                                }
                                own_errors[opt as usize] += rep.errors.len();
                                for e in &rep.errors {
                                    let _ = writeln!(own_lines, "{key}\tMODEL\t{e}");
                                    // SG-3: the compiler's output (opt 0: the lowering, opt 1: after the optimiser) is accepted by the model
                                    failures.push_str(&format!("{key}: ownership: {e}\n"));
                                }
                                for e in &rep.extended {
                                    own_ext.entry(e.rule.to_string()).or_default()[opt as usize] += 1;
                                    let _ = writeln!(own_lines, "{key}\t{}\t{e}", e.rule);
                                    // S6: the extended checks are mandatory
                                    failures.push_str(&format!("{key}: ownership (strict): {e}\n"));
                                }
                            }
                            // SG-8: the text form of every generated module round-trips
                            let text = oxiscript_ir::print_module(&c.module);
                            let rt = match oxiscript_ir::parse_module(&text) {
                                Ok(m2) if m2 == c.module => "ok",
                                Ok(_) => "DIFF",
                                Err(_) => "PARSE_ERR",
                            };
                            if rt != "ok" {
                                n_roundtrip_fail += 1;
                                failures.push_str(&format!("{key}: text round trip {rt}\n"));
                            }
                            let _ = writeln!(out, "{key}\t{}\t{rt}", hash(&c.wasm));
                        }
                    }
                }
            }
        }
    }
    eprintln!("ir2_diff origins: {org_funcs} functions, {org_ranges} ranges tile {org_bytes} operators");
    eprintln!("ir2_diff: {n_prog} programs, {n_compiled} compilations ok, {n_err} refused (check or compile), {n_roundtrip_fail} text round-trip failures, {n_caps} modules with capability types, {n_merged} where erasure merged duplicates");
    if let Some(p) = &own_out {
        eprintln!(
            "ir2_diff ownership: {own_mods} modules, {own_checked} functions checked, {own_exempt} exempt ({own_ex_poll} split-generated poll bodies, {own_ex_cancel} generated cancel bodies; {own_thunks} async runtime functions checked through O-4b); v1-model errors opt0 {} opt1 {}; extended reports (rule: opt0, opt1) {own_ext:?}; table answers compared with v1: {own_answers}; the exempt bodies if they were checked: {own_un_checked} bodies, {own_un_fn_err} with a model error, {own_un_fn_ext} with an extended report, by rule {own_un_rules:?}",
            own_errors[0], own_errors[1]
        );
        std::fs::write(p, &own_lines).expect("write ownership report");
    }
    if let Some(p) = &alpha_out {
        eprintln!(
            "ir2_diff alpha: {} function bodies: equal {}, shorter (v1 round limit) {}, shorter (no round limit) {}, longer {}, different {}; instructions v1 {} v2 {}; declared locals v1 {} v2 {}; functions with more locals {alpha_more_locals}",
            alpha_n.iter().sum::<usize>(), alpha_n[0], alpha_n[1], alpha_n[2], alpha_n[3], alpha_n[4], alpha_instrs[0], alpha_instrs[1], alpha_locals[0], alpha_locals[1]
        );
        std::fs::write(p, &alpha_lines).expect("write alpha report");
    }
    if let Ok(p) = std::env::var("OXI_IR2_DIFF_OUT") {
        std::fs::write(&p, &out).expect("write manifest");
    }
    if let Ok(p) = std::env::var("OXI_IR2_DIFF_BASE") {
        let base = std::fs::read_to_string(&p).expect("read base manifest");
        // compare the length:hash column only (the round-trip column is about the new compiler)
        let col = |s: &str| -> std::collections::BTreeMap<String, String> {
            s.lines().filter_map(|l| { let mut it = l.split('\t'); Some((it.next()?.to_string(), it.next()?.to_string())) }).collect()
        };
        let (a, b) = (col(&base), col(&out));
        let mut diffs = 0usize;
        for (k, v) in &a {
            match b.get(k) {
                Some(w) if w == v => {}
                Some(w) => {
                    diffs += 1;
                    failures.push_str(&format!("DIFFERENT {k}: base {v} now {w}\n"));
                }
                None => {
                    diffs += 1;
                    failures.push_str(&format!("MISSING {k}\n"));
                }
            }
        }
        for k in b.keys() {
            if !a.contains_key(k) {
                diffs += 1;
                failures.push_str(&format!("NEW {k}\n"));
            }
        }
        eprintln!("ir2_diff: compared {} entries against the base manifest, {diffs} differences", a.len());
    }
    assert!(failures.is_empty(), "\n{failures}");
}
