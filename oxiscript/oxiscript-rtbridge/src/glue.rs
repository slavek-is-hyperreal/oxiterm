//! Boundary helpers for 8.N part 3a custom user crates and inline `rust` functions.
//!
//! Allocator (`OxiAlloc`) and the byte pending buffer (`oxb_take`) are shared directly
//! with `oxi_bindgen::rt` so both `oxi-bindgen` bundled modules and user local/inline
//! functions use a single heap and a single pending buffer.

#[cfg(target_arch = "wasm32")]
use alloc::string::String;
#[cfg(target_arch = "wasm32")]
use alloc::vec::Vec;

#[cfg(target_arch = "wasm32")]
pub use oxi_bindgen::OxiAlloc;

// ------------------------------------------------------------------ arguments

/// A borrowed byte range of the program's linear memory (an OxiScript `u8[]` or `string`).
///
/// # Safety
/// `ptr..ptr+len` must lie inside linear memory and stay unchanged for the call.
#[cfg(target_arch = "wasm32")]
pub unsafe fn bytes<'a>(ptr: u32, len: u32) -> &'a [u8] {
    unsafe { oxi_bindgen::rt::raw_bytes(ptr, len) }
}

/// Like [`bytes`] for an OxiScript `string` (valid UTF-8 by construction; panics on invalid UTF-8).
///
/// # Safety
/// As [`bytes`].
#[cfg(target_arch = "wasm32")]
pub unsafe fn text<'a>(ptr: u32, len: u32) -> &'a str {
    unsafe { oxi_bindgen::rt::raw_str(ptr, len) }
}

// ------------------------------------------------------------------ results

/// Bytes result: `Ok(bytes)` -> pending, returns the length; `Err(message)` -> pending
/// message, returns `-(len + 1)`.
#[cfg(target_arch = "wasm32")]
pub fn ret_bytes(r: Result<Vec<u8>, String>) -> i32 {
    oxi_bindgen::rt::ret_bytes(r)
}

/// String result: like [`ret_bytes`].
#[cfg(target_arch = "wasm32")]
pub fn ret_string(r: Result<String, String>) -> i32 {
    oxi_bindgen::rt::ret_string(r)
}

/// Optional string result: `Ok(None)` is [`crate::NONE`].
#[cfg(target_arch = "wasm32")]
pub fn ret_opt_string(r: Result<Option<String>, String>) -> i32 {
    match r {
        Ok(opt) => oxi_bindgen::rt::ret_opt_string(opt),
        Err(e) => ret_err(e),
    }
}

/// Scalar result: `Ok(n)` is `n` (must be `>= 0`), `Err(message)` as in [`ret_bytes`].
#[cfg(target_arch = "wasm32")]
pub fn ret_scalar(r: Result<i32, String>) -> i32 {
    match r {
        Ok(n) if n >= 0 => {
            oxi_bindgen::rt::clear_pending();
            n
        }
        Ok(_) => panic!("rust bridge: scalar result must be non-negative"),
        Err(e) => ret_err(e),
    }
}

#[cfg(target_arch = "wasm32")]
pub fn ret_err(e: String) -> i32 {
    oxi_bindgen::rt::ret_err(e)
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
    oxi_bindgen::rt::ret_res_unit(r)
}

#[cfg(target_arch = "wasm32")]
pub fn ret_bool_res(r: Result<bool, String>) -> i32 {
    match r {
        Ok(b) => {
            oxi_bindgen::rt::clear_pending();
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
            oxi_bindgen::rt::clear_pending();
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
            oxi_bindgen::rt::clear_pending();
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
            oxi_bindgen::rt::clear_pending();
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
            oxi_bindgen::rt::clear_pending();
            set_pending_scalar(v.to_bits());
            0
        }
        Err(e) => ret_err(e),
    }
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
