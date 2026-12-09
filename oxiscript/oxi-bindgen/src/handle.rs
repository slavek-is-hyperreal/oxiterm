//! Generational, borrow-checked object handle table (`HandleTable<T>`) for Rust objects
//! exposed to OxiScript as RC-managed `class`es with `deinit(): void`.

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::cell::UnsafeCell;

#[cfg(not(target_arch = "wasm32"))]
use core::sync::atomic::{AtomicBool, Ordering};

struct Slot<T> {
    /// Boxed so the value's address is stable while Rust holds `&T` / `&mut T` across a
    /// callback that grows `slots` (BA-8N3-01: an inline `Option<T>` moved on reallocation).
    val: Option<Box<T>>,
    gen: u16,
    /// `0` = unborrowed, `> 0` = active shared borrows, `-1` = active mutable borrow.
    borrows: i32,
    drop_pending: bool,
}

struct TableInner<T> {
    slots: Vec<Slot<T>>,
    live: usize,
}

/// Safe generational handle table with re-entrancy borrow checking and deferred `deinit`.
///
/// Every issued handle packs `(gen << 16) | (idx + 1)` with `gen in 1..=0x7FFF`, so every
/// valid handle is strictly positive (`>= 0x0001_0001`, never `0` or `< 0`).
pub struct HandleTable<T> {
    inner: UnsafeCell<TableInner<T>>,
    #[cfg(not(target_arch = "wasm32"))]
    lock: AtomicBool,
}

// SAFETY: On wasm32, instances are single-threaded. On host tests, operations serialize via `lock`.
#[cfg(not(target_arch = "wasm32"))]
unsafe impl<T: Send> Sync for HandleTable<T> {}
#[cfg(target_arch = "wasm32")]
unsafe impl<T> Sync for HandleTable<T> {}

impl<T> Default for HandleTable<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> HandleTable<T> {
    pub const fn new() -> Self {
        Self {
            inner: UnsafeCell::new(TableInner {
                slots: Vec::new(),
                live: 0,
            }),
            #[cfg(not(target_arch = "wasm32"))]
            lock: AtomicBool::new(false),
        }
    }

    #[inline]
    fn with_lock<R>(&self, f: impl FnOnce(&mut TableInner<T>) -> R) -> R {
        #[cfg(not(target_arch = "wasm32"))]
        struct LockGuard<'a>(&'a AtomicBool);
        #[cfg(not(target_arch = "wasm32"))]
        impl Drop for LockGuard<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        let _lock_guard = {
            while self
                .lock
                .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
                .is_err()
            {
                core::hint::spin_loop();
            }
            LockGuard(&self.lock)
        };
        // SAFETY: serialized access via single-thread wasm32 guarantee or atomic spinlock.
        f(unsafe { &mut *self.inner.get() })
    }

    fn decode(handle: i32) -> Option<(usize, u16)> {
        if handle <= 0 {
            return None;
        }
        let raw = handle as u32;
        let idx = (raw & 0xFFFF).checked_sub(1)? as usize;
        let gen = (raw >> 16) as u16;
        if gen == 0 {
            return None;
        }
        Some((idx, gen))
    }

    fn next_gen(gen: u16) -> u16 {
        let g = gen.wrapping_add(1) & 0x7FFF;
        if g == 0 { 1 } else { g }
    }

    /// Insert a new value and return its positive handle.
    pub fn insert(&self, v: T) -> i32 {
        self.with_lock(|inner| {
            for (i, slot) in inner.slots.iter_mut().enumerate() {
                if slot.val.is_none() && slot.borrows == 0 {
                    slot.val = Some(Box::new(v));
                    slot.drop_pending = false;
                    inner.live += 1;
                    return ((i32::from(slot.gen)) << 16) | ((i as i32) + 1);
                }
            }
            let idx = inner.slots.len();
            assert!(idx < 65535, "oxi-bindgen: handle table full");
            let gen = 1u16;
            inner.slots.push(Slot {
                val: Some(Box::new(v)),
                gen,
                borrows: 0,
                drop_pending: false,
            });
            inner.live += 1;
            ((i32::from(gen)) << 16) | ((idx as i32) + 1)
        })
    }

    /// Release a handle (`deinit`). Returns `1` if freed or scheduled for deferred drop,
    /// `0` if stale/already dropped.
    pub fn drop_handle(&self, handle: i32) -> i32 {
        enum DropAction<T> {
            None,
            Deferred,
            Dropped(Option<Box<T>>),
        }
        let Some((idx, gen)) = Self::decode(handle) else {
            return 0;
        };
        let action = self.with_lock(|inner| {
            let Some(slot) = inner.slots.get_mut(idx) else {
                return DropAction::None;
            };
            if slot.gen != gen || slot.val.is_none() || slot.drop_pending {
                return DropAction::None;
            }
            if slot.borrows != 0 {
                // Deferred drop until the active borrow releases, preventing UAF across callbacks.
                slot.drop_pending = true;
                return DropAction::Deferred;
            }
            let val = slot.val.take();
            slot.gen = Self::next_gen(slot.gen);
            inner.live -= 1;
            DropAction::Dropped(val)
        });
        // Drop outside `inner` lock so destructors that inspect `live_count` or other handles work.
        match action {
            DropAction::Dropped(val) => {
                drop(val);
                1
            }
            DropAction::Deferred => 1,
            DropAction::None => 0,
        }
    }

    /// Number of currently live objects in this table (decrements once dropped).
    pub fn live_count(&self) -> i32 {
        self.with_lock(|inner| inner.live as i32)
    }

    /// Run `f` with a shared borrow of `handle`. Notice `&T` cannot be kept alive because
    /// re-entrancy into `&mut T` or deferred `deinit` is checked via raw pointer + borrow state.
    pub fn with<R>(&self, handle: i32, f: impl FnOnce(&T) -> R) -> R {
        let Some((idx, gen)) = Self::decode(handle) else {
            panic!("oxi-bindgen: use of null or invalid object handle");
        };
        let ptr: *const T = self.with_lock(|inner| {
            let slot = inner
                .slots
                .get_mut(idx)
                .expect("oxi-bindgen: handle index out of range");
            if slot.gen != gen || slot.drop_pending {
                panic!("oxi-bindgen: use of deinitialized object handle");
            }
            let Some(val) = slot.val.as_ref() else {
                panic!("oxi-bindgen: use of dropped object handle");
            };
            assert!(slot.borrows >= 0, "oxi-bindgen: handle is already mutably borrowed");
            slot.borrows += 1;
            core::ptr::from_ref::<T>(&**val)
        });

        struct Guard<'a, T> {
            table: &'a HandleTable<T>,
            idx: usize,
        }
        impl<T> Drop for Guard<'_, T> {
            fn drop(&mut self) {
                let to_drop = self.table.with_lock(|inner| {
                    let slot = &mut inner.slots[self.idx];
                    slot.borrows -= 1;
                    if slot.borrows == 0 && slot.drop_pending {
                        slot.drop_pending = false;
                        slot.gen = HandleTable::<T>::next_gen(slot.gen);
                        inner.live -= 1;
                        slot.val.take()
                    } else {
                        None
                    }
                });
                drop(to_drop);
            }
        }
        let _guard = Guard { table: self, idx };
        // SAFETY: `val` lives in its own heap box, so growing `slots` (a callback creating objects)
        // does not move it; `borrows > 0` prevents both `&mut` aliasing and early removal
        // (`drop_pending` defers the drop until the guard's Drop).
        f(unsafe { &*ptr })
    }

    /// Run `f` with a unique mutable borrow of `handle`.
    pub fn with_mut<R>(&self, handle: i32, f: impl FnOnce(&mut T) -> R) -> R {
        let Some((idx, gen)) = Self::decode(handle) else {
            panic!("oxi-bindgen: use of null or invalid object handle");
        };
        let ptr: *mut T = self.with_lock(|inner| {
            let slot = inner
                .slots
                .get_mut(idx)
                .expect("oxi-bindgen: handle index out of range");
            if slot.gen != gen || slot.drop_pending {
                panic!("oxi-bindgen: use of deinitialized object handle");
            }
            let Some(val) = slot.val.as_mut() else {
                panic!("oxi-bindgen: use of dropped object handle");
            };
            assert!(slot.borrows == 0, "oxi-bindgen: re-entrant borrow of mutably borrowed handle");
            slot.borrows = -1;
            core::ptr::from_mut::<T>(&mut **val)
        });

        struct Guard<'a, T> {
            table: &'a HandleTable<T>,
            idx: usize,
        }
        impl<T> Drop for Guard<'_, T> {
            fn drop(&mut self) {
                let to_drop = self.table.with_lock(|inner| {
                    let slot = &mut inner.slots[self.idx];
                    slot.borrows = 0;
                    if slot.drop_pending {
                        slot.drop_pending = false;
                        slot.gen = HandleTable::<T>::next_gen(slot.gen);
                        inner.live -= 1;
                        slot.val.take()
                    } else {
                        None
                    }
                });
                drop(to_drop);
            }
        }
        let _guard = Guard { table: self, idx };
        // SAFETY: the boxed value does not move when `slots` grows; `borrows == -1` grants exclusive
        // access and defers `drop_handle` until guard drop.
        f(unsafe { &mut *ptr })
    }
}

/// Trait implemented automatically for `#[oxi::export(class)]` types.
pub trait OxiHandle: Sized + 'static {
    fn into_handle(self) -> i32;
    fn with_handle<R>(handle: i32, f: impl FnOnce(&Self) -> R) -> R;
    fn with_handle_mut<R>(handle: i32, f: impl FnOnce(&mut Self) -> R) -> R;
}
