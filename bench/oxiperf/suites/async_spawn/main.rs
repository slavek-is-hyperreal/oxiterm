// OxiPerf async_spawn, Rust twin: a 511-task binary tree per round, all tasks alive at once (drivers/async_exec.rs).
#[allow(clippy::duplicate_mod)] // the executor is shared by every async twin, each twin is a module of the oxiperf binary
#[path = "../../drivers/async_exec.rs"]
mod exec;
use exec::{block_on, pause, spawn};
use std::cell::Cell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

fn node(count: Rc<Cell<i32>>, depth: i32, id: u32) -> Pin<Box<dyn Future<Output = u32>>> {
    Box::pin(async move {
        count.set(count.get() + 1);
        if depth == 0 {
            pause().await;
            return id.wrapping_mul(2654435761);
        }
        let t1 = spawn(node(count.clone(), depth - 1, id.wrapping_mul(2)));
        let t2 = spawn(node(count.clone(), depth - 1, id.wrapping_mul(2).wrapping_add(1)));
        let l = t1.await;
        let r = t2.await;
        l.wrapping_add(r).wrapping_add(id)
    })
}

pub fn run(n: i32) -> u32 {
    block_on(async move {
        let count = Rc::new(Cell::new(0));
        let mut h: u32 = 0;
        for i in 0..n {
            let r = node(count.clone(), 8, 1u32.wrapping_add(i as u32)).await;
            h = h.wrapping_mul(31).wrapping_add(r);
        }
        h.wrapping_add(count.get() as u32)
    })
}
