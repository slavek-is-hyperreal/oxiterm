//! A minimal single-threaded executor for the OxiPerf async twins (std only, no Tokio, no crates).
//!
//! Tasks are boxed futures in a slab, woken through a FIFO ready queue; `spawn` returns a `JoinHandle` that is itself a
//! future (the task's result). Dropping a `JoinHandle` of an unfinished task cancels the task (its future is dropped, so
//! the destructors of its locals run: the Rust spelling of "not resumed, then `defer`"), which gives the scope rule
//! "leaving a scope cancels what was not awaited". Included with `#[path]` by every `async_*` twin.

#![allow(dead_code)]

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};

type Task = Pin<Box<dyn Future<Output = ()>>>;

struct Queue(Mutex<VecDeque<usize>>);

struct TaskWaker {
    id: usize,
    queue: Arc<Queue>,
}

impl Wake for TaskWaker {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }
    fn wake_by_ref(self: &Arc<Self>) {
        self.queue.0.lock().unwrap().push_back(self.id);
    }
}

struct Slot {
    task: Option<Task>,
    waker: Option<Waker>,
    live: bool,
}

pub struct Exec {
    slots: RefCell<Vec<Slot>>,
    free: RefCell<Vec<usize>>,
    queue: Arc<Queue>,
}

thread_local! {
    static CUR: RefCell<Option<Rc<Exec>>> = const { RefCell::new(None) };
}

fn current() -> Rc<Exec> {
    CUR.with(|c| c.borrow().clone().expect("spawn outside of block_on"))
}

struct JoinState<T> {
    value: RefCell<Option<T>>,
    waiter: RefCell<Option<Waker>>,
    done: Cell<bool>,
    id: Cell<usize>,
}

pub struct JoinHandle<T> {
    st: Rc<JoinState<T>>,
}

impl<T> Future for JoinHandle<T> {
    type Output = T;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
        if let Some(v) = self.st.value.borrow_mut().take() {
            return Poll::Ready(v);
        }
        *self.st.waiter.borrow_mut() = Some(cx.waker().clone());
        Poll::Pending
    }
}

impl<T> JoinHandle<T> {
    /// Cancel the task: it is not polled again and its future is dropped (locals and guards are released).
    pub fn cancel(self) {
        drop(self);
    }
}

impl<T> Drop for JoinHandle<T> {
    fn drop(&mut self) {
        if !self.st.done.get() {
            let ex = current();
            let t = {
                let mut slots = ex.slots.borrow_mut();
                slots.get_mut(self.st.id.get()).and_then(|s| s.task.take())
            };
            drop(t);
        }
    }
}

pub fn spawn<T: 'static, F: Future<Output = T> + 'static>(f: F) -> JoinHandle<T> {
    let ex = current();
    let st = Rc::new(JoinState { value: RefCell::new(None), waiter: RefCell::new(None), done: Cell::new(false), id: Cell::new(0) });
    let st2 = st.clone();
    let task: Task = Box::pin(async move {
        let v = f.await;
        *st2.value.borrow_mut() = Some(v);
        st2.done.set(true);
        if let Some(w) = st2.waiter.borrow_mut().take() {
            w.wake();
        }
    });
    let id = match ex.free.borrow_mut().pop() {
        Some(id) => id,
        None => {
            let mut slots = ex.slots.borrow_mut();
            slots.push(Slot { task: None, waker: None, live: false });
            slots.len() - 1
        }
    };
    st.id.set(id);
    {
        let mut slots = ex.slots.borrow_mut();
        let s = &mut slots[id];
        s.task = Some(task);
        s.waker = Some(Waker::from(Arc::new(TaskWaker { id, queue: ex.queue.clone() })));
        s.live = true;
    }
    ex.queue.0.lock().unwrap().push_back(id);
    JoinHandle { st }
}

/// The yield every twin uses: spawn a trivial task and wait for it (what the OxiScript `pause()` does with a scope).
pub async fn pause() {
    spawn(async {}).await;
}

/// Run `f` as the root task and drive the scheduler until nothing is ready; returns the root's result.
pub fn block_on<T: 'static, F: Future<Output = T> + 'static>(f: F) -> T {
    let ex = Rc::new(Exec { slots: RefCell::new(Vec::new()), free: RefCell::new(Vec::new()), queue: Arc::new(Queue(Mutex::new(VecDeque::new()))) });
    CUR.with(|c| *c.borrow_mut() = Some(ex.clone()));
    let root = spawn(f);
    loop {
        let id = match ex.queue.0.lock().unwrap().pop_front() {
            Some(id) => id,
            None => break,
        };
        let (task, waker) = {
            let mut slots = ex.slots.borrow_mut();
            let s = &mut slots[id];
            (s.task.take(), s.waker.clone())
        };
        let (Some(mut task), Some(waker)) = (task, waker) else { continue };
        let mut cx = Context::from_waker(&waker);
        match task.as_mut().poll(&mut cx) {
            Poll::Pending => {
                let mut slots = ex.slots.borrow_mut();
                // a task cancelled while it ran (its own handle dropped inside it) must not come back
                if slots[id].live {
                    slots[id].task = Some(task);
                }
            }
            Poll::Ready(()) => {
                let mut slots = ex.slots.borrow_mut();
                slots[id].live = false;
                slots[id].waker = None;
                drop(slots);
                ex.free.borrow_mut().push(id);
            }
        }
    }
    let out = root.st.value.borrow_mut().take().expect("the root task did not finish");
    root.st.done.set(true);
    drop(root);
    CUR.with(|c| *c.borrow_mut() = None);
    out
}
