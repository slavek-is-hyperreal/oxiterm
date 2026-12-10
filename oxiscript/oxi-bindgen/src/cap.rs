//! Capability token (`Oxi<'a>`) and zero-copy borrowed views into OxiScript memory.

use core::marker::PhantomData;
use core::ops::Deref;

/// Capability token proving no OxiScript callback is running while shared references
/// to OxiScript linear memory ([`OxiStr`], [`OxiBytes`], [`OxiSlice`]) are live.
///
/// Functions taking `&Oxi<'_>` can receive zero-copy borrowed views, whereas invoking an
/// [`OxiFn`](crate::OxiFn) requires `&mut Oxi<'_>`.
pub struct Oxi<'a> {
    // Invariant over `'a` and `!Send + !Sync`.
    _marker: PhantomData<&'a mut *mut ()>,
}

impl<'a> Oxi<'a> {
    /// Construct a root token for a single exported Rust call.
    ///
    /// # Safety
    /// Caller must be at the Wasm boundary with no overlapping `&'a mut Oxi<'a>` live.
    #[inline]
    pub unsafe fn new_root() -> Self {
        Self { _marker: PhantomData }
    }

    /// Reborrow a shorter token.
    #[inline]
    pub fn reborrow(&mut self) -> Oxi<'_> {
        Oxi { _marker: PhantomData }
    }

    /// Borrow an OxiScript `string` tied to `&'a self`.
    ///
    /// # Safety
    /// `ptr..ptr+len` must lie inside linear memory and stay valid during `'a`.
    #[inline]
    pub unsafe fn str<'b>(&'b self, ptr: u32, len: u32) -> OxiStr<'b> {
        OxiStr::new(unsafe { crate::rt::raw_str(ptr, len) })
    }

    /// Borrow an OxiScript `u8[]` tied to `&'a self`.
    ///
    /// # Safety
    /// `ptr..ptr+len` must lie inside linear memory and stay valid during `'a`.
    #[inline]
    pub unsafe fn bytes<'b>(&'b self, ptr: u32, len: u32) -> OxiBytes<'b> {
        OxiBytes::new(unsafe { crate::rt::raw_bytes(ptr, len) })
    }

    /// Borrow a primitive OxiScript `T[]` tied to `&'a self`.
    ///
    /// # Safety
    /// `ptr..ptr+len*size_of::<T>()` must be aligned and readable for `'a`.
    #[inline]
    pub unsafe fn slice<'b, T: Copy>(&'b self, ptr: u32, len: u32) -> OxiSlice<'b, T> {
        OxiSlice::new(unsafe { crate::rt::raw_prim_slice(ptr, len) })
    }
}

/// Zero-copy borrowed UTF-8 view tied to [`Oxi`].
///
/// ```compile_fail
/// use oxi_bindgen::{Oxi, OxiFn, OxiStr};
/// fn hold_across_cb<'a>(oxi: &'a mut Oxi<'a>, cb: OxiFn<'a, (), i32>, ptr: u32, len: u32) -> usize {
///     let s: OxiStr<'_> = unsafe { oxi.str(ptr, len) };
///     let _ = cb.call0(oxi);
///     s.len()
/// }
/// ```
#[derive(Copy, Clone, Debug)]
pub struct OxiStr<'a>(&'a str);

impl<'a> OxiStr<'a> {
    #[inline]
    pub fn new(s: &'a str) -> Self {
        Self(s)
    }

    #[inline]
    pub fn as_str(&self) -> &'a str {
        self.0
    }
}

impl Deref for OxiStr<'_> {
    type Target = str;
    #[inline]
    fn deref(&self) -> &str {
        self.0
    }
}

impl AsRef<str> for OxiStr<'_> {
    #[inline]
    fn as_ref(&self) -> &str {
        self.0
    }
}

/// Zero-copy borrowed byte slice tied to [`Oxi`].
#[derive(Copy, Clone, Debug)]
pub struct OxiBytes<'a>(&'a [u8]);

impl<'a> OxiBytes<'a> {
    #[inline]
    pub fn new(b: &'a [u8]) -> Self {
        Self(b)
    }

    #[inline]
    pub fn as_slice(&self) -> &'a [u8] {
        self.0
    }
}

impl Deref for OxiBytes<'_> {
    type Target = [u8];
    #[inline]
    fn deref(&self) -> &[u8] {
        self.0
    }
}

impl AsRef<[u8]> for OxiBytes<'_> {
    #[inline]
    fn as_ref(&self) -> &[u8] {
        self.0
    }
}

/// Zero-copy borrowed primitive slice tied to [`Oxi`].
#[derive(Copy, Clone, Debug)]
pub struct OxiSlice<'a, T>(&'a [T]);

impl<'a, T> OxiSlice<'a, T> {
    #[inline]
    pub fn new(s: &'a [T]) -> Self {
        Self(s)
    }

    #[inline]
    pub fn as_slice(&self) -> &'a [T] {
        self.0
    }
}

impl<T> Deref for OxiSlice<'_, T> {
    type Target = [T];
    #[inline]
    fn deref(&self) -> &[T] {
        self.0
    }
}

impl<T> AsRef<[T]> for OxiSlice<'_, T> {
    #[inline]
    fn as_ref(&self) -> &[T] {
        self.0
    }
}
