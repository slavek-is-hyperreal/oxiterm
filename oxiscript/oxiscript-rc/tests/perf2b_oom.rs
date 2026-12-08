//! 8.Perf.2b: out-of-memory recovery must not depend on which objects are collection
//! candidates. The IR optimiser used to keep every retain/release pair of a cycle-capable
//! type (rule R5) because removing candidates made a 2-cycle stress test trap at the memory
//! limit. These tests drive the runtime directly with different candidate distributions.
#![allow(
    clippy::many_single_char_names,
    clippy::too_many_lines,
    clippy::cast_possible_truncation
)]

use oxiscript_rc::sim::Trap;
use oxiscript_rc::testkit::*;
use std::panic::{catch_unwind, AssertUnwindSafe};

fn trap_of<R>(f: impl FnOnce() -> R) -> Option<u32> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(_) => None,
        Err(e) => e.downcast_ref::<Trap>().map(|t| t.0),
    }
}

fn guest(bytes: usize) -> SimGuest {
    let mut g = SimGuest::new(bytes, false);
    install_types(&mut g, &standard_types());
    g
}

/// What a candidate distribution looks like: which of the two objects of each dead 2-cycle
/// ends as a candidate (released to a non-zero count).
#[derive(Clone, Copy, Debug)]
enum Shape {
    /// both final releases kept (unoptimised program)
    Both,
    /// the first object's release moved into a field (optimised): one candidate per cycle
    OnlySecond,
}

/// Allocate `n` dead 2-cycles; returns the iteration at which the heap trapped, if any.
fn run(g: &mut SimGuest, n: u32, shape: Shape) -> Option<u32> {
    for i in 0..n {
        let r = trap_of(|| {
            let a = g.alloc(ty::NODE);
            let b = g.alloc(ty::NODE);
            g.retain(b);
            g.wr(a, b); // a.a = b (fresh slot: nothing to release)
            match shape {
                Shape::Both => {
                    g.retain(a);
                    g.wr(b, a);
                    g.release(a);
                    g.release(b);
                }
                Shape::OnlySecond => {
                    // the local count of `a` moves into b.a
                    g.wr(b, a);
                    g.release(b);
                }
            }
        });
        if r.is_some() {
            return Some(i);
        }
    }
    None
}

#[test]
#[cfg_attr(debug_assertions, ignore = "heavy: run with --release")]
fn two_cycles_at_the_memory_limit_survive_every_candidate_distribution() {
    let mut out = vec![];
    for shape in [Shape::Both, Shape::OnlySecond] {
        let mut g = guest(16 << 20);
        let r = run(&mut g, 600_000, shape);
        out.push(format!("{shape:?}: trapped at {r:?}"));
    }
    assert!(out.iter().all(|s| s.ends_with("None")), "{out:?}");
}
