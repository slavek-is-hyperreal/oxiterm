//! Unit & simulation tests for the guest async task scheduler (`oxiscript_rc::sched`).

use oxiscript_rc::heap::Heap;
use oxiscript_rc::rt::T_OOM;
use oxiscript_rc::sched::{MAX_POLLS_PER_TURN, MAX_TASKS};
use oxiscript_rc::sim::Trap;
use oxiscript_rc::testkit::{ty, Guest, SimGuest};

fn alloc_leaf_closure(g: &mut SimGuest) -> u32 {
    g.alloc(ty::CLOSURE)
}

fn drive_once(
    g: &mut SimGuest,
    on_poll: &mut impl FnMut(&mut SimGuest, u32, u32, u32) -> bool,
    on_cancel: &mut impl FnMut(&mut SimGuest, u32),
) -> u32 {
    let mut polls = 0u32;
    while polls < MAX_POLLS_PER_TURN {
        let Some((id, gen, poll_ptr)) = g.rt.sched.next_poll() else {
            break;
        };
        assert_eq!(g.rt.sched_cur_id(), id);
        assert_eq!(g.rt.sched_cur_gen(), gen);
        let done = on_poll(g, id, gen, poll_ptr);
        polls += 1;
        if let Some(plan) = g.rt.sched.finish_poll(id, gen, done) {
            if plan.invoke_cancel != 0 {
                on_cancel(g, plan.invoke_cancel);
            }
            g.rt.sched_release_plan(plan);
        }
        assert_eq!(g.rt.sched_cur_id(), u32::MAX);
        assert_eq!(g.rt.sched_cur_gen(), 0);
    }
    polls
}

fn deinit_sched(g: &mut SimGuest, on_cancel: &mut impl FnMut(&mut SimGuest, u32)) {
    g.rt.sched.begin_deinit();
    while let Some(plan) = g.rt.sched.next_deinit_task() {
        if plan.invoke_cancel != 0 {
            on_cancel(g, plan.invoke_cancel);
        }
        g.rt.sched_release_plan(plan);
    }
}

#[test]
fn fifo_order_and_generation_reuse_and_wake_filtering() {
    let mut g = SimGuest::standard();
    let p1 = alloc_leaf_closure(&mut g);
    let c1 = alloc_leaf_closure(&mut g);
    let p2 = alloc_leaf_closure(&mut g);
    let c2 = alloc_leaf_closure(&mut g);
    let p3 = alloc_leaf_closure(&mut g);
    let c3 = alloc_leaf_closure(&mut g);

    let pk1 = g.rt.sched_spawn(p1, c1);
    let pk2 = g.rt.sched_spawn(p2, c2);
    let pk3 = g.rt.sched_spawn(p3, c3);
    let (id1, gen1) = (pk1 as u32, (pk1 >> 32) as u32);
    let (id2, gen2) = (pk2 as u32, (pk2 >> 32) as u32);
    let (id3, gen3) = (pk3 as u32, (pk3 >> 32) as u32);
    assert_eq!((id1, id2, id3), (0, 1, 2));
    assert_eq!(g.rt.sched_ready_count(), 3);
    assert_eq!(g.rt.sched_live_tasks(), 3);

    // Waking an already-queued task is idempotent and preserves FIFO order.
    g.rt.sched_wake(id1, gen1);
    assert_eq!(g.rt.sched_ready_count(), 3);

    let mut order = Vec::new();
    let drained = drive_once(
        &mut g,
        &mut |_g, id, _gen, _poll| {
            order.push(id);
            // Task 0 parks once; tasks 1 and 2 finish immediately.
            id != 0
        },
        &mut |_g, _c| panic!("no cancel expected"),
    );
    assert_eq!(drained, 3);
    assert_eq!(order, vec![0, 1, 2]);
    assert_eq!(g.rt.sched_ready_count(), 0);
    assert_eq!(g.rt.sched_live_tasks(), 1);

    // Stale wakes against finished slot 1 (old gen) and out-of-range id are ignored.
    g.rt.sched_wake(id2, gen2);
    g.rt.sched_wake(9999, 1);
    assert_eq!(g.rt.sched_ready_count(), 0);

    // Respawning reuses freed slot with bumped generation; stale wake still rejected.
    let p_new = alloc_leaf_closure(&mut g);
    let c_new = alloc_leaf_closure(&mut g);
    let packed_new = g.rt.sched_spawn(p_new, c_new);
    let (id_new, gen_new) = (packed_new as u32, (packed_new >> 32) as u32);
    assert_eq!(id_new, 2); // popped in stack order (2 freed last)
    assert_ne!(gen_new, gen3);

    // Park task 2 via one poll, then hit it with stale generation wake -> stays waiting!
    let d1 = drive_once(
        &mut g,
        &mut |_g, id, _gen, _| {
            assert_eq!(id, 2);
            false
        },
        &mut |_, _| {},
    );
    assert_eq!(d1, 1);
    g.rt.sched_wake(id_new, gen3);
    assert_eq!(g.rt.sched_ready_count(), 0);

    // Valid wake on `gen_new` and `gen1` executes cleanly and frees closures.
    g.rt.sched_wake(id_new, gen_new);
    g.rt.sched_wake(id1, gen1);
    let mut final_order = Vec::new();
    let d2 = drive_once(
        &mut g,
        &mut |_g, id, _gen, _| {
            final_order.push(id);
            true
        },
        &mut |_, _| {},
    );
    assert_eq!(d2, 2);
    assert_eq!(final_order, vec![2, 0]);
    assert_eq!(g.rt.sched_live_tasks(), 0);
    assert_eq!(g.collect(), 0);
    assert_eq!(g.live_objects(), 0);
}

#[test]
fn turn_limit_max_64_defers_remaining_tasks_fifo() {
    let mut g = SimGuest::standard();
    for _ in 0..80 {
        let p = alloc_leaf_closure(&mut g);
        let c = alloc_leaf_closure(&mut g);
        g.rt.sched_spawn(p, c);
    }
    assert_eq!(g.rt.sched_ready_count(), 80);

    let mut seen = Vec::new();
    let d1 = drive_once(
        &mut g,
        &mut |_g, id, _, _| {
            seen.push(id);
            true
        },
        &mut |_, _| {},
    );
    assert_eq!(d1, MAX_POLLS_PER_TURN);
    assert_eq!(g.rt.sched_ready_count(), 80 - MAX_POLLS_PER_TURN);

    let d2 = drive_once(
        &mut g,
        &mut |_g, id, _, _| {
            seen.push(id);
            true
        },
        &mut |_, _| {},
    );
    assert_eq!(d2, 80 - MAX_POLLS_PER_TURN);
    assert_eq!(seen, (0..80u32).collect::<Vec<_>>());
    assert_eq!(g.rt.sched_live_tasks(), 0);
    assert_eq!(g.collect(), 0);
    assert_eq!(g.live_objects(), 0);
}

#[test]
fn task_limit_1024_traps_oom() {
    let mut g = SimGuest::standard();
    for i in 0..MAX_TASKS {
        let p = alloc_leaf_closure(&mut g);
        let c = alloc_leaf_closure(&mut g);
        let pk = g.rt.sched_spawn(p, c);
        assert_eq!(pk as u32, i as u32);
    }
    assert_eq!(g.rt.sched_live_tasks(), MAX_TASKS as u32);

    let extra_p = alloc_leaf_closure(&mut g);
    let extra_c = alloc_leaf_closure(&mut g);
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        g.rt.sched_spawn(extra_p, extra_c);
    }));
    let err = res.unwrap_err();
    assert_eq!(err.downcast_ref::<Trap>(), Some(&Trap(T_OOM)));
}

#[test]
fn self_wake_and_self_cancel_and_queued_cancel_keep_rc_zero() {
    let mut g = SimGuest::standard();
    let p0 = alloc_leaf_closure(&mut g);
    let c0 = alloc_leaf_closure(&mut g);
    let p1 = alloc_leaf_closure(&mut g);
    let c1 = alloc_leaf_closure(&mut g);
    let p2 = alloc_leaf_closure(&mut g);
    let c2 = alloc_leaf_closure(&mut g);

    let pk0 = g.rt.sched_spawn(p0, c0);
    let pk1 = g.rt.sched_spawn(p1, c1);
    let _pk2 = g.rt.sched_spawn(p2, c2);

    // Cancel task 1 while still queued -> removes from queue and invokes cancel once.
    let (id1, gen1) = (pk1 as u32, (pk1 >> 32) as u32);
    let plan = g.rt.sched.begin_cancel(id1, gen1).expect("queued task cancels");
    assert_eq!(plan.invoke_cancel, c1);
    g.rt.sched_release_plan(plan);
    assert_eq!(g.rt.sched_ready_count(), 2);

    // Task 0 wakes itself synchronously once, then cancels itself on the second poll.
    // Task 2 parks forever until `deinit_sched`.
    let mut t0_polls = 0u32;
    let mut cancels = Vec::new();
    let d1 = drive_once(
        &mut g,
        &mut |g, id, gen, _| {
            if id == 0 {
                t0_polls += 1;
                if t0_polls == 1 {
                    g.rt.sched_wake(id, gen);
                    false
                } else {
                    assert!(g.rt.sched.begin_cancel(id, gen).is_none());
                    false
                }
            } else {
                false
            }
        },
        &mut |_g, c| cancels.push(c),
    );
    assert_eq!(d1, 3); // task 0 poll 1 -> task 2 -> task 0 poll 2 (self-requeued after poll 1)
    assert_eq!(cancels, vec![c0]);
    assert_eq!(g.rt.sched_live_tasks(), 1);
    assert_eq!((pk0 as u32, g.rt.sched_ready_count()), (0, 0));

    // Deinit cancels remaining parked task 2 and releases all closures.
    deinit_sched(&mut g, &mut |_g, c| cancels.push(c));
    assert_eq!(cancels, vec![c0, c2]);
    assert_eq!(g.rt.sched_live_tasks(), 0);
    assert_eq!(g.collect(), 0);
    assert_eq!(g.live_objects(), 0);
    // Double check heap wasn't corrupted.
    assert!(g.rt.heap.mem_size() > 0);
}
