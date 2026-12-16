// OxiPerf async_chain, Rust twin: single-threaded std-only executor (drivers/async_exec.rs), no Tokio.
#[allow(clippy::duplicate_mod)] // the executor is shared by every async twin, each twin is a module of the oxiperf binary
#[path = "../../drivers/async_exec.rs"]
mod exec;
use exec::{block_on, spawn};

async fn leaf(x: u32) -> u32 {
    x.wrapping_mul(1664525).wrapping_add(1013904223)
}

pub fn run(n: i32) -> u32 {
    block_on(async move {
        let mut h: u32 = 7;
        for _ in 0..n {
            let v = spawn(leaf(h)).await;
            h = h.wrapping_mul(31).wrapping_add(v);
        }
        h
    })
}
