#![allow(clippy::needless_raw_string_hashes, clippy::pedantic, clippy::nursery)]
//! Stage 8.IR2 slice S6: `ir2_gen_async` (spec 10.3 item 2) and the port differential on its programs (spec 5.3, 10.1).
//!
//! A seeded generator writes random OxiScript programs that compose `await` of async callees (shallow and past the
//! 64-level trampoline window), `scope` with spawns, `select` over a call and a task, `tryScope` with `?`, `defer` in
//! blocks and loops, values of every kind live across awaits (scalars, strings, arrays, structs mutated after the
//! await, classes, closures, `let x: T;`) and cancellation by `t.cancel()` and by scope exit. Every program is
//! compiled twice at the same commit, with the in-lowering split and with `split_async`, at opt 0 and opt 1: the
//! printed IR and the linked Wasm must be identical, and the two runs on wasmi must give the same log, the same trap
//! (none are expected) and no leaked object.
//!
//! `OXI_GEN_ASYNC_N` = number of programs (default 120), `OXI_GEN_ASYNC_SEED` = first seed (default 1),
//! `OXI_GEN_ASYNC_DUMP=<dir>` writes every program there (the w2c2 test reads them), `OXI_GEN_ASYNC_RUN=0` skips the
//! wasmi runs.
mod common;
use common::*;
#[path = "common/gen_async.rs"]
mod gen_async;
use gen_async::program;
use oxiscript_lower::{compile_source_output, AsyncSplit, LowerFlags, Options};

fn settle(p: &mut Prog) {
    for _ in 0..100_000 {
        if p.rt.tick(1_000_000).unwrap() != 1_000_000 {
            return;
        }
    }
    panic!("the run queue never emptied");
}

fn big() -> oxiscript_runtime::Limits {
    oxiscript_runtime::Limits { fuel_per_call: 20_000_000_000, ..Default::default() }
}

fn build(src: &str, split: AsyncSplit, opt: u8) -> oxiscript_lower::CompileOutput {
    let (runtime, debug_runtime) = test_runtime();
    let o = Options { target: test_target(), runtime, debug_runtime, opt_level: opt, flags: LowerFlags { async_split: split, ..LowerFlags::default() }, ..Options::default() };
    compile_source_output(src, &interfaces(), &o).unwrap_or_else(|e| panic!("compile failed ({split:?} opt {opt}):\n{e}\n--- source ---\n{src}"))
}

fn run(wasm: Vec<u8>) -> (Vec<String>, i32) {
    let mut p = Prog::from_wasm_limits(wasm, big());
    settle(&mut p);
    let log = p.log();
    (log, p.live_after_deinit())
}

#[test]
fn generated_async_programs_split_identically_in_lowering_and_in_the_ir() {
    let n: u64 = std::env::var("OXI_GEN_ASYNC_N").ok().and_then(|v| v.parse().ok()).unwrap_or(120);
    let first: u64 = std::env::var("OXI_GEN_ASYNC_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    let run_them = std::env::var("OXI_GEN_ASYNC_RUN").as_deref() != Ok("0");
    let dump = std::env::var("OXI_GEN_ASYNC_DUMP").ok();
    let (mut compiled, mut runs, mut awaits) = (0u64, 0u64, 0u64);
    for seed in first..first + n {
        let src = program(seed);
        if let Some(d) = &dump {
            std::fs::write(std::path::Path::new(d).join(format!("gen_async_{seed}.oxs")), &src).unwrap();
        }
        for opt in [0u8, 1] {
            let a = build(&src, AsyncSplit::Lowering, opt);
            let b = build(&src, AsyncSplit::Ir, opt);
            let (ta, tb) = (oxiscript_ir::print_module(&a.module), oxiscript_ir::print_module(&b.module));
            if ta != tb {
                let at = ta.lines().zip(tb.lines()).position(|(x, y)| x != y).unwrap_or(0);
                panic!("seed {seed} opt {opt}: the printed IR differs at line {at}\n  lowering:    {}\n  split_async: {}\n--- source ---\n{src}", ta.lines().nth(at).unwrap_or(""), tb.lines().nth(at).unwrap_or(""));
            }
            assert!(a.wasm == b.wasm, "seed {seed} opt {opt}: the Wasm differs\n--- source ---\n{src}");
            compiled += 1;
            awaits += src.matches("await").count() as u64;
            if run_them && opt == 1 {
                let (la, na) = run(a.wasm.clone());
                let (lb, nb) = run(b.wasm.clone());
                assert_eq!(la, lb, "seed {seed}: the logs differ\n--- source ---\n{src}");
                assert_eq!((na, nb), (0, 0), "seed {seed}: leaked objects\n--- source ---\n{src}");
                assert!(!la.is_empty(), "seed {seed}: the program logged nothing");
                runs += 1;
            }
        }
    }
    eprintln!("ir2_gen_async: {n} programs, {compiled} compilation pairs identical, {runs} runs on wasmi (log and leaks equal), {awaits} await sites in the sources");
}
