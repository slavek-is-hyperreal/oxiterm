//! Cooperative FIFO task scheduler for OxiScript async runtime (stage 8.4a step A1).
//!
//! Pure `no_std`, lazy runtime-heap allocation: zero static data and zero heap
//! allocations until the first `oxi_sched_spawn`. Grows exponentially from
//! [`INITIAL_CAP`] (`16`) up to [`MAX_TASKS`] (`1024`) inside one contiguous
//! 8-aligned block (`slots` + `queue` + `free_stack`), and frees the block back
//! on `oxi_sched_deinit`. Re-entrant closure invocations (`poll` / `cancel`)
//! execute outside `&mut Rt` borrows via short step transitions.

use crate::heap::Heap;
use crate::rt::{Rt, T_NULL, T_OOM};

/// Maximum concurrent tasks in one instance (spec AS-38 / A-42).
pub const MAX_TASKS: usize = 1024;
/// Initial slot/queue capacity allocated lazily on the first `spawn`.
/// Power of two and multiple of 4 so sub-arrays stay aligned and `22 * cap` is 8-aligned.
pub const INITIAL_CAP: usize = 16;
/// Maximum task polls executed in one `oxi_sched_drain` turn (spec AS-16 / A-42).
pub const MAX_POLLS_PER_TURN: u32 = 64;

const SLOT_FREE: u8 = 0;
const SLOT_WAITING: u8 = 1;
const SLOT_QUEUED: u8 = 2;
const SLOT_POLLING: u8 = 3;

const SLOT_BYTES: u32 = 16;
const SLOT_OFF_FLAGS: u32 = 0;
const SLOT_OFF_GEN: u32 = 4;
const SLOT_OFF_POLL: u32 = 8;
const SLOT_OFF_CANCEL: u32 = 12;

const FLAG_STATE_MASK: u32 = 0xFF;
const FLAG_WAKE_PENDING: u32 = 1 << 8;
const FLAG_CANCEL_REQUESTED: u32 = 1 << 9;

/// Bytes per task capacity in the single contiguous scheduler block:
/// `16` (slot) + `4` (queue entry) + `2` (free_stack u16) = `22` bytes.
const BYTES_PER_SLOT: u32 = 22;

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

/// Pure task-table and ready-queue state stored inside [`Rt`].
/// All fields initialise to zero so `Sched::new()` contributes 0 bytes to `.data`.
pub struct Sched {
    buf: u32,
    cap: u16,
    free_top: u16,
    q_head: u16,
    q_len: u16,
    live_tasks: u32,
    cur_id: u32,
    cur_gen: u32,
    in_deinit: bool,
    deinit_cursor: u16,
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
            buf: 0,
            cap: 0,
            free_top: 0,
            q_head: 0,
            q_len: 0,
            live_tasks: 0,
            cur_id: 0,
            cur_gen: 0,
            in_deinit: false,
            deinit_cursor: 0,
        }
    }

    #[inline]
    pub const fn cur_id(&self) -> u32 {
        if self.cur_gen == 0 {
            u32::MAX
        } else {
            self.cur_id
        }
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
    pub const fn capacity(&self) -> u32 {
        self.cap as u32
    }

    #[inline]
    pub const fn is_allocated(&self) -> bool {
        self.buf != 0
    }

    #[inline]
    pub const fn in_deinit(&self) -> bool {
        self.in_deinit
    }

    #[inline]
    const fn slot_addr(&self, id: u32) -> u32 {
        self.buf + id * SLOT_BYTES
    }

    #[inline]
    const fn queue_base(&self) -> u32 {
        self.buf + (self.cap as u32) * SLOT_BYTES
    }

    #[inline]
    const fn free_base(&self) -> u32 {
        self.buf + (self.cap as u32) * (SLOT_BYTES + 4)
    }

    #[inline]
    fn free_get<H: Heap>(&self, heap: &H, idx: u16) -> u16 {
        let word_addr = self.free_base() + u32::from(idx & !1) * 2;
        let shift = u32::from(idx & 1) * 16;
        ((heap.ld32(word_addr) >> shift) & 0xFFFF) as u16
    }

    #[inline]
    fn free_set<H: Heap>(&self, heap: &mut H, idx: u16, val: u16) {
        let word_addr = self.free_base() + u32::from(idx & !1) * 2;
        let shift = u32::from(idx & 1) * 16;
        let w = heap.ld32(word_addr);
        let mask = 0xFFFFu32 << shift;
        heap.st32(word_addr, (w & !mask) | (u32::from(val) << shift));
    }

    /// True if `spawn` needs a fresh allocation or table growth.
    #[inline]
    pub const fn needs_slot_alloc(&self) -> bool {
        self.free_top == 0
    }

    /// Returns `(old_buf, old_bytes, new_bytes)` for the next capacity step,
    /// or `None` if already at `MAX_TASKS`.
    pub const fn next_alloc_sizes(&self) -> Option<(u32, u32, u32)> {
        let old_cap = self.cap as usize;
        if old_cap >= MAX_TASKS {
            return None;
        }
        let new_cap = if old_cap == 0 {
            INITIAL_CAP
        } else {
            let doubled = old_cap * 2;
            if doubled > MAX_TASKS {
                MAX_TASKS
            } else {
                doubled
            }
        };
        Some((
            self.buf,
            (old_cap as u32) * BYTES_PER_SLOT,
            (new_cap as u32) * BYTES_PER_SLOT,
        ))
    }

    /// Install a freshly allocated zeroed block of `next_alloc_sizes().unwrap().2` bytes,
    /// migrating any live slots and queued task IDs from the previous block.
    pub fn install_buf<H: Heap>(&mut self, heap: &mut H, new_buf: u32) {
        debug_assert!(self.free_top == 0 && new_buf != 0);
        let old_cap = self.cap as usize;
        let new_cap = if old_cap == 0 {
            INITIAL_CAP
        } else {
            (old_cap * 2).min(MAX_TASKS)
        };
        if self.buf != 0 {
            heap.copy(new_buf, self.buf, (old_cap as u32) * SLOT_BYTES);
            if self.q_len > 0 {
                let old_q = self.queue_base();
                let new_q = new_buf + (new_cap as u32) * SLOT_BYTES;
                let head = usize::from(self.q_head);
                let len = usize::from(self.q_len);
                let first = (old_cap - head).min(len);
                heap.copy(new_q, old_q + (head as u32) * 4, (first as u32) * 4);
                if len > first {
                    heap.copy(new_q + (first as u32) * 4, old_q, ((len - first) as u32) * 4);
                }
            }
            self.q_head = 0;
        }
        for id in old_cap..new_cap {
            heap.st32(new_buf + (id as u32) * SLOT_BYTES + SLOT_OFF_GEN, 1);
        }
        self.buf = new_buf;
        self.cap = new_cap as u16;
        let added = new_cap - old_cap;
        for k in 0..added {
            self.free_set(heap, k as u16, (new_cap - 1 - k) as u16);
        }
        self.free_top = added as u16;
    }

    #[inline]
    fn enqueue<H: Heap>(&mut self, heap: &mut H, id: u32) {
        debug_assert!(self.q_len < self.cap);
        let mask = usize::from(self.cap) - 1;
        let tail = (usize::from(self.q_head) + usize::from(self.q_len)) & mask;
        heap.st32(self.queue_base() + (tail as u32) * 4, id);
        self.q_len += 1;
    }

    #[inline]
    fn dequeue<H: Heap>(&mut self, heap: &H) -> Option<u32> {
        if self.q_len == 0 {
            return None;
        }
        let mask = usize::from(self.cap) - 1;
        let id = heap.ld32(self.queue_base() + u32::from(self.q_head) * 4);
        self.q_head = ((usize::from(self.q_head) + 1) & mask) as u16;
        self.q_len -= 1;
        Some(id)
    }

    fn remove_from_queue<H: Heap>(&mut self, heap: &mut H, id: u32) {
        let len = usize::from(self.q_len);
        let mask = usize::from(self.cap) - 1;
        let head = usize::from(self.q_head);
        let qbase = self.queue_base();
        let mut found = None;
        for off in 0..len {
            let idx = (head + off) & mask;
            if heap.ld32(qbase + (idx as u32) * 4) == id {
                found = Some(off);
                break;
            }
        }
        let Some(pos) = found else {
            return;
        };
        for off in pos..len - 1 {
            let dst = (head + off) & mask;
            let src = (head + off + 1) & mask;
            let val = heap.ld32(qbase + (src as u32) * 4);
            heap.st32(qbase + (dst as u32) * 4, val);
        }
        self.q_len -= 1;
    }

    fn retire_slot<H: Heap>(
        &mut self,
        heap: &mut H,
        id: u32,
        invoke_cancel_flag: bool,
    ) -> RetirePlan {
        let a = self.slot_addr(id);
        let poll = heap.ld32(a + SLOT_OFF_POLL);
        let cancel = heap.ld32(a + SLOT_OFF_CANCEL);
        let gen = heap.ld32(a + SLOT_OFF_GEN);
        heap.st32(a + SLOT_OFF_FLAGS, u32::from(SLOT_FREE));
        heap.st32(a + SLOT_OFF_POLL, 0);
        heap.st32(a + SLOT_OFF_CANCEL, 0);
        heap.st32(a + SLOT_OFF_GEN, bump_gen(gen));
        self.free_set(heap, self.free_top, id as u16);
        self.free_top += 1;
        self.live_tasks -= 1;
        RetirePlan {
            release_poll: poll,
            release_cancel: cancel,
            invoke_cancel: if invoke_cancel_flag { cancel } else { 0 },
        }
    }

    /// Spawn a queued task taking ownership of one ref each to `poll` and `cancel`.
    /// Requires a non-full slot table (see [`Self::needs_slot_alloc`] / [`Self::install_buf`]).
    pub fn spawn<H: Heap>(&mut self, heap: &mut H, poll: u32, cancel: u32) -> Option<(u32, u32)> {
        if self.in_deinit || self.buf == 0 || self.free_top == 0 {
            return None;
        }
        self.free_top -= 1;
        let id = u32::from(self.free_get(heap, self.free_top));
        let a = self.slot_addr(id);
        debug_assert_eq!(
            heap.ld32(a + SLOT_OFF_FLAGS) & FLAG_STATE_MASK,
            u32::from(SLOT_FREE)
        );
        let gen = heap.ld32(a + SLOT_OFF_GEN);
        heap.st32(a + SLOT_OFF_FLAGS, u32::from(SLOT_QUEUED));
        heap.st32(a + SLOT_OFF_POLL, poll);
        heap.st32(a + SLOT_OFF_CANCEL, cancel);
        self.enqueue(heap, id);
        self.live_tasks += 1;
        Some((id, gen))
    }

    /// Wake a task iff `id < cap`, live, and `slot.gen == gen`.
    /// Stale or dead wakes are silent no-ops; waking an already-queued task is idempotent.
    pub fn wake<H: Heap>(&mut self, heap: &mut H, id: u32, gen: u32) {
        if self.in_deinit || self.buf == 0 || id >= u32::from(self.cap) {
            return;
        }
        let a = self.slot_addr(id);
        if heap.ld32(a + SLOT_OFF_GEN) != gen {
            return;
        }
        let flags = heap.ld32(a + SLOT_OFF_FLAGS);
        let state = (flags & FLAG_STATE_MASK) as u8;
        if state == SLOT_FREE {
            return;
        }
        match state {
            SLOT_WAITING => {
                heap.st32(
                    a + SLOT_OFF_FLAGS,
                    (flags & !FLAG_STATE_MASK) | u32::from(SLOT_QUEUED),
                );
                self.enqueue(heap, id);
            }
            SLOT_POLLING => {
                heap.st32(a + SLOT_OFF_FLAGS, flags | FLAG_WAKE_PENDING);
            }
            SLOT_QUEUED | SLOT_FREE => {}
            _ => {}
        }
    }

    /// Request cancellation of task `(id, gen)`. Stale or dead handles are no-ops.
    /// If currently polling, marks `cancel_requested` and defers retirement to `finish_poll`.
    pub fn begin_cancel<H: Heap>(&mut self, heap: &mut H, id: u32, gen: u32) -> Option<RetirePlan> {
        if self.buf == 0 || id >= u32::from(self.cap) {
            return None;
        }
        let a = self.slot_addr(id);
        if heap.ld32(a + SLOT_OFF_GEN) != gen {
            return None;
        }
        let flags = heap.ld32(a + SLOT_OFF_FLAGS);
        let state = (flags & FLAG_STATE_MASK) as u8;
        if state == SLOT_FREE {
            return None;
        }
        if state == SLOT_POLLING {
            heap.st32(
                a + SLOT_OFF_FLAGS,
                (flags | FLAG_CANCEL_REQUESTED) & !FLAG_WAKE_PENDING,
            );
            return None;
        }
        if state == SLOT_QUEUED {
            self.remove_from_queue(heap, id);
        }
        Some(self.retire_slot(heap, id, true))
    }

    /// Pop the next ready task in FIFO order and transition it to `POLLING`.
    /// Returns `(id, gen, poll_closure)`.
    pub fn next_poll<H: Heap>(&mut self, heap: &mut H) -> Option<(u32, u32, u32)> {
        if self.in_deinit || self.buf == 0 {
            return None;
        }
        let id = self.dequeue(heap)?;
        let a = self.slot_addr(id);
        let flags = heap.ld32(a + SLOT_OFF_FLAGS);
        debug_assert_eq!(flags & FLAG_STATE_MASK, u32::from(SLOT_QUEUED));
        heap.st32(a + SLOT_OFF_FLAGS, u32::from(SLOT_POLLING));
        let gen = heap.ld32(a + SLOT_OFF_GEN);
        let poll = heap.ld32(a + SLOT_OFF_POLL);
        self.cur_id = id;
        self.cur_gen = gen;
        Some((id, gen, poll))
    }

    /// Complete one poll step of `(id, gen)` where `done` indicates `poll` returned non-zero.
    /// Returns retirement work if the task completed or was cancelled while polling.
    pub fn finish_poll<H: Heap>(
        &mut self,
        heap: &mut H,
        id: u32,
        gen: u32,
        done: bool,
    ) -> Option<RetirePlan> {
        self.cur_id = 0;
        self.cur_gen = 0;
        if self.buf == 0 || id >= u32::from(self.cap) {
            return None;
        }
        let a = self.slot_addr(id);
        if heap.ld32(a + SLOT_OFF_GEN) != gen {
            return None;
        }
        let flags = heap.ld32(a + SLOT_OFF_FLAGS);
        if (flags & FLAG_STATE_MASK) as u8 != SLOT_POLLING {
            return None;
        }
        if (flags & FLAG_CANCEL_REQUESTED) != 0 || done {
            let invoke_cancel = (flags & FLAG_CANCEL_REQUESTED) != 0;
            return Some(self.retire_slot(heap, id, invoke_cancel));
        }
        if (flags & FLAG_WAKE_PENDING) != 0 {
            heap.st32(a + SLOT_OFF_FLAGS, u32::from(SLOT_QUEUED));
            self.enqueue(heap, id);
        } else {
            heap.st32(a + SLOT_OFF_FLAGS, u32::from(SLOT_WAITING));
        }
        None
    }

    /// Begin instance shutdown cancellation of all surviving tasks.
    pub fn begin_deinit(&mut self) {
        self.q_head = 0;
        self.q_len = 0;
        self.cur_id = 0;
        self.cur_gen = 0;
        self.deinit_cursor = 0;
        self.in_deinit = self.buf != 0;
    }

    /// Pop the next live task during shutdown.
    pub fn next_deinit_task<H: Heap>(&mut self, heap: &mut H) -> Option<RetirePlan> {
        if !self.in_deinit || self.buf == 0 {
            self.in_deinit = false;
            return None;
        }
        if self.live_tasks > 0 {
            while self.deinit_cursor < self.cap {
                let id = self.deinit_cursor;
                self.deinit_cursor += 1;
                let a = self.slot_addr(u32::from(id));
                if (heap.ld32(a + SLOT_OFF_FLAGS) & FLAG_STATE_MASK) as u8 != SLOT_FREE {
                    return Some(self.retire_slot(heap, u32::from(id), true));
                }
            }
        }
        self.in_deinit = false;
        None
    }

    /// Release ownership of the backing buffer after deinit completes.
    pub fn take_buf(&mut self) -> Option<(u32, u32)> {
        if self.buf == 0 {
            return None;
        }
        let ptr = self.buf;
        let bytes = u32::from(self.cap) * BYTES_PER_SLOT;
        self.buf = 0;
        self.cap = 0;
        self.free_top = 0;
        self.q_head = 0;
        self.q_len = 0;
        self.deinit_cursor = 0;
        self.in_deinit = false;
        Some((ptr, bytes))
    }
}

impl Default for Sched {
    fn default() -> Self {
        Self::new()
    }
}

impl<H: Heap> Rt<H> {
    /// Spawn a new task in the scheduler. Traps `T_NULL` if `poll == 0`,
    /// or `T_OOM` if `MAX_TASKS` is exceeded or scheduler buffer allocation fails.
    pub fn sched_spawn(&mut self, poll: u32, cancel: u32) -> u64 {
        if poll == 0 {
            self.heap.trap(T_NULL);
        }
        if self.sched.in_deinit() {
            self.heap.trap(T_OOM);
        }
        if self.sched.needs_slot_alloc() {
            let Some((old_buf, old_bytes, new_bytes)) = self.sched.next_alloc_sizes() else {
                self.heap.trap(T_OOM);
            };
            let new_buf = self.alloc_internal_buf(new_bytes);
            if new_buf == 0 {
                self.heap.trap(T_OOM);
            }
            self.sched.install_buf(&mut self.heap, new_buf);
            if old_buf != 0 {
                self.free_internal_buf(old_buf, old_bytes);
            }
        }
        let Some((id, gen)) = self.sched.spawn(&mut self.heap, poll, cancel) else {
            self.heap.trap(T_OOM);
        };
        pack_task_id(id, gen)
    }

    #[inline]
    pub fn sched_wake(&mut self, id: u32, gen: u32) {
        self.sched.wake(&mut self.heap, id, gen);
    }

    #[inline]
    pub fn sched_begin_cancel(&mut self, id: u32, gen: u32) -> Option<RetirePlan> {
        self.sched.begin_cancel(&mut self.heap, id, gen)
    }

    #[inline]
    pub fn sched_next_poll(&mut self) -> Option<(u32, u32, u32)> {
        self.sched.next_poll(&mut self.heap)
    }

    #[inline]
    pub fn sched_finish_poll(&mut self, id: u32, gen: u32, done: bool) -> Option<RetirePlan> {
        self.sched.finish_poll(&mut self.heap, id, gen, done)
    }

    #[inline]
    pub fn sched_begin_deinit(&mut self) {
        self.sched.begin_deinit();
    }

    /// Pop the next live task during shutdown, freeing the scheduler backing
    /// buffer once no tasks remain.
    pub fn sched_next_deinit_task(&mut self) -> Option<RetirePlan> {
        if let Some(plan) = self.sched.next_deinit_task(&mut self.heap) {
            return Some(plan);
        }
        if let Some((ptr, bytes)) = self.sched.take_buf() {
            self.free_internal_buf(ptr, bytes);
        }
        None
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
