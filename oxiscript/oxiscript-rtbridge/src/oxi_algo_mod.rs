//! Pure-Rust algorithm & callback helpers showcasing `oxi-bindgen` generic functions,
//! comparator/visitor callbacks (`OxiFn`), handles, and boundary call overhead measurement.

#[oxi_bindgen::module(name = "oxi_algo")]
pub mod bindings {
    use alloc::string::String;
    use alloc::vec::Vec;
    use core::cmp::Ordering;
    use oxi_bindgen::{Oxi, OxiFn};

    /// Generic stable merge-sort over any `OxiScript` array `T[]` using comparator `(a, b) => i32`.
    #[oxi::export(index_generic(T, kind = "sort_by"))]
    pub fn sort_by(oxi: &mut Oxi<'_>, len: i32, cmp: OxiFn<'_, (i32, i32), i32>) -> Vec<i32> {
        let n = usize::try_from(len).unwrap_or(0);
        let mut idx: Vec<i32> = (0..n as i32).collect();
        idx.sort_by(|&a, &b| {
            let ord = cmp.call(oxi, (a, b));
            ord.cmp(&0)
        });
        idx
    }

    /// Generic binary search over a sorted `OxiScript` array `T[]`; returns found index or `-1`.
    #[oxi::export(index_generic(T, kind = "binary_search_by"))]
    pub fn binary_search_by(
        oxi: &mut Oxi<'_>,
        len: i32,
        probe: OxiFn<'_, (i32,), i32>,
    ) -> i32 {
        let n = usize::try_from(len).unwrap_or(0);
        let mut lo = 0usize;
        let mut hi = n;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let cmp = probe.call(oxi, mid as i32);
            match cmp.cmp(&0) {
                Ordering::Less => lo = mid + 1,
                Ordering::Greater => hi = mid,
                Ordering::Equal => return mid as i32,
            }
        }
        -1
    }

    /// Generic filter over any `OxiScript` array `T[]` using predicate `(item: T) => bool`.
    #[oxi::export(index_generic(T, kind = "filter_by"))]
    pub fn filter_by(
        oxi: &mut Oxi<'_>,
        len: i32,
        pred: OxiFn<'_, (i32,), bool>,
    ) -> Vec<i32> {
        let n = usize::try_from(len).unwrap_or(0);
        let mut out = Vec::new();
        for i in 0..n as i32 {
            if pred.call(oxi, i) {
                out.push(i);
            }
        }
        out
    }

    /// Monomorphized generic numeric clamp (`clampValI32` and `clampValF64`).
    #[oxi::export(types(i32, f64))]
    pub fn clamp_val<T: PartialOrd + Copy>(v: T, lo: T, hi: T) -> T {
        if v < lo {
            lo
        } else if v > hi {
            hi
        } else {
            v
        }
    }

    /// Visit each `i32` item in `items` while `visitor(x)` returns `true`; returns visited count.
    #[oxi::export]
    pub fn visit_i32(
        oxi: &mut Oxi<'_>,
        items: Vec<i32>,
        visitor: OxiFn<'_, (i32,), bool>,
    ) -> i32 {
        let mut count = 0i32;
        for v in items {
            let keep_going = visitor.call(oxi, v);
            count += 1;
            if !keep_going {
                break;
            }
        }
        count
    }

    /// Visit each string item `(s, index)` while `visitor(s, index)` returns `true`.
    #[allow(clippy::needless_pass_by_value)]
    #[oxi::export]
    pub fn visit_strings(
        oxi: &mut Oxi<'_>,
        items: Vec<String>,
        visitor: OxiFn<'_, (String, i32), bool>,
    ) -> i32 {
        let mut count = 0i32;
        for s in &items {
            let keep_going = visitor.call(oxi, (s.as_str(), count));
            count += 1;
            if !keep_going {
                break;
            }
        }
        count
    }

    /// Stateful accumulator handle to test `deinit`, re-entrant borrow checks, and callback interactions.
    #[oxi::export(class)]
    pub struct IntBag {
        items: Vec<i32>,
    }

    impl Default for IntBag {
        fn default() -> Self {
            Self::new()
        }
    }

    #[oxi::export]
    impl IntBag {
        #[oxi::export(constructor)]
        pub fn new() -> Self {
            Self { items: Vec::new() }
        }

        #[oxi::export]
        pub fn push(&mut self, v: i32) {
            self.items.push(v);
        }

        #[allow(clippy::len_without_is_empty)]
        #[oxi::export]
        pub fn len(&self) -> i32 {
            self.items.len() as i32
        }

        #[oxi::export]
        pub fn for_each(&self, oxi: &mut Oxi<'_>, cb: OxiFn<'_, (i32,), bool>) -> i32 {
            let mut visited = 0i32;
            for &x in &self.items {
                visited += 1;
                if !cb.call(oxi, x) {
                    break;
                }
            }
            visited
        }

        #[oxi::export]
        pub fn mutate_each(&mut self, oxi: &mut Oxi<'_>, cb: OxiFn<'_, (i32,), i32>) {
            for x in &mut self.items {
                *x = cb.call(oxi, *x);
            }
        }
    }

    /// Trivial scalar call used to measure exact Wasm boundary crossing fuel overhead.
    #[oxi::export]
    pub fn noop_add(a: i32, b: i32) -> i32 {
        a.wrapping_add(b)
    }
}

pub use bindings::*;
