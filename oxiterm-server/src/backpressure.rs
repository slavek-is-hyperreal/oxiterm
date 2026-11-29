//! Backpressure-aware bounded message channel.
//!
//! Provides a channel that drops the oldest frame on capacity overflow to prevent
//! memory leakage under high latency, supporting asynchronous, blocking, and timed receives.

use std::collections::VecDeque;
use std::sync::Arc;
use parking_lot::{Mutex, Condvar};
use tokio::sync::Notify;

/// Outcome of attempting to send a message through the channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendResult {
    /// Message successfully pushed to the queue.
    Sent,
    /// Message was sent, but the oldest message in the queue was dropped to fit capacity.
    Dropped,
    /// The channel has been closed; message was rejected.
    Closed,
}

struct ChannelInner<T> {
    queue: VecDeque<T>,
    capacity: usize,
    closed: bool,
    /// Out-of-band wake flag so a caller whose `try_send` was dropped on a full queue (or that
    /// mutated side-channel state like `resize_debouncer`) can still wake a sleeping receiver.
    woken: bool,
}

/// A multi-sender, single-receiver channel enforcing real backpressure by dropping the oldest frame on overflow.
///
/// Anchored by spec [S5-47].
#[derive(Clone)]
pub struct BoundedFrameChannel<T> {
    inner: Arc<(Mutex<ChannelInner<T>>, Condvar)>,
    notify: Arc<Notify>,
    senders: Arc<()>,
}

/// Receiving handle for the bounded frame channel.
pub struct Receiver<T> {
    inner: Arc<(Mutex<ChannelInner<T>>, Condvar)>,
    notify: Arc<Notify>,
}

impl<T: Send + 'static> BoundedFrameChannel<T> {
    /// Creates a new bounded frame channel with the specified capacity.
    pub fn new(capacity: usize) -> (Self, Receiver<T>) {
        let capacity = capacity.max(1);
        let inner = Arc::new((
            Mutex::new(ChannelInner {
                queue: VecDeque::with_capacity(capacity),
                capacity,
                closed: false,
                woken: false,
            }),
            Condvar::new()
        ));
        let notify = Arc::new(Notify::new());
        let senders = Arc::new(());
        
        let tx = Self { inner: inner.clone(), notify: notify.clone(), senders };
        let rx = Receiver { inner, notify };
        
        (tx, rx)
    }

    /// Attempts to enqueue a message. Drops the oldest message if the queue is full.
    pub fn try_send(&self, item: T) -> SendResult {
        let (lock, cvar) = &*self.inner;
        let mut inner = lock.lock();
        if inner.closed {
            return SendResult::Closed;
        }

        let res = if inner.queue.len() >= inner.capacity {
            inner.queue.pop_front();
            inner.queue.push_back(item);
            SendResult::Dropped
        } else {
            inner.queue.push_back(item);
            SendResult::Sent
        };

        self.notify.notify_one();
        cvar.notify_one();
        res
    }

    /// Wakes a sleeping receiver even when no new item is enqueued (or after a drop on a full
    /// queue). A sticky flag ensures the wake is not lost if the receiver has not entered
    /// `recv_timeout` yet.
    pub fn wake(&self) {
        let (lock, cvar) = &*self.inner;
        let mut inner = lock.lock();
        if !inner.closed {
            inner.woken = true;
            self.notify.notify_one();
            cvar.notify_one();
        }
    }

    /// Closes the channel from the sender side, waking any receiver parked in `recv_timeout`
    /// immediately without requiring a lock on the `Receiver` handle.
    pub fn close(&self) {
        let (lock, cvar) = &*self.inner;
        let mut inner = lock.lock();
        inner.closed = true;
        self.notify.notify_waiters();
        cvar.notify_all();
    }

    /// Reopens the channel from the sender side and clears buffered messages.
    pub fn reopen(&self) {
        let (lock, _) = &*self.inner;
        let mut inner = lock.lock();
        inner.closed = false;
        inner.woken = false;
        inner.queue.clear();
    }

    /// Returns `true` if the channel is open and has space for new elements.
    pub fn poll_ready(&self) -> bool {
        let (lock, _) = &*self.inner;
        let inner = lock.lock();
        !inner.closed && inner.queue.len() < inner.capacity
    }
}

impl<T> Receiver<T> {
    /// Asynchronously receives the next message, yielding the task if empty.
    pub async fn recv(&mut self) -> Option<T> {
        loop {
            {
                let (lock, _) = &*self.inner;
                let mut inner = lock.lock();
                if let Some(item) = inner.queue.pop_front() {
                    return Some(item);
                }
                if inner.closed {
                    return None;
                }
            }
            self.notify.notified().await;
        }
    }

    /// Blocks the current thread until a message is available.
    ///
    /// Anchored by spec [S5-48]. Uses a conditional variable (`Condvar`) to park the
    /// thread while waiting, avoiding high CPU consumption spin-locks or arbitrary sleep polling.
    pub fn blocking_recv(&mut self) -> Option<T> {
        let (lock, cvar) = &*self.inner;
        let mut inner = lock.lock();
        loop {
            if let Some(item) = inner.queue.pop_front() {
                return Some(item);
            }
            if inner.closed {
                return None;
            }
            cvar.wait(&mut inner);
        }
    }

    /// Blocks the current thread waiting for a message, up to the specified timeout duration.
    pub fn recv_timeout(&mut self, timeout: std::time::Duration) -> Result<T, std::sync::mpsc::RecvTimeoutError> {
        let (lock, cvar) = &*self.inner;
        let mut inner = lock.lock();
        
        if inner.queue.is_empty() && !inner.closed && !inner.woken {
            let _ = cvar.wait_for(&mut inner, timeout);
        }
        
        if let Some(item) = inner.queue.pop_front() {
            inner.woken = false;
            return Ok(item);
        }
        if inner.woken {
            inner.woken = false;
            return Err(std::sync::mpsc::RecvTimeoutError::Timeout);
        }
        if inner.closed {
            return Err(std::sync::mpsc::RecvTimeoutError::Disconnected);
        }
        
        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
    }

    /// Non-blocking attempt to retrieve a message if immediately available.
    pub fn try_recv(&mut self) -> Option<T> {
        let (lock, _) = &*self.inner;
        let mut inner = lock.lock();
        inner.queue.pop_front()
    }

    /// Closes the channel, notifying all blocked receivers.
    pub fn close(&mut self) {
        let (lock, cvar) = &*self.inner;
        let mut inner = lock.lock();
        inner.closed = true;
        self.notify.notify_waiters();
        cvar.notify_all();
    }

    /// Reopens the channel and clears any buffered messages.
    pub fn reopen(&mut self) {
        let (lock, _) = &*self.inner;
        let mut inner = lock.lock();
        inner.closed = false;
        inner.woken = false;
        inner.queue.clear();
    }
}

impl<T> Drop for BoundedFrameChannel<T> {
    fn drop(&mut self) {
        if Arc::strong_count(&self.senders) == 1 {
            let (lock, cvar) = &*self.inner;
            let mut inner = lock.lock();
            inner.closed = true;
            self.notify.notify_waiters();
            cvar.notify_all();
        }
    }
}

/// Maximum reliable key/text events retained beyond the base queue capacity before rejecting
/// (prevents unbounded memory growth under an unconsumed flood while never losing honest bursts).
const MAX_KEY_BACKLOG: usize = 8192;

fn is_move_event(ev: &oxiterm_proto::input::InputEvent) -> bool {
    use oxiterm_proto::input::{InputEvent, MouseAction};
    matches!(
        ev,
        InputEvent::MouseEvent(m) if m.action == MouseAction::Move
    ) || matches!(
        ev,
        InputEvent::PointerEvent(p) if p.action == MouseAction::Move
    )
}

fn same_move_kind(a: &oxiterm_proto::input::InputEvent, b: &oxiterm_proto::input::InputEvent) -> bool {
    use oxiterm_proto::input::{InputEvent, MouseAction};
    match (a, b) {
        (InputEvent::MouseEvent(ma), InputEvent::MouseEvent(mb)) => {
            ma.action == MouseAction::Move && mb.action == MouseAction::Move && ma.button == mb.button
        }
        (InputEvent::PointerEvent(pa), InputEvent::PointerEvent(pb)) => {
            pa.action == MouseAction::Move && pb.action == MouseAction::Move && pa.button == pb.button
        }
        _ => false,
    }
}

fn is_key_event(ev: &oxiterm_proto::input::InputEvent) -> bool {
    use oxiterm_proto::input::InputEvent;
    matches!(ev, InputEvent::KeyPress(_) | InputEvent::TextInput(_))
}

/// Input-event queue for a session: coalesces consecutive pointer/mouse moves, evicts stale
/// moves/refreshes before anything else when full, and never drops user key/text events in
/// favour of pointer traffic (F-05).
#[derive(Clone)]
pub struct InputChannel {
    inner: Arc<(Mutex<ChannelInner<oxiterm_proto::input::InputEvent>>, Condvar)>,
    senders: Arc<()>,
}

/// Receiving handle for [`InputChannel`].
pub struct InputReceiver {
    inner: Arc<(Mutex<ChannelInner<oxiterm_proto::input::InputEvent>>, Condvar)>,
}

impl InputChannel {
    /// Creates a new input channel with base capacity `capacity` (at least 1).
    pub fn new(capacity: usize) -> (Self, InputReceiver) {
        let capacity = capacity.max(1);
        let inner = Arc::new((
            Mutex::new(ChannelInner {
                queue: VecDeque::with_capacity(capacity),
                capacity,
                closed: false,
                woken: false,
            }),
            Condvar::new(),
        ));
        let senders = Arc::new(());
        let tx = Self { inner: inner.clone(), senders };
        let rx = InputReceiver { inner };
        (tx, rx)
    }

    /// Enqueues an input event without silently dropping user keys.
    ///
    /// - Consecutive moves of the same variant and button are coalesced in place.
    /// - When full, oldest moves or refreshes are evicted before anything else.
    /// - User key/text events never get evicted for moves and may spill up to `MAX_KEY_BACKLOG`
    ///   above `capacity` so fast bursts (e.g. 1000-char IME commits) arrive whole.
    pub fn try_send(&self, item: oxiterm_proto::input::InputEvent) -> SendResult {
        use oxiterm_proto::input::InputEvent;
        let (lock, cvar) = &*self.inner;
        let mut inner = lock.lock();
        if inner.closed {
            return SendResult::Closed;
        }

        let res = if is_move_event(&item) {
            if let Some(last) = inner.queue.back_mut() {
                if same_move_kind(last, &item) {
                    *last = item;
                    cvar.notify_one();
                    return SendResult::Sent;
                }
            }
            if inner.queue.len() < inner.capacity {
                inner.queue.push_back(item);
                SendResult::Sent
            } else if let Some(pos) = inner.queue.iter().position(is_move_event) {
                inner.queue.remove(pos);
                inner.queue.push_back(item);
                SendResult::Dropped
            } else {
                // Queue is full of non-move events (e.g. keys): drop the move, never a key.
                SendResult::Dropped
            }
        } else if is_key_event(&item) {
            if inner.queue.len() < inner.capacity {
                inner.queue.push_back(item);
                SendResult::Sent
            } else if let Some(pos) = inner
                .queue
                .iter()
                .position(|e| is_move_event(e) || matches!(e, InputEvent::Refresh))
            {
                inner.queue.remove(pos);
                inner.queue.push_back(item);
                SendResult::Sent
            } else if inner.queue.len() < inner.capacity + MAX_KEY_BACKLOG {
                inner.queue.push_back(item);
                SendResult::Sent
            } else {
                SendResult::Dropped
            }
        } else if inner.queue.len() < inner.capacity {
            inner.queue.push_back(item);
            SendResult::Sent
        } else if let Some(pos) = inner
            .queue
            .iter()
            .position(|e| is_move_event(e) || matches!(e, InputEvent::Refresh))
        {
            inner.queue.remove(pos);
            inner.queue.push_back(item);
            SendResult::Dropped
        } else if matches!(item, InputEvent::Refresh) {
            SendResult::Dropped
        } else if let Some(pos) = inner.queue.iter().position(|e| !is_key_event(e)) {
            inner.queue.remove(pos);
            inner.queue.push_back(item);
            SendResult::Dropped
        } else if inner.queue.len() < inner.capacity + MAX_KEY_BACKLOG {
            inner.queue.push_back(item);
            SendResult::Sent
        } else {
            SendResult::Dropped
        };

        cvar.notify_one();
        res
    }

    /// Wakes a sleeping receiver even when no new item is enqueued.
    pub fn wake(&self) {
        let (lock, cvar) = &*self.inner;
        let mut inner = lock.lock();
        if !inner.closed {
            inner.woken = true;
            cvar.notify_one();
        }
    }

    /// Closes the channel from the sender side.
    pub fn close(&self) {
        let (lock, cvar) = &*self.inner;
        let mut inner = lock.lock();
        inner.closed = true;
        cvar.notify_all();
    }

    /// Reopens the channel and clears buffered events.
    pub fn reopen(&self) {
        let (lock, _) = &*self.inner;
        let mut inner = lock.lock();
        inner.closed = false;
        inner.woken = false;
        inner.queue.clear();
    }
}

impl InputReceiver {
    /// Blocks the current thread waiting for an event, up to `timeout`.
    pub fn recv_timeout(&mut self, timeout: std::time::Duration) -> Result<oxiterm_proto::input::InputEvent, std::sync::mpsc::RecvTimeoutError> {
        let (lock, cvar) = &*self.inner;
        let mut inner = lock.lock();
        if inner.queue.is_empty() && !inner.closed && !inner.woken {
            let _ = cvar.wait_for(&mut inner, timeout);
        }
        if let Some(item) = inner.queue.pop_front() {
            inner.woken = false;
            return Ok(item);
        }
        if inner.woken {
            inner.woken = false;
            return Err(std::sync::mpsc::RecvTimeoutError::Timeout);
        }
        if inner.closed {
            return Err(std::sync::mpsc::RecvTimeoutError::Disconnected);
        }
        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
    }

    /// Non-blocking attempt to take the next event.
    pub fn try_recv(&mut self) -> Option<oxiterm_proto::input::InputEvent> {
        let (lock, _) = &*self.inner;
        lock.lock().queue.pop_front()
    }
}

impl Drop for InputChannel {
    fn drop(&mut self) {
        if Arc::strong_count(&self.senders) == 1 {
            let (lock, cvar) = &*self.inner;
            let mut inner = lock.lock();
            inner.closed = true;
            cvar.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn test_bounded_channel_capacity() {
        let (tx, mut rx) = BoundedFrameChannel::<i32>::new(2);
        assert_eq!(tx.try_send(1), SendResult::Sent);
        assert_eq!(tx.try_send(2), SendResult::Sent);
        
        assert_eq!(tx.try_send(3), SendResult::Dropped);
        
        assert_eq!(rx.blocking_recv(), Some(2));
        assert_eq!(rx.blocking_recv(), Some(3));
    }

    #[tokio::test]
    async fn test_async_recv() {
        let (tx, mut rx) = BoundedFrameChannel::<i32>::new(10);
        tx.try_send(42);
        assert_eq!(rx.recv().await, Some(42));
    }

    #[test]
    fn test_recv_timeout() {
        let (_tx, mut rx) = BoundedFrameChannel::<i32>::new(1);
        let res = rx.recv_timeout(Duration::from_millis(10));
        assert!(res.is_err());
    }

    #[test]
    fn test_wake_unblocks_sleeping_receiver_and_is_sticky() {
        let (tx, mut rx) = BoundedFrameChannel::<i32>::new(1);
        // Sticky wake before wait returns immediately even with a long timeout.
        tx.wake();
        let start = std::time::Instant::now();
        let res = rx.recv_timeout(Duration::from_secs(10));
        assert_eq!(res, Err(std::sync::mpsc::RecvTimeoutError::Timeout));
        assert!(start.elapsed() < Duration::from_millis(200), "sticky wake must not block");

        // Wake from another thread unblocks an already-sleeping recv_timeout.
        let tx2 = tx.clone();
        let start = std::time::Instant::now();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(25));
            tx2.wake();
        });
        let res = rx.recv_timeout(Duration::from_secs(10));
        t.join().unwrap();
        assert_eq!(res, Err(std::sync::mpsc::RecvTimeoutError::Timeout));
        assert!(start.elapsed() < Duration::from_millis(500), "wake must interrupt long sleep");
    }

    #[test]
    fn test_input_channel_coalesces_moves_and_never_drops_keys() {
        use oxiterm_proto::input::{InputEvent, KeyEvent, KeyKind, KeyModifiers, MouseAction, MouseButton, MouseInput};
        let key = |c| InputEvent::KeyPress(KeyEvent { codepoint: c, kind: KeyKind::Press, modifiers: KeyModifiers::default() });
        let mv = |col| InputEvent::MouseEvent(MouseInput { col, row: 1, button: MouseButton::None, action: MouseAction::Move, modifiers: KeyModifiers::default() });

        let (tx, mut rx) = InputChannel::new(4);
        assert_eq!(tx.try_send(key('a')), SendResult::Sent);
        assert_eq!(tx.try_send(mv(1)), SendResult::Sent);
        assert_eq!(tx.try_send(mv(2)), SendResult::Sent);
        assert_eq!(tx.try_send(mv(3)), SendResult::Sent);
        assert_eq!(tx.try_send(key('b')), SendResult::Sent);
        // Only 3 slots used (key 'a', coalesced mv(3), key 'b'); filling to 4 and sending 'c' evicts mv(3), never 'a'/'b'.
        assert_eq!(tx.try_send(key('c')), SendResult::Sent);
        assert_eq!(tx.try_send(key('d')), SendResult::Sent);
        assert_eq!(tx.try_send(key('e')), SendResult::Sent);
        // A move when full of keys must not evict keys.
        assert_eq!(tx.try_send(mv(99)), SendResult::Dropped);

        let mut got = Vec::new();
        while let Some(ev) = rx.try_recv() {
            if let InputEvent::KeyPress(k) = ev {
                got.push(k.codepoint);
            }
        }
        assert_eq!(got, vec!['a', 'b', 'c', 'd', 'e']);
    }
}
