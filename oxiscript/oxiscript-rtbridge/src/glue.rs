//! The one audited place of `unsafe`: the allocator over the runtime's heap, the
//! `(ptr, len)` to slice conversions, and the pending-result buffer. Every binding goes
//! through these helpers; none of them keeps a Rust-side heap object between two calls
//! other than the pending buffer, which `oxb_take` empties.

#[cfg(target_arch = "wasm32")]
use alloc::string::String;
#[cfg(target_arch = "wasm32")]
use alloc::vec::Vec;

// ------------------------------------------------------------------ allocator

/// Rust's global allocator on wasm32: the runtime's `oxi_alloc_bytes` / `oxi_free_bytes`.
///
/// Those return 8-aligned blocks and need the size again on free (`Layout` gives it).
/// A larger alignment over-allocates by `align + 8` bytes and stores the original block
/// address 4 bytes before the aligned pointer. Size 0 is rounded up to 1 on both sides
/// (`GlobalAlloc` never allocates a ZST, but the rule keeps `alloc`/`dealloc` symmetric).
#[cfg(target_arch = "wasm32")]
pub mod alloc_glue {
    use core::alloc::{GlobalAlloc, Layout};

    extern "C" {
        // Exported by `oxiscript-rc` (same module, resolved at link time).
        fn oxi_alloc_bytes(size: u32) -> u32;
        fn oxi_free_bytes(ptr: u32, size: u32);
    }

    pub struct OxiAlloc;

    const BASE_ALIGN: usize = 8;

    fn total(layout: &Layout) -> Option<u32> {
        let size = layout.size().max(1);
        let t = if layout.align() <= BASE_ALIGN {
            size
        } else {
            size.checked_add(layout.align())?.checked_add(8)?
        };
        u32::try_from(t).ok()
    }

    // SAFETY: single-threaded instance; the runtime's block allocator returns disjoint,
    // 8-aligned blocks of at least the requested size, or traps (out of memory).
    unsafe impl GlobalAlloc for OxiAlloc {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let Some(t) = total(&layout) else {
                return core::ptr::null_mut();
            };
            let raw = unsafe { oxi_alloc_bytes(t) };
            if raw == 0 {
                return core::ptr::null_mut();
            }
            if layout.align() <= BASE_ALIGN {
                return raw as usize as *mut u8;
            }
            let aligned = (raw as usize + 8 + layout.align() - 1) & !(layout.align() - 1);
            unsafe { core::ptr::write_unaligned((aligned - 4) as *mut u32, raw) };
            aligned as *mut u8
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            let Some(t) = total(&layout) else { return };
            if layout.align() <= BASE_ALIGN {
                unsafe { oxi_free_bytes(ptr as usize as u32, t) };
            } else {
                let raw = unsafe { core::ptr::read_unaligned((ptr as usize - 4) as *const u32) };
                unsafe { oxi_free_bytes(raw, t) };
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub use alloc_glue::OxiAlloc;

#[cfg(target_arch = "wasm32")]
#[global_allocator]
static ALLOCATOR: OxiAlloc = OxiAlloc;

// ------------------------------------------------------------------ arguments

/// A borrowed byte range of the program's linear memory (an OxiScript `u8[]` or `string`).
///
/// # Safety
/// `ptr..ptr+len` must lie inside linear memory and stay unchanged for the call (the
/// program passes the object's own storage and cannot run during the call). A zero length
/// accepts any `ptr` (an empty array may have `data == 0`).
#[cfg(target_arch = "wasm32")]
pub unsafe fn bytes<'a>(ptr: u32, len: u32) -> &'a [u8] {
    if len == 0 {
        return &[];
    }
    unsafe { core::slice::from_raw_parts(ptr as usize as *const u8, len as usize) }
}

/// Like [`bytes`] for an OxiScript `string` (valid UTF-8 by construction; a violation is a
/// panic, which is a trap with kind 10, never undefined behaviour).
///
/// # Safety
/// As [`bytes`].
#[cfg(target_arch = "wasm32")]
pub unsafe fn text<'a>(ptr: u32, len: u32) -> &'a str {
    match core::str::from_utf8(unsafe { bytes(ptr, len) }) {
        Ok(s) => s,
        Err(_) => panic!("rust bridge: string argument is not UTF-8"),
    }
}

// ------------------------------------------------------------------ results

#[cfg(target_arch = "wasm32")]
struct Pending(core::cell::UnsafeCell<Vec<u8>>);
// SAFETY: one instance is one thread.
#[cfg(target_arch = "wasm32")]
unsafe impl Sync for Pending {}
#[cfg(target_arch = "wasm32")]
static PENDING: Pending = Pending(core::cell::UnsafeCell::new(Vec::new()));

#[cfg(target_arch = "wasm32")]
fn set_pending(v: Vec<u8>) -> usize {
    let n = v.len();
    // SAFETY: single-threaded; no reference to the old contents is live.
    unsafe { *PENDING.0.get() = v };
    n
}

/// Bytes result: `Ok(bytes)` -> pending, returns the length; `Err(message)` -> pending
/// message, returns `-(len + 1)`.
#[cfg(target_arch = "wasm32")]
pub fn ret_bytes(r: Result<Vec<u8>, String>) -> i32 {
    match r {
        Ok(v) => match i32::try_from(set_pending(v)) {
            Ok(n) => n,
            Err(_) => panic!("rust bridge: result too large"),
        },
        Err(e) => ret_err(e),
    }
}

/// String result: like [`ret_bytes`].
#[cfg(target_arch = "wasm32")]
pub fn ret_string(r: Result<String, String>) -> i32 {
    ret_bytes(r.map(String::into_bytes))
}

/// Optional string result: `Ok(None)` is [`crate::NONE`].
#[cfg(target_arch = "wasm32")]
pub fn ret_opt_string(r: Result<Option<String>, String>) -> i32 {
    match r {
        Ok(Some(s)) => ret_bytes(Ok(s.into_bytes())),
        Ok(None) => {
            set_pending(Vec::new());
            crate::NONE
        }
        Err(e) => ret_err(e),
    }
}

/// Scalar result: `Ok(n)` is `n` (must be `>= 0`), `Err(message)` as in [`ret_bytes`].
#[cfg(target_arch = "wasm32")]
pub fn ret_scalar(r: Result<i32, String>) -> i32 {
    match r {
        Ok(n) if n >= 0 => {
            set_pending(Vec::new());
            n
        }
        Ok(_) => panic!("rust bridge: scalar result must be non-negative"),
        Err(e) => ret_err(e),
    }
}

#[cfg(target_arch = "wasm32")]
pub fn ret_err(mut e: String) -> i32 {
    // keep messages short: they are copied into a program string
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

#[cfg(target_arch = "wasm32")]
struct PendingScalar(core::cell::UnsafeCell<u64>);
#[cfg(target_arch = "wasm32")]
unsafe impl Sync for PendingScalar {}
#[cfg(target_arch = "wasm32")]
static PENDING_SCALAR: PendingScalar = PendingScalar(core::cell::UnsafeCell::new(0));

#[cfg(target_arch = "wasm32")]
fn set_pending_scalar(v: u64) {
    // SAFETY: single-threaded; overwritten before `oxb_take_*` reads it.
    unsafe { *PENDING_SCALAR.0.get() = v };
}

#[cfg(target_arch = "wasm32")]
fn take_pending_scalar() -> u64 {
    // SAFETY: single-threaded.
    unsafe { *PENDING_SCALAR.0.get() }
}

#[cfg(target_arch = "wasm32")]
pub fn ret_unit_res(r: Result<(), String>) -> i32 {
    match r {
        Ok(()) => {
            set_pending(Vec::new());
            0
        }
        Err(e) => ret_err(e),
    }
}

#[cfg(target_arch = "wasm32")]
pub fn ret_bool_res(r: Result<bool, String>) -> i32 {
    match r {
        Ok(b) => {
            set_pending(Vec::new());
            set_pending_scalar(u64::from(u8::from(b)));
            0
        }
        Err(e) => ret_err(e),
    }
}

#[cfg(target_arch = "wasm32")]
pub fn ret_i32_res(r: Result<i32, String>) -> i32 {
    match r {
        Ok(v) => {
            set_pending(Vec::new());
            set_pending_scalar(u64::from(v as u32));
            0
        }
        Err(e) => ret_err(e),
    }
}

#[cfg(target_arch = "wasm32")]
pub fn ret_i64_res(r: Result<i64, String>) -> i32 {
    match r {
        Ok(v) => {
            set_pending(Vec::new());
            set_pending_scalar(v as u64);
            0
        }
        Err(e) => ret_err(e),
    }
}

#[cfg(target_arch = "wasm32")]
pub fn ret_f32_res(r: Result<f32, String>) -> i32 {
    match r {
        Ok(v) => {
            set_pending(Vec::new());
            set_pending_scalar(u64::from(v.to_bits()));
            0
        }
        Err(e) => ret_err(e),
    }
}

#[cfg(target_arch = "wasm32")]
pub fn ret_f64_res(r: Result<f64, String>) -> i32 {
    match r {
        Ok(v) => {
            set_pending(Vec::new());
            set_pending_scalar(v.to_bits());
            0
        }
        Err(e) => ret_err(e),
    }
}

/// Copies the pending bytes into the buffer the program allocated for them and drops them.
/// Returns the number of bytes copied (`min(len, pending)`). Exported for every blob.
///
/// # Safety
/// `out..out+len` must be writable linear memory owned by the caller.
#[cfg(target_arch = "wasm32")]
#[no_mangle]
pub unsafe extern "C" fn oxb_take(out: u32, len: u32) -> i32 {
    let v = core::mem::take(unsafe { &mut *PENDING.0.get() });
    let n = v.len().min(len as usize);
    if n > 0 {
        unsafe { core::ptr::copy_nonoverlapping(v.as_ptr(), out as usize as *mut u8, n) };
    }
    n as i32
}

#[cfg(all(target_arch = "wasm32", feature = "std-bridge"))]
#[no_mangle]
pub extern "C" fn oxb_take_i32() -> i32 {
    take_pending_scalar() as u32 as i32
}

#[cfg(all(target_arch = "wasm32", feature = "std-bridge"))]
#[no_mangle]
pub extern "C" fn oxb_take_i64() -> i64 {
    take_pending_scalar() as i64
}

#[cfg(all(target_arch = "wasm32", feature = "std-bridge"))]
#[no_mangle]
pub extern "C" fn oxb_take_f32() -> f32 {
    f32::from_bits(take_pending_scalar() as u32)
}

#[cfg(all(target_arch = "wasm32", feature = "std-bridge"))]
#[no_mangle]
pub extern "C" fn oxb_take_f64() -> f64 {
    f64::from_bits(take_pending_scalar())
}

/// Installs the `std` panic hook that reports `TrapKind::Panic` (10) via `oxi_set_trap` before aborting.
#[cfg(all(target_arch = "wasm32", feature = "std-bridge"))]
pub fn install_panic_hook() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    #[link(wasm_import_module = "oxi:rt")]
    extern "C" {
        fn oxi_set_trap(kind: u32);
    }
    ONCE.call_once(|| {
        std::panic::set_hook(alloc::boxed::Box::new(|_| {
            // SAFETY: single-threaded; 10 = TrapKind::Panic.
            unsafe { oxi_set_trap(10) };
        }));
    });
}
