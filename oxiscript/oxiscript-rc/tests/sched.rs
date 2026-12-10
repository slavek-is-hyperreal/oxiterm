//! Unit & simulation tests for the guest async task scheduler (`oxiscript_rc::sched`).

use oxiscript_rc::heap::Heap;
use oxiscript_rc::rt::{STAT_INTERNAL_BYTES, T_OOM};
use oxiscript_rc::sched::{INITIAL_CAP, MAX_POLLS_PER_TURN, MAX_TASKS};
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
        let Some((id, gen, poll_ptr)) = g.rt.sched_next_poll() else {
            break;
        };
        assert_eq!(g.rt.sched_cur_id(), id);
        assert_eq!(g.rt.sched_cur_gen(), gen);
        let done = on_poll(g, id, gen, poll_ptr);
        polls += 1;
        if let Some(plan) = g.rt.sched_finish_poll(id, gen, done) {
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
    g.rt.sched_begin_deinit();
    while let Some(plan) = g.rt.sched_next_deinit_task() {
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
    let plan = g.rt.sched_begin_cancel(id1, gen1).expect("queued task cancels");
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
                    assert!(g.rt.sched_begin_cancel(id, gen).is_none());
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

#[test]
fn lazy_allocation_zero_cost_when_unused_and_deinit_frees_without_leak() {
    let mut g = SimGuest::standard();
    let baseline_footprint = g.rt.heap.footprint();
    let base_blocks = g.rt.heap.live_blocks();
    let base_internal = g.rt.stat(STAT_INTERNAL_BYTES);
    assert!(!g.rt.sched.is_allocated());
    assert_eq!(g.rt.sched.capacity(), 0);

    // Non-spawning scheduler calls do not allocate.
    assert_eq!(g.rt.sched_cur_id(), u32::MAX);
    assert_eq!(g.rt.sched_cur_gen(), 0);
    assert_eq!(g.rt.sched_live_tasks(), 0);
    assert_eq!(g.rt.sched_ready_count(), 0);
    g.rt.sched_wake(0, 1);
    assert!(g.rt.sched_begin_cancel(0, 1).is_none());
    assert!(g.rt.sched_next_poll().is_none());
    assert!(g.rt.sched_finish_poll(0, 1, false).is_none());
    g.rt.sched_begin_deinit();
    assert!(g.rt.sched_next_deinit_task().is_none());
    assert!(!g.rt.sched.is_allocated());
    assert_eq!(g.rt.stat(STAT_INTERNAL_BYTES), base_internal);
    assert_eq!(g.rt.heap.live_blocks(), base_blocks);
    assert_eq!(g.rt.heap.footprint(), baseline_footprint);

    // Pre-allocate the first 10 closures so `livemap` baseline in debug builds is established.
    let closures: Vec<(u32, u32)> = (0..10)
        .map(|_| (alloc_leaf_closure(&mut g), alloc_leaf_closure(&mut g)))
        .collect();
    let pre_sched_internal = g.rt.stat(STAT_INTERNAL_BYTES);
    let pre_sched_blocks = g.rt.heap.live_blocks();

    // First spawn allocates INITIAL_CAP = 16.
    for &(p, c) in &closures {
        g.rt.sched_spawn(p, c);
    }
    assert!(g.rt.sched.is_allocated());
    assert_eq!(g.rt.sched.capacity(), INITIAL_CAP as u32);
    assert_eq!(
        g.rt.stat(STAT_INTERNAL_BYTES),
        pre_sched_internal + (INITIAL_CAP * 22) as u32
    );
    assert_eq!(g.rt.heap.live_blocks(), pre_sched_blocks + 1);

    // Drain 6 tasks (so `q_head = 6` in the 16-slot ring), leaving 4 queued at [6..10].
    let mut polled = Vec::new();
    for _ in 0..6 {
        let (id, gen, _) = g.rt.sched_next_poll().unwrap();
        polled.push(id);
        let plan = g.rt.sched_finish_poll(id, gen, true).unwrap();
        g.rt.sched_release_plan(plan);
    }
    assert_eq!(polled, vec![0, 1, 2, 3, 4, 5]);
    assert_eq!(g.rt.sched_ready_count(), 4);

    // Spawn 16 more tasks: the 16-slot ring wraps around `q_head = 6`, then grows 16 -> 32
    // while `q_len > 0` and wrapped! Remaining 4 + 16 = 20 tasks must run in exact FIFO order.
    let mut spawned_order = vec![6u32, 7, 8, 9];
    for _ in 0..16 {
        let p = alloc_leaf_closure(&mut g);
        let c = alloc_leaf_closure(&mut g);
        let pk = g.rt.sched_spawn(p, c);
        spawned_order.push(pk as u32);
    }
    assert_eq!(g.rt.sched.capacity(), (INITIAL_CAP * 2) as u32);
    assert_eq!(g.rt.sched_ready_count(), 20);

    let mut run_order = Vec::new();
    let drained = drive_once(
        &mut g,
        &mut |_g, id, _gen, _poll| {
            run_order.push(id);
            // Park the last 3 tasks so `deinit_sched` cancels live tasks too.
            run_order.len() <= 17
        },
        &mut |_g, _c| {},
    );
    assert_eq!(drained, 20);
    assert_eq!(run_order, spawned_order);
    assert_eq!(g.rt.sched_live_tasks(), 3);

    let post_run_internal = g.rt.stat(STAT_INTERNAL_BYTES);
    let mut cancelled = 0usize;
    deinit_sched(&mut g, &mut |_g, _c| cancelled += 1);
    assert_eq!(cancelled, 3);
    assert!(!g.rt.sched.is_allocated());
    assert_eq!(g.rt.sched.capacity(), 0);
    assert_eq!(g.rt.sched_live_tasks(), 0);
    assert_eq!(
        g.rt.stat(STAT_INTERNAL_BYTES),
        post_run_internal - (INITIAL_CAP * 2 * 22) as u32
    );
    assert_eq!(g.collect(), 0);
    assert_eq!(g.live_objects(), 0);
    // Only the static descriptor table blocks + any debug `livemap` remain; 0 scheduler/closure blocks.
    let after_deinit_blocks = g.rt.heap.live_blocks();
    let after_deinit_internal = g.rt.stat(STAT_INTERNAL_BYTES);

    // Can re-allocate cleanly on a subsequent spawn after deinit, and deinit when all finished.
    let p = alloc_leaf_closure(&mut g);
    let c = alloc_leaf_closure(&mut g);
    g.rt.sched_spawn(p, c);
    assert_eq!(g.rt.sched.capacity(), INITIAL_CAP as u32);
    drive_once(&mut g, &mut |_, _, _, _| true, &mut |_, _| {});
    assert_eq!(g.rt.sched_live_tasks(), 0);
    deinit_sched(&mut g, &mut |_, _| panic!("no live tasks left"));
    assert!(!g.rt.sched.is_allocated());
    assert_eq!(g.rt.stat(STAT_INTERNAL_BYTES), after_deinit_internal);
    assert_eq!(g.live_objects(), 0);
    assert_eq!(g.rt.heap.live_blocks(), after_deinit_blocks);
}

#[test]
fn allocation_failure_at_initial_spawn_and_grow_traps_t_oom() {
    // 1. OOM on the very first lazy allocation traps T_OOM cleanly (not panic) and leaves 0 sched blocks.
    let mut g = SimGuest::standard();
    let p0 = alloc_leaf_closure(&mut g);
    let c0 = alloc_leaf_closure(&mut g);
    let base_internal = g.rt.stat(STAT_INTERNAL_BYTES);
    let base_blocks = g.rt.heap.live_blocks();
    g.rt.heap.fail_next(1);
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        g.rt.sched_spawn(p0, c0);
    }));
    assert_eq!(res.unwrap_err().downcast_ref::<Trap>(), Some(&Trap(T_OOM)));
    assert!(!g.rt.sched.is_allocated());
    assert_eq!(g.rt.sched_live_tasks(), 0);
    assert_eq!(g.rt.stat(STAT_INTERNAL_BYTES), base_internal);
    assert_eq!(g.rt.heap.live_blocks(), base_blocks);
    g.release(p0);
    g.release(c0);
    assert_eq!(g.collect(), 0);
    assert_eq!(g.live_objects(), 0);
    assert_eq!(g.rt.heap.live_blocks(), base_blocks - 2);

    // 2. OOM during table growth (16 -> 32) traps T_OOM cleanly and leaves existing 16 tasks intact.
    let mut g2 = SimGuest::standard();
    for i in 0..INITIAL_CAP {
        let p = alloc_leaf_closure(&mut g2);
        let c = alloc_leaf_closure(&mut g2);
        let pk = g2.rt.sched_spawn(p, c);
        assert_eq!(pk as u32, i as u32);
    }
    assert_eq!(g2.rt.sched.capacity(), INITIAL_CAP as u32);
    let extra_p = alloc_leaf_closure(&mut g2);
    let extra_c = alloc_leaf_closure(&mut g2);
    let before_grow_internal = g2.rt.stat(STAT_INTERNAL_BYTES);
    let before_grow_blocks = g2.rt.heap.live_blocks();
    g2.rt.heap.fail_next(1);
    let res2 = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        g2.rt.sched_spawn(extra_p, extra_c);
    }));
    assert_eq!(res2.unwrap_err().downcast_ref::<Trap>(), Some(&Trap(T_OOM)));
    assert_eq!(g2.rt.sched.capacity(), INITIAL_CAP as u32);
    assert_eq!(g2.rt.sched_live_tasks(), INITIAL_CAP as u32);
    assert_eq!(g2.rt.stat(STAT_INTERNAL_BYTES), before_grow_internal);
    assert_eq!(g2.rt.heap.live_blocks(), before_grow_blocks);

    g2.release(extra_p);
    g2.release(extra_c);
    let mut cancelled = 0usize;
    deinit_sched(&mut g2, &mut |_, _| cancelled += 1);
    assert_eq!(cancelled, INITIAL_CAP);
    assert!(!g2.rt.sched.is_allocated());
    assert_eq!(
        g2.rt.stat(STAT_INTERNAL_BYTES),
        before_grow_internal - (INITIAL_CAP * 22) as u32
    );
    assert_eq!(g2.collect(), 0);
    assert_eq!(g2.live_objects(), 0);
    assert_eq!(g2.rt.heap.live_blocks(), before_grow_blocks - 3 - (INITIAL_CAP * 2));
}
