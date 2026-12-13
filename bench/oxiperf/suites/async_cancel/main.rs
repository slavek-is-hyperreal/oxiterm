// OxiPerf async_cancel, Rust twin: cancelling a task drops its future; `Guard` (Drop) is the `defer` (drivers/async_exec.rs).
#[allow(clippy::duplicate_mod)] // the executor is shared by every async twin, each twin is a module of the oxiperf binary
#[path = "../../drivers/async_exec.rs"]
mod exec;
use exec::{block_on, pause, spawn};
use std::cell::Cell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

struct Acc {
    started: Cell<i32>,
    cleaned: Cell<i32>,
    idsum: Cell<u32>,
}

struct Guard {
    a: Rc<Acc>,
    id: u32,
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.a.cleaned.set(self.a.cleaned.get() + 1);
        self.a.idsum.set(self.a.idsum.get().wrapping_add(self.id));
    }
}

async fn worker(a: Rc<Acc>, id: u32) {
    let _defer = Guard { a: a.clone(), id };
    a.started.set(a.started.get() + 1);
    loop {
        pause().await;
    }
}

fn node(a: Rc<Acc>, depth: i32, id: u32) -> Pin<Box<dyn Future<Output = ()>>> {
    Box::pin(async move {
        if depth == 0 {
            worker(a, id).await;
            return;
        }
        let _defer = Guard { a: a.clone(), id };
        let t1 = spawn(node(a.clone(), depth - 1, id.wrapping_mul(2)));
        let t2 = spawn(node(a.clone(), depth - 1, id.wrapping_mul(2).wrapping_add(1)));
        t1.await;
        t2.await;
    })
}

pub fn run(n: i32) -> u32 {
    block_on(async move {
        let a = Rc::new(Acc { started: Cell::new(0), cleaned: Cell::new(0), idsum: Cell::new(0) });
        for i in 0..n {
            let target = (i + 1) * 128;
            let t = spawn(node(a.clone(), 7, 1u32.wrapping_add(i as u32)));
            while a.started.get() < target {
                pause().await;
            }
            t.cancel();
        }
        (a.cleaned.get() as u32).wrapping_mul(31).wrapping_add(a.started.get() as u32).wrapping_mul(31).wrapping_add(a.idsum.get())
    })
}
