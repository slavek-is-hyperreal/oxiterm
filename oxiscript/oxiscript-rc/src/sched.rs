//! Cooperative FIFO task scheduler for OxiScript async runtime (stage 8.4a step A1).
//!
//! Pure `no_std`, zero heap allocations: fixed slot table (`MAX_TASKS = 1024`)
//! with generational slot tokens (`gen >= 1`) and a circular FIFO ready queue
//! (`MAX_POLLS_PER_TURN = 64`). Re-entrant closure invocations (`poll` / `cancel`)
//! execute outside `&mut Rt` borrows via short step transitions.

use crate::heap::Heap;
use crate::rt::{Rt, T_NULL, T_OOM};

/// Maximum concurrent tasks in one instance (spec AS-38 / A-42).
pub const MAX_TASKS: usize = 1024;
/// Maximum task polls executed in one `oxi_sched_drain` turn (spec AS-16 / A-42).
pub const MAX_POLLS_PER_TURN: u32 = 64;

const SLOT_FREE: u8 = 0;
const SLOT_WAITING: u8 = 1;
const SLOT_QUEUED: u8 = 2;
const SLOT_POLLING: u8 = 3;

#[derive(Clone, Copy)]
struct TaskSlot {
    state: u8,
    wake_pending: bool,
    cancel_requested: bool,
    gen: u32,
    poll: u32,
    cancel: u32,
}

impl TaskSlot {
    const fn empty() -> Self {
        Self {
            state: SLOT_FREE,
            wake_pending: false,
            cancel_requested: false,
            gen: 1,
            poll: 0,
            cancel: 0,
        }
    }
}

#[inline]
const fn bump_gen(gen: u32) -> u32 {
    let next = gen.wrapping_add(1);
    if next == 0 {
        1
    } else {
        next
    }
}

/// Pack `(id, gen)` into a single `u64` across the `extern "C"` boundary
/// (`gen` in upper 32 bits, `id` in lower 32 bits).
#[inline]
pub const fn pack_task_id(id: u32, gen: u32) -> u64 {
    ((gen as u64) << 32) | (id as u64)
}

const fn init_free_stack() -> [u16; MAX_TASKS] {
    let mut stack = [0u16; MAX_TASKS];
    let mut i = 0;
    while i < MAX_TASKS {
        stack[i] = (MAX_TASKS - 1 - i) as u16;
        i += 1;
    }
    stack
}

/// Pure task-table and ready-queue state machine stored inside [`Rt`].
pub struct Sched {
    slots: [TaskSlot; MAX_TASKS],
    free_stack: [u16; MAX_TASKS],
    free_top: u16,
    queue: [u32; MAX_TASKS],
    q_head: u16,
    q_len: u16,
    live_tasks: u32,
    cur_id: u32,
    cur_gen: u32,
    in_deinit: bool,
    deinit_cursor: usize,
}

/// Retirement work returned after a task leaves the scheduler table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetirePlan {
    pub release_poll: u32,
    pub release_cancel: u32,
    pub invoke_cancel: u32,
}

impl Sched {
    pub const fn new() -> Self {
        Self {
            slots: [TaskSlot::empty(); MAX_TASKS],
            free_stack: init_free_stack(),
            free_top: MAX_TASKS as u16,
            queue: [0u32; MAX_TASKS],
            q_head: 0,
            q_len: 0,
            live_tasks: 0,
            cur_id: u32::MAX,
            cur_gen: 0,
            in_deinit: false,
            deinit_cursor: 0,
        }
    }

    #[inline]
    pub const fn cur_id(&self) -> u32 {
        self.cur_id
    }

    #[inline]
    pub const fn cur_gen(&self) -> u32 {
        self.cur_gen
    }

    #[inline]
    pub const fn ready_count(&self) -> u32 {
        self.q_len as u32
    }

    #[inline]
    pub const fn live_tasks(&self) -> u32 {
        self.live_tasks
    }

    #[inline]
    fn enqueue(&mut self, id: u32) {
        debug_assert!((self.q_len as usize) < MAX_TASKS);
        let tail = (self.q_head as usize + self.q_len as usize) % MAX_TASKS;
        self.queue[tail] = id;
        self.q_len += 1;
    }

    #[inline]
    fn dequeue(&mut self) -> Option<u32> {
        if self.q_len == 0 {
            return None;
        }
        let id = self.queue[self.q_head as usize];
        self.q_head = ((self.q_head as usize + 1) % MAX_TASKS) as u16;
        self.q_len -= 1;
        Some(id)
    }

    fn remove_from_queue(&mut self, id: u32) {
        let len = self.q_len as usize;
        let head = self.q_head as usize;
        let mut found = None;
        for off in 0..len {
            let idx = (head + off) % MAX_TASKS;
            if self.queue[idx] == id {
                found = Some(off);
                break;
            }
        }
        let Some(pos) = found else {
            return;
        };
        for off in pos..len - 1 {
            let dst = (head + off) % MAX_TASKS;
            let src = (head + off + 1) % MAX_TASKS;
            self.queue[dst] = self.queue[src];
        }
        self.q_len -= 1;
    }

    fn retire_slot(&mut self, id: u32, invoke_cancel_flag: bool) -> RetirePlan {
        let slot = &mut self.slots[id as usize];
        let poll = slot.poll;
        let cancel = slot.cancel;
        slot.state = SLOT_FREE;
        slot.wake_pending = false;
        slot.cancel_requested = false;
        slot.poll = 0;
        slot.cancel = 0;
        slot.gen = bump_gen(slot.gen);
        self.free_stack[self.free_top as usize] = id as u16;
        self.free_top += 1;
        self.live_tasks -= 1;
        RetirePlan {
            release_poll: poll,
            release_cancel: cancel,
            invoke_cancel: if invoke_cancel_flag { cancel } else { 0 },
        }
    }

    /// Spawn a queued task taking ownership of one ref each to `poll` and `cancel`.
    /// Returns `None` if the task table (`MAX_TASKS = 1024`) is full or during deinit.
    pub fn spawn(&mut self, poll: u32, cancel: u32) -> Option<(u32, u32)> {
        if self.in_deinit || self.free_top == 0 {
            return None;
        }
        self.free_top -= 1;
        let id = u32::from(self.free_stack[self.free_top as usize]);
        let slot = &mut self.slots[id as usize];
        debug_assert_eq!(slot.state, SLOT_FREE);
        let gen = slot.gen;
        slot.state = SLOT_QUEUED;
        slot.wake_pending = false;
        slot.cancel_requested = false;
        slot.poll = poll;
        slot.cancel = cancel;
        self.enqueue(id);
        self.live_tasks += 1;
        Some((id, gen))
    }

    /// Wake a task iff `id < MAX_TASKS`, live, and `slot.gen == gen`.
    /// Stale or dead wakes are silent no-ops; waking an already-queued task is idempotent.
    pub fn wake(&mut self, id: u32, gen: u32) {
        if self.in_deinit || id >= MAX_TASKS as u32 {
            return;
        }
        let slot = &mut self.slots[id as usize];
        if slot.gen != gen || slot.state == SLOT_FREE {
            return;
        }
        match slot.state {
            SLOT_WAITING => {
                slot.state = SLOT_QUEUED;
                self.enqueue(id);
            }
            SLOT_POLLING => {
                slot.wake_pending = true;
            }
            SLOT_QUEUED | SLOT_FREE => {}
            _ => {}
        }
    }

    /// Request cancellation of task `(id, gen)`. Stale or dead handles are no-ops.
    /// If currently polling, marks `cancel_requested` and defers retirement to `finish_poll`.
    pub fn begin_cancel(&mut self, id: u32, gen: u32) -> Option<RetirePlan> {
        if id >= MAX_TASKS as u32 {
            return None;
        }
        let slot = &mut self.slots[id as usize];
        if slot.gen != gen || slot.state == SLOT_FREE {
            return None;
        }
        if slot.state == SLOT_POLLING {
            slot.cancel_requested = true;
            slot.wake_pending = false;
            return None;
        }
        if slot.state == SLOT_QUEUED {
            self.remove_from_queue(id);
        }
        Some(self.retire_slot(id, true))
    }

    /// Pop the next ready task in FIFO order and transition it to `POLLING`.
    /// Returns `(id, gen, poll_closure)`.
    pub fn next_poll(&mut self) -> Option<(u32, u32, u32)> {
        if self.in_deinit {
            return None;
        }
        let id = self.dequeue()?;
        let slot = &mut self.slots[id as usize];
        debug_assert_eq!(slot.state, SLOT_QUEUED);
        slot.state = SLOT_POLLING;
        slot.wake_pending = false;
        slot.cancel_requested = false;
        self.cur_id = id;
        self.cur_gen = slot.gen;
        Some((id, slot.gen, slot.poll))
    }

    /// Complete one poll step of `(id, gen)` where `done` indicates `poll` returned non-zero.
    /// Returns retirement work if the task completed or was cancelled while polling.
    pub fn finish_poll(&mut self, id: u32, gen: u32, done: bool) -> Option<RetirePlan> {
        self.cur_id = u32::MAX;
        self.cur_gen = 0;
        let slot = &mut self.slots[id as usize];
        if slot.gen != gen || slot.state != SLOT_POLLING {
            return None;
        }
        if slot.cancel_requested || done {
            let invoke_cancel = slot.cancel_requested;
            return Some(self.retire_slot(id, invoke_cancel));
        }
        if slot.wake_pending {
            slot.wake_pending = false;
            slot.state = SLOT_QUEUED;
            self.enqueue(id);
        } else {
            slot.state = SLOT_WAITING;
        }
        None
    }

    /// Begin instance shutdown cancellation of all surviving tasks.
    pub fn begin_deinit(&mut self) {
        self.in_deinit = true;
        self.q_head = 0;
        self.q_len = 0;
        self.cur_id = u32::MAX;
        self.cur_gen = 0;
        self.deinit_cursor = 0;
    }

    /// Pop the next live task during shutdown.
    pub fn next_deinit_task(&mut self) -> Option<RetirePlan> {
        while self.deinit_cursor < MAX_TASKS {
            let id = self.deinit_cursor;
            self.deinit_cursor += 1;
            if self.slots[id].state != SLOT_FREE {
                return Some(self.retire_slot(id as u32, true));
            }
        }
        self.in_deinit = false;
        None
    }
}

impl Default for Sched {
    fn default() -> Self {
        Self::new()
    }
}

impl<H: Heap> Rt<H> {
    /// Spawn a new task in the scheduler. Traps `T_NULL` if `poll == 0`,
    /// or `T_OOM` if `MAX_TASKS` is exceeded.
    pub fn sched_spawn(&mut self, poll: u32, cancel: u32) -> u64 {
        if poll == 0 {
            self.heap.trap(T_NULL);
        }
        let Some((id, gen)) = self.sched.spawn(poll, cancel) else {
            self.heap.trap(T_OOM);
        };
        pack_task_id(id, gen)
    }

    #[inline]
    pub fn sched_wake(&mut self, id: u32, gen: u32) {
        self.sched.wake(id, gen);
    }

    #[inline]
    pub fn sched_cur_id(&self) -> u32 {
        self.sched.cur_id()
    }

    #[inline]
    pub fn sched_cur_gen(&self) -> u32 {
        self.sched.cur_gen()
    }

    #[inline]
    pub fn sched_ready_count(&self) -> u32 {
        self.sched.ready_count()
    }

    #[inline]
    pub fn sched_live_tasks(&self) -> u32 {
        self.sched.live_tasks()
    }

    #[inline]
    pub fn sched_release_plan(&mut self, plan: RetirePlan) {
        if plan.release_poll != 0 {
            self.release(plan.release_poll);
        }
        if plan.release_cancel != 0 {
            self.release(plan.release_cancel);
        }
    }
}
