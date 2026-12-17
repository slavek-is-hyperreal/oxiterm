//! Type-safe, borrow-checked OxiScript closure invocation (`OxiFn<'a, Args, Ret>`).
//!
//! Calling into an OxiScript closure requires `&mut Oxi<'_>`, ensuring any shared views
//! (`OxiStr<'_>`, `OxiBytes<'_>`, `OxiSlice<'_, T>`) borrowed from the token are dropped first.

use alloc::string::String;
use core::marker::PhantomData;

use crate::cap::Oxi;

/// Handle to an OxiScript closure object passed across the `oxb_*` boundary.
pub struct OxiFn<'a, Args, Ret> {
    closure_ptr: u32,
    _marker: PhantomData<(&'a (), fn(Args) -> Ret)>,
}

impl<Args, Ret> Clone for OxiFn<'_, Args, Ret> {
    #[inline]
    fn clone(&self) -> Self {
        *self
    }
}

impl<Args, Ret> Copy for OxiFn<'_, Args, Ret> {}

impl<'a, Args, Ret> OxiFn<'a, Args, Ret> {
    /// Wrap a raw Wasm closure object pointer passed from OxiScript.
    ///
    /// # Safety
    /// `closure_ptr` must be a valid OxiScript closure matching `(Args) -> Ret`
    /// and stay alive for `'a` (guaranteed by OxiScript `eval_args` / `hold`).
    #[inline]
    pub unsafe fn from_raw(closure_ptr: u32) -> Self {
        assert!(closure_ptr != 0, "oxi-bindgen: null closure pointer");
        Self {
            closure_ptr,
            _marker: PhantomData,
        }
    }

    /// [`from_raw`](Self::from_raw) with the lifetime tied to a borrow of a local of the generated wrapper, so the
    /// handle cannot outlive the bridge call (BA-IR2-02: with `from_raw` alone, a bridge function written with
    /// `OxiFn<'static, ..>` got a `'static` handle in safe code, could keep it in a `static`, and call the closure
    /// after OxiScript had freed it; the IR's ownership model treats an `oxb_*` callback argument as borrowed).
    ///
    /// A bridge function that asks for a `'static` callback does not compile:
    ///
    /// ```compile_fail,E0597
    /// #[oxi_bindgen::module(name = "keep")]
    /// mod keep {
    ///     use oxi_bindgen::{Oxi, OxiFn};
    ///     use std::sync::Mutex;
    ///     static KEPT: Mutex<Option<OxiFn<'static, (i32,), i32>>> = Mutex::new(None);
    ///     #[oxi_bindgen::export]
    ///     pub fn keep(_oxi: &mut Oxi<'_>, cb: OxiFn<'static, (i32,), i32>) -> i32 {
    ///         *KEPT.lock().unwrap() = Some(cb);
    ///         0
    ///     }
    /// }
    /// fn main() {}
    /// ```
    ///
    /// The same function with the call's own lifetime compiles:
    ///
    /// ```
    /// #[oxi_bindgen::module(name = "keep")]
    /// mod keep {
    ///     use oxi_bindgen::{Oxi, OxiFn};
    ///     #[oxi_bindgen::export]
    ///     pub fn keep(_oxi: &mut Oxi<'_>, cb: OxiFn<'_, (i32,), i32>) -> i32 {
    ///         i32::try_from(cb.closure_ptr()).unwrap_or(0)
    ///     }
    /// }
    /// fn main() {}
    /// ```
    ///
    /// # Safety
    /// As [`from_raw`](Self::from_raw).
    #[inline]
    pub unsafe fn from_raw_scoped(_scope: &'a (), closure_ptr: u32) -> Self {
        unsafe { Self::from_raw(closure_ptr) }
    }

    /// Raw OxiScript closure pointer (for diagnostics / FFI debugging).
    #[inline]
    pub fn closure_ptr(&self) -> u32 {
        self.closure_ptr
    }
}

mod sealed {
    pub trait WasmPrim: Copy {
        type Abi: Copy;
        fn into_abi(self) -> Self::Abi;
        fn from_abi(v: Self::Abi) -> Self;
    }

    impl WasmPrim for i32 {
        type Abi = i32;
        #[inline] fn into_abi(self) -> i32 { self }
        #[inline] fn from_abi(v: i32) -> i32 { v }
    }
    impl WasmPrim for u32 {
        type Abi = i32;
        #[inline] fn into_abi(self) -> i32 { self as i32 }
        #[inline] fn from_abi(v: i32) -> u32 { v as u32 }
    }
    impl WasmPrim for i8 {
        type Abi = i32;
        #[inline] fn into_abi(self) -> i32 { i32::from(self) }
        #[inline] fn from_abi(v: i32) -> i8 { v as i8 }
    }
    impl WasmPrim for u8 {
        type Abi = i32;
        #[inline] fn into_abi(self) -> i32 { i32::from(self) }
        #[inline] fn from_abi(v: i32) -> u8 { v as u8 }
    }
    impl WasmPrim for i16 {
        type Abi = i32;
        #[inline] fn into_abi(self) -> i32 { i32::from(self) }
        #[inline] fn from_abi(v: i32) -> i16 { v as i16 }
    }
    impl WasmPrim for u16 {
        type Abi = i32;
        #[inline] fn into_abi(self) -> i32 { i32::from(self) }
        #[inline] fn from_abi(v: i32) -> u16 { v as u16 }
    }
    impl WasmPrim for bool {
        type Abi = i32;
        #[inline] fn into_abi(self) -> i32 { i32::from(self) }
        #[inline] fn from_abi(v: i32) -> bool { v != 0 }
    }
    impl WasmPrim for i64 {
        type Abi = i64;
        #[inline] fn into_abi(self) -> i64 { self }
        #[inline] fn from_abi(v: i64) -> i64 { v }
    }
    impl WasmPrim for u64 {
        type Abi = i64;
        #[inline] fn into_abi(self) -> i64 { self as i64 }
        #[inline] fn from_abi(v: i64) -> u64 { v as u64 }
    }
    impl WasmPrim for f32 {
        type Abi = f32;
        #[inline] fn into_abi(self) -> f32 { self }
        #[inline] fn from_abi(v: f32) -> f32 { v }
    }
    impl WasmPrim for f64 {
        type Abi = f64;
        #[inline] fn into_abi(self) -> f64 { self }
        #[inline] fn from_abi(v: f64) -> f64 { v }
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm_cb {
    extern "C" {
        pub fn oxi_str_new(ptr: u32, len: u32) -> u32;
        pub fn oxi_release(p: u32);
    }

    #[inline]
    pub unsafe fn fn_table_index(closure_ptr: u32) -> usize {
        // `oxiscript_abi::layout::CLOSURE_OFF_FN == 0`
        unsafe { core::ptr::read_unaligned(closure_ptr as usize as *const u32) as usize }
    }

    /// Reads an owned OxiScript `string` pointer returned by a closure and releases it.
    pub unsafe fn take_oxi_str(ptr: u32) -> alloc::string::String {
        if ptr == 0 {
            panic!("oxi-bindgen: closure returned null string");
        }
        let len = unsafe { core::ptr::read_unaligned(ptr as usize as *const u32) as usize };
        // `STR_OFF_BYTES == 8`
        let bytes = unsafe { core::slice::from_raw_parts((ptr as usize + 8) as *const u8, len) };
        let s = alloc::string::String::from_utf8(bytes.to_vec())
            .expect("oxi-bindgen: closure returned invalid UTF-8");
        unsafe { oxi_release(ptr) };
        s
    }
}

/// Maps a declared `OxiFn` parameter type to the caller value passed at `.call(...)`.
pub trait CbArgType {
    type Raw: Copy;
    type Input<'x>;
    fn marshal(val: Self::Input<'_>) -> (Self::Raw, u32);
    unsafe fn cleanup(managed_ptr: u32);
}

impl<T: sealed::WasmPrim> CbArgType for T {
    type Raw = T::Abi;
    type Input<'x> = T;
    #[inline]
    fn marshal(val: T) -> (Self::Raw, u32) {
        (val.into_abi(), 0)
    }
    #[inline]
    unsafe fn cleanup(_: u32) {}
}

impl CbArgType for String {
    type Raw = i32;
    type Input<'x> = &'x str;
    #[inline]
    fn marshal(val: &str) -> (i32, u32) {
        #[cfg(target_arch = "wasm32")]
        {
            let b = val.as_bytes();
            let ptr = if b.is_empty() { 0 } else { b.as_ptr() as u32 };
            let p = unsafe { wasm_cb::oxi_str_new(ptr, b.len() as u32) };
            (p as i32, p)
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = val;
            panic!("oxi-bindgen: OxiFn cannot execute OxiScript closures outside wasm32");
        }
    }
    #[inline]
    unsafe fn cleanup(managed_ptr: u32) {
        #[cfg(target_arch = "wasm32")]
        if managed_ptr != 0 {
            unsafe { wasm_cb::oxi_release(managed_ptr) };
        }
        #[cfg(not(target_arch = "wasm32"))]
        let _ = managed_ptr;
    }
}

/// Return value decoder for closure calls.
pub trait CbRet {
    type Raw;
    unsafe fn decode(raw: Self::Raw) -> Self;
}

impl<T: sealed::WasmPrim> CbRet for T {
    type Raw = T::Abi;
    #[inline]
    unsafe fn decode(raw: Self::Raw) -> Self {
        T::from_abi(raw)
    }
}

impl CbRet for () {
    type Raw = ();
    #[inline]
    unsafe fn decode((): ()) {}
}

impl CbRet for String {
    type Raw = i32;
    #[inline]
    unsafe fn decode(raw: i32) -> Self {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe { wasm_cb::take_oxi_str(raw as u32) }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = raw;
            panic!("oxi-bindgen: OxiFn cannot execute OxiScript closures outside wasm32");
        }
    }
}

impl<'a, Ret: CbRet> OxiFn<'a, (), Ret> {
    pub fn call0(&self, _oxi: &mut Oxi<'_>) -> Ret {
        #[cfg(target_arch = "wasm32")]
        unsafe {
            let ti = wasm_cb::fn_table_index(self.closure_ptr);
            let f: unsafe extern "C" fn(u32) -> Ret::Raw = core::mem::transmute(ti);
            let r = f(self.closure_ptr);
            Ret::decode(r)
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            panic!("oxi-bindgen: OxiFn::call0 outside wasm32");
        }
    }

    pub fn call(&self, oxi: &mut Oxi<'_>, (): ()) -> Ret {
        self.call0(oxi)
    }
}

impl<'a, A0: CbArgType, Ret: CbRet> OxiFn<'a, (A0,), Ret> {
    pub fn call1<'x>(&self, _oxi: &mut Oxi<'_>, a0: A0::Input<'x>) -> Ret {
        let (r0, m0) = A0::marshal(a0);
        #[cfg(target_arch = "wasm32")]
        unsafe {
            let ti = wasm_cb::fn_table_index(self.closure_ptr);
            let f: unsafe extern "C" fn(u32, A0::Raw) -> Ret::Raw = core::mem::transmute(ti);
            let r = f(self.closure_ptr, r0);
            A0::cleanup(m0);
            Ret::decode(r)
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (r0, m0);
            panic!("oxi-bindgen: OxiFn::call1 outside wasm32");
        }
    }

    pub fn call<'x>(&self, oxi: &mut Oxi<'_>, a0: A0::Input<'x>) -> Ret {
        self.call1(oxi, a0)
    }
}

impl<'a, A0: CbArgType, A1: CbArgType, Ret: CbRet> OxiFn<'a, (A0, A1), Ret> {
    pub fn call2<'x, 'y>(&self, _oxi: &mut Oxi<'_>, a0: A0::Input<'x>, a1: A1::Input<'y>) -> Ret {
        let (r0, m0) = A0::marshal(a0);
        let (r1, m1) = A1::marshal(a1);
        #[cfg(target_arch = "wasm32")]
        unsafe {
            let ti = wasm_cb::fn_table_index(self.closure_ptr);
            let f: unsafe extern "C" fn(u32, A0::Raw, A1::Raw) -> Ret::Raw =
                core::mem::transmute(ti);
            let r = f(self.closure_ptr, r0, r1);
            A1::cleanup(m1);
            A0::cleanup(m0);
            Ret::decode(r)
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (r0, m0, r1, m1);
            panic!("oxi-bindgen: OxiFn::call2 outside wasm32");
        }
    }

    pub fn call<'x, 'y>(&self, oxi: &mut Oxi<'_>, (a0, a1): (A0::Input<'x>, A1::Input<'y>)) -> Ret {
        self.call2(oxi, a0, a1)
    }
}

impl<'a, A0: CbArgType, A1: CbArgType, A2: CbArgType, Ret: CbRet> OxiFn<'a, (A0, A1, A2), Ret> {
    pub fn call3<'x, 'y, 'z>(
        &self,
        _oxi: &mut Oxi<'_>,
        a0: A0::Input<'x>,
        a1: A1::Input<'y>,
        a2: A2::Input<'z>,
    ) -> Ret {
        let (r0, m0) = A0::marshal(a0);
        let (r1, m1) = A1::marshal(a1);
        let (r2, m2) = A2::marshal(a2);
        #[cfg(target_arch = "wasm32")]
        unsafe {
            let ti = wasm_cb::fn_table_index(self.closure_ptr);
            let f: unsafe extern "C" fn(u32, A0::Raw, A1::Raw, A2::Raw) -> Ret::Raw =
                core::mem::transmute(ti);
            let r = f(self.closure_ptr, r0, r1, r2);
            A2::cleanup(m2);
            A1::cleanup(m1);
            A0::cleanup(m0);
            Ret::decode(r)
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (r0, m0, r1, m1, r2, m2);
            panic!("oxi-bindgen: OxiFn::call3 outside wasm32");
        }
    }

    pub fn call<'x, 'y, 'z>(
        &self,
        oxi: &mut Oxi<'_>,
        (a0, a1, a2): (A0::Input<'x>, A1::Input<'y>, A2::Input<'z>),
    ) -> Ret {
        self.call3(oxi, a0, a1, a2)
    }
}
