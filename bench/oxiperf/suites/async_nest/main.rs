// OxiPerf async_nest, Rust twin: 1000 nested awaited calls, polled on the stack (boxed recursion); nothing suspends.
#[allow(clippy::duplicate_mod)] // the executor is shared by every async twin, each twin is a module of the oxiperf binary
#[path = "../../drivers/async_exec.rs"]
mod exec;
use exec::block_on;
use std::future::Future;
use std::pin::Pin;

fn descend(d: i32, h: u32) -> Pin<Box<dyn Future<Output = u32>>> {
    Box::pin(async move {
        if d == 0 {
            return h;
        }
        let r = descend(d - 1, h.wrapping_mul(31).wrapping_add(d as u32)).await;
        r.wrapping_add(1)
    })
}

pub fn run(n: i32) -> u32 {
    block_on(async move {
        let mut acc: u32 = 0;
        for i in 0..n {
            let r = descend(1000, acc.wrapping_add(i as u32)).await;
            acc = acc.wrapping_mul(31).wrapping_add(r);
        }
        acc
    })
}
