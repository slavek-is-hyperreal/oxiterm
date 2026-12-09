//! Boundary pending buffer (`oxb_take`), argument slice decoders, and return encoders.

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::UnsafeCell;

#[cfg(not(target_arch = "wasm32"))]
use core::sync::atomic::{AtomicBool, Ordering};

use crate::handle::OxiHandle;
use crate::wire::{OxiWire, WireWriter};

/// Sentinel returned by raw `oxb_*` calls representing `null` (`i32::MIN`).
pub const NONE: i32 = i32::MIN;

struct PendingCell {
    cell: UnsafeCell<Vec<u8>>,
    #[cfg(not(target_arch = "wasm32"))]
    lock: AtomicBool,
}

// SAFETY: On wasm32, isolates are single-threaded. On host, serialized by `lock`.
unsafe impl Sync for PendingCell {}

static PENDING: PendingCell = PendingCell {
    cell: UnsafeCell::new(Vec::new()),
    #[cfg(not(target_arch = "wasm32"))]
    lock: AtomicBool::new(false),
};

fn with_pending<R>(f: impl FnOnce(&mut Vec<u8>) -> R) -> R {
    #[cfg(not(target_arch = "wasm32"))]
    struct LockGuard(&'static AtomicBool);
    #[cfg(not(target_arch = "wasm32"))]
    impl Drop for LockGuard {
        fn drop(&mut self) {
            self.0.store(false, Ordering::Release);
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _guard = {
        while PENDING
            .lock
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            core::hint::spin_loop();
        }
        LockGuard(&PENDING.lock)
    };
    // SAFETY: exclusive via single-thread wasm32 guarantee or atomic spinlock.
    f(unsafe { &mut *PENDING.cell.get() })
}

fn set_pending(v: Vec<u8>) -> usize {
    let n = v.len();
    with_pending(|buf| *buf = v);
    n
}

#[inline]
pub fn clear_pending() {
    with_pending(|buf| *buf = Vec::new());
}

/// Drains and returns the pending bytes on native hosts (where pointers are 64-bit).
#[inline]
pub fn take_pending() -> Vec<u8> {
    with_pending(core::mem::take)
}

/// Copies the pending bytes into caller-allocated OxiScript memory and frees the pending Vec.
///
/// # Safety
/// `out..out+len` must point to writable linear memory owned by the caller.
#[cfg_attr(target_arch = "wasm32", no_mangle)]
pub unsafe extern "C" fn oxb_take(out: u32, len: u32) -> i32 {
    let v = with_pending(core::mem::take);
    let n = v.len().min(len as usize);
    if n > 0 {
        unsafe { core::ptr::copy_nonoverlapping(v.as_ptr(), out as usize as *mut u8, n) };
    }
    n as i32
}

/// Borrow an OxiScript `u8[]` `(ptr, len)` pair as `&[u8]`.
///
/// # Safety
/// `ptr..ptr+len` must be valid for `'a` (for `len == 0`, any pointer is accepted).
#[inline]
pub unsafe fn raw_bytes<'a>(ptr: u32, len: u32) -> &'a [u8] {
    if len == 0 {
        return &[];
    }
    unsafe { core::slice::from_raw_parts(ptr as usize as *const u8, len as usize) }
}

/// Borrow an OxiScript `string` `(ptr, len)` pair as `&str` (panics if invalid UTF-8).
///
/// # Safety
/// As [`raw_bytes`].
#[inline]
pub unsafe fn raw_str<'a>(ptr: u32, len: u32) -> &'a str {
    match core::str::from_utf8(unsafe { raw_bytes(ptr, len) }) {
        Ok(s) => s,
        Err(_) => panic!("oxi-bindgen: string argument is not UTF-8"),
    }
}

/// Borrow an OxiScript primitive `T[]` `(ptr, len)` pair as `&[T]`.
///
/// # Safety
/// `ptr` must be properly aligned for `T` and `ptr..ptr+len*size_of::<T>()` must be readable.
#[inline]
pub unsafe fn raw_prim_slice<'a, T: Copy>(ptr: u32, len: u32) -> &'a [T] {
    if len == 0 {
        return &[];
    }
    unsafe { core::slice::from_raw_parts(ptr as usize as *const T, len as usize) }
}

#[inline]
pub fn ret_err(mut e: String) -> i32 {
    if e.len() > 1024 {
        let mut cut = 1024;
        while !e.is_char_boundary(cut) {
            cut -= 1;
        }
        e.truncate(cut);
    }
    let n = set_pending(e.into_bytes());
    -(n as i32) - 1
}

#[inline]
pub fn ret_ok_bytes(v: Vec<u8>) -> i32 {
    i32::try_from(set_pending(v)).expect("oxi-bindgen: result overflows i32")
}

#[inline]
pub fn ret_ok_string(v: String) -> i32 {
    ret_ok_bytes(v.into_bytes())
}

#[inline]
pub fn ret_bytes(r: Result<Vec<u8>, String>) -> i32 {
    match r {
        Ok(v) => ret_ok_bytes(v),
        Err(e) => ret_err(e),
    }
}

#[inline]
pub fn ret_string(r: Result<String, String>) -> i32 {
    ret_bytes(r.map(String::into_bytes))
}

#[inline]
pub fn ret_opt_bytes(v: Option<Vec<u8>>) -> i32 {
    match v {
        Some(b) => ret_ok_bytes(b),
        None => {
            clear_pending();
            NONE
        }
    }
}

#[inline]
pub fn ret_opt_string(v: Option<String>) -> i32 {
    ret_opt_bytes(v.map(String::into_bytes))
}

#[inline]
pub fn ret_wire<T: OxiWire>(v: &T) -> i32 {
    let mut w = WireWriter::new();
    v.write_wire(&mut w);
    ret_ok_bytes(w.finish())
}

#[inline]
pub fn ret_opt_wire<T: OxiWire>(v: Option<&T>) -> i32 {
    match v {
        Some(val) => ret_wire(val),
        None => {
            clear_pending();
            NONE
        }
    }
}

#[inline]
pub fn ret_res_unit<E: ToString>(r: Result<(), E>) -> i32 {
    match r {
        Ok(()) => {
            clear_pending();
            0
        }
        Err(e) => ret_err(e.to_string()),
    }
}

#[inline]
pub fn ret_res_bool<E: ToString>(r: Result<bool, E>) -> i32 {
    match r {
        Ok(b) => {
            clear_pending();
            i32::from(b)
        }
        Err(e) => ret_err(e.to_string()),
    }
}

#[inline]
pub fn ret_res_bytes<E: ToString>(r: Result<Vec<u8>, E>) -> i32 {
    match r {
        Ok(v) => ret_ok_bytes(v),
        Err(e) => ret_err(e.to_string()),
    }
}

#[inline]
pub fn ret_res_string<E: ToString>(r: Result<String, E>) -> i32 {
    match r {
        Ok(s) => ret_ok_string(s),
        Err(e) => ret_err(e.to_string()),
    }
}

#[inline]
pub fn ret_res_wire<T: OxiWire, E: ToString>(r: Result<T, E>) -> i32 {
    match r {
        Ok(v) => ret_wire(&v),
        Err(e) => ret_err(e.to_string()),
    }
}

#[inline]
pub fn ret_res_opt_bytes<E: ToString>(r: Result<Option<Vec<u8>>, E>) -> i32 {
    match r {
        Ok(Some(v)) => ret_ok_bytes(v),
        Ok(None) => {
            clear_pending();
            NONE
        }
        Err(e) => ret_err(e.to_string()),
    }
}

#[inline]
pub fn ret_res_opt_string<E: ToString>(r: Result<Option<String>, E>) -> i32 {
    ret_res_opt_bytes(r.map(|o| o.map(String::into_bytes)))
}

#[inline]
pub fn ret_res_opt_wire<T: OxiWire, E: ToString>(r: Result<Option<T>, E>) -> i32 {
    match r {
        Ok(Some(v)) => ret_wire(&v),
        Ok(None) => {
            clear_pending();
            NONE
        }
        Err(e) => ret_err(e.to_string()),
    }
}

#[inline]
pub fn ret_opt_handle<H: OxiHandle>(v: Option<H>) -> i32 {
    match v {
        Some(h) => H::into_handle(h),
        None => 0,
    }
}

#[inline]
pub fn ret_res_handle<H: OxiHandle, E: ToString>(r: Result<H, E>) -> i32 {
    match r {
        Ok(h) => H::into_handle(h),
        Err(e) => ret_err(e.to_string()),
    }
}

#[inline]
pub fn ret_res_opt_handle<H: OxiHandle, E: ToString>(r: Result<Option<H>, E>) -> i32 {
    match r {
        Ok(Some(h)) => H::into_handle(h),
        Ok(None) => {
            clear_pending();
            NONE
        }
        Err(e) => ret_err(e.to_string()),
    }
}
