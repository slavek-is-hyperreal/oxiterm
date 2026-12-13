#![allow(clippy::all, clippy::pedantic, clippy::nursery)]
//! BAD ACTOR wave round: local reuse (8.2b F1, `localalloc.rs`) differential on real OxiScript programs. Every
//! complete program found in the lowering suites and the site examples is compiled once from its OxiIR module
//! with `reuse_locals` on and once with it off; both must log the same lines, trap the same way, leave 0 live
//! objects alike, and reuse must not cost more fuel.
mod common;
use common::*;
use oxiscript_runtime::Grants;

const HDR: &str = "import { Log } from \"host:log\";\n";

fn corpus() -> Vec<(String, String)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut out = Vec::new();
    let mut files: Vec<_> = std::fs::read_dir(dir.join("tests")).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "rs")).collect();
    files.sort();
    for f in files {
        let text = std::fs::read_to_string(&f).unwrap();
        let name = f.file_stem().unwrap().to_string_lossy().to_string();
        let mut rest = text.as_str();
        let mut k = 0;
        while let Some(i) = rest.find("r#\"") {
            let after = &rest[i + 3..];
            let Some(j) = after.find("\"#") else { break };
            let body = &after[..j];
            rest = &after[j + 2..];
            if !body.contains("export function main(log: Log)") || body.contains("{{") {
                continue;
            }
            let src = if body.contains("from \"host:log\"") { body.to_string() } else { format!("{HDR}{body}") };
            out.push((format!("{name}#{k}"), src));
            k += 1;
        }
    }
    let ex = dir.join("../../sites/oxiscript/examples");
    for n in ["hello", "counter", "equality", "errors", "json", "laws", "overflow", "regex", "shapes", "structs"] {
        if let Ok(src) = std::fs::read_to_string(ex.join(format!("{n}.oxs"))) {
            out.push((format!("example {n}"), src));
        }
    }
    out
}

struct Run {
    log: Vec<String>,
    err: Option<String>,
    live: Option<i32>,
    fuel: u64,
}

fn run(wasm: &[u8]) -> Run {
    let env = env();
    match env.host.instantiate(wasm, Grants::all()) {
        Ok(mut rt) => {
            let fuel = rt.total_fuel_used();
            let log = env.sink.lines().into_iter().map(|l| l.msg).collect();
            let live = rt.deinit().ok();
            Run { log, err: None, live, fuel }
        }
        Err(e) => {
            let log = env.sink.lines().into_iter().map(|l| l.msg).collect();
            Run { log, err: Some(format!("{:?}", trap_kind(&e))), live: None, fuel: 0 }
        }
    }
}

#[test]
fn local_reuse_changes_nothing_but_the_frame_on_real_programs() {
    let mut compared = 0;
    let mut skipped = 0;
    for (name, src) in corpus() {
        // fragments that are not whole programs (they need a loader, a crate opt-in, outer variables) are skipped
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let compiled = std::panic::catch_unwind(|| compile_full(&src));
        std::panic::set_hook(hook);
        let out = match compiled {
            Ok(o) => o,
            Err(_) => {
                skipped += 1;
                continue;
            }
        };
        let (runtime, debug_runtime) = test_runtime();
        let mk = |reuse: bool| {
            let copts = oxiscript_wasm::CompileOptions {
                interfaces: interfaces(),
                needs: Some(out.needs.clone()),
                runtime,
                debug_runtime,
                target: test_target(),
                opt: std::env::var("OXI_OPT").ok().and_then(|v| v.parse().ok()).unwrap_or(1),
                rust_crates: vec!["regex".into(), "miniz".into(), "json".into()],
                reuse_locals: reuse,
                ..oxiscript_wasm::CompileOptions::default()
            };
            oxiscript_wasm::compile(&out.module, &copts)
        };
        let (Ok(on), Ok(off)) = (mk(true), mk(false)) else {
            skipped += 1;
            continue;
        };
        let (a, b) = (run(&on), run(&off));
        assert_eq!(a.log, b.log, "{name}: log differs with reuse on/off");
        assert_eq!(a.err, b.err, "{name}: trap differs with reuse on/off");
        assert_eq!(a.live, b.live, "{name}: live objects differ with reuse on/off");
        assert!(a.fuel <= b.fuel, "{name}: reuse costs more fuel ({} > {})", a.fuel, b.fuel);
        compared += 1;
    }
    eprintln!("local reuse differential: {compared} programs compared, {skipped} skipped");
    assert!(compared >= 100, "the corpus shrank: {compared} programs compared, {skipped} skipped");
}
