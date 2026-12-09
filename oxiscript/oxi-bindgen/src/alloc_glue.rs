//! Wasm global allocator (`OxiAlloc`) backed by `oxiscript-rc`'s block allocator,
//! plus the optional `std` panic-hook installer (`oxi_ensure_panic_hook`).

/// Global allocator routing Rust allocations through `oxiscript-rc`'s `oxi_alloc_bytes`
/// / `oxi_free_bytes` on `wasm32` targets.
#[cfg(target_arch = "wasm32")]
mod wasm_alloc {
    use core::alloc::{GlobalAlloc, Layout};

    extern "C" {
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

    // SAFETY: OxiScript Wasm instances are single-threaded; `oxi_alloc_bytes` returns
    // disjoint 8-aligned blocks of at least `t` bytes (or traps on OOM).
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
pub use wasm_alloc::OxiAlloc;

#[cfg(not(target_arch = "wasm32"))]
pub struct OxiAlloc;

/// Install `OxiAlloc` as the Wasm `#[global_allocator]` in the root linked crate.
#[macro_export]
macro_rules! install_wasm_allocator {
    () => {
        #[cfg(target_arch = "wasm32")]
        #[global_allocator]
        static __OXI_GLOBAL_ALLOC: $crate::OxiAlloc = $crate::OxiAlloc;
    };
}

/// Called by `oxiscript-rc`'s `oxi_rt_init` when `no-panic-handler` is enabled so any
/// Rust `std` panic in a linked crate traps with `TrapKind::Panic = 10`.
#[cfg(all(target_arch = "wasm32", feature = "std"))]
#[no_mangle]
pub extern "C" fn oxi_ensure_panic_hook() {
    use core::sync::atomic::{AtomicBool, Ordering};
    extern "C" {
        fn oxi_trap(kind: u32) -> !;
    }
    static INSTALLED: AtomicBool = AtomicBool::new(false);
    if !INSTALLED.swap(true, Ordering::SeqCst) {
        std::panic::set_hook(std::boxed::Box::new(|_| {
            // SAFETY: single-threaded isolate; 10 = TrapKind::Panic.
            unsafe { oxi_trap(10) }
        }));
    }
}
