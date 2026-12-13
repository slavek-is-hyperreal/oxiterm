// OxiPerf async_pingpong, Rust twin: two tasks, a one-slot mailbox, strict alternation (drivers/async_exec.rs).
#[allow(clippy::duplicate_mod)] // the executor is shared by every async twin, each twin is a module of the oxiperf binary
#[path = "../../drivers/async_exec.rs"]
mod exec;
use exec::{block_on, pause, spawn};
use std::cell::Cell;
use std::rc::Rc;

struct Mailbox {
    turn: Cell<i32>,
    value: Cell<u32>,
    closed: Cell<bool>,
}

async fn ping(m: Rc<Mailbox>, n: i32) -> u32 {
    let mut h: u32 = 1;
    for i in 0..n {
        m.value.set(h.wrapping_mul(31).wrapping_add(i as u32));
        m.turn.set(1);
        while m.turn.get() != 0 {
            pause().await;
        }
        h = h.wrapping_mul(31).wrapping_add(m.value.get());
    }
    m.closed.set(true);
    m.turn.set(1);
    h
}

async fn pong(m: Rc<Mailbox>) -> i32 {
    let mut served = 0;
    loop {
        while m.turn.get() != 1 {
            pause().await;
        }
        if m.closed.get() {
            return served;
        }
        m.value.set(m.value.get().wrapping_mul(2654435761).wrapping_add(12345));
        served += 1;
        m.turn.set(0);
    }
}

pub fn run(n: i32) -> u32 {
    block_on(async move {
        let m = Rc::new(Mailbox { turn: Cell::new(0), value: Cell::new(0), closed: Cell::new(false) });
        let a = spawn(ping(m.clone(), n));
        let b = spawn(pong(m.clone()));
        let h = a.await;
        let served = b.await;
        h.wrapping_add(served as u32)
    })
}
