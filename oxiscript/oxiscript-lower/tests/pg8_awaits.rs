#![allow(clippy::pedantic, clippy::nursery)]
//! PG-8 of stage 8.IR2 S6: compile time of the 300-await shape (a function with 300 `await` sites, `async_a3.rs`), the
//! shape the S6 row of the plan names. Measurement, not a gate by itself: `cargo test --release -p oxiscript-lower --test
//! pg8_awaits -- --ignored --nocapture`; the base and the new tree are run alternately and the medians compared.
mod common;
use common::*;

fn many_awaits_src(n: usize) -> String {
    let mut body = String::new();
    for i in 0..n {
        body.push_str(&format!("  total = total + (await one({i}));\n"));
    }
    format!(
        "import {{ Log }} from \"host:log\";\nasync function one(n: i32): i32 {{\n  return n;\n}}\nexport async function main(log: Log): void {{\n  let total = 0;\n{body}  for (const i of range(0, 3)) {{\n    total = total + (await one(i));\n  }}\n  log.write(2, `total ${{total}}`);\n}}\n"
    )
}

#[test]
#[ignore = "measurement: compile time of the 300-await shape"]
fn compile_time_of_300_awaits() {
    let n: usize = std::env::var("OXI_PG8_N").ok().and_then(|v| v.parse().ok()).unwrap_or(300);
    let src = many_awaits_src(n);
    let _ = compile(&src); // warm up
    let mut ts: Vec<f64> = (0..7)
        .map(|_| {
            let t = std::time::Instant::now();
            let w = compile(&src);
            assert!(!w.is_empty());
            t.elapsed().as_secs_f64()
        })
        .collect();
    ts.sort_by(|a, b| a.partial_cmp(b).unwrap());
    eprintln!("PG8_300_AWAITS median {:.4} s (min {:.4}, max {:.4})", ts[3], ts[0], ts[6]);
}
