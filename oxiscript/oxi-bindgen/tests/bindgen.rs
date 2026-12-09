use oxi_bindgen as oxi;

#[oxi::module(name = "demo", alias = "demo_alt")]
mod demo {
    use oxi_bindgen::{Oxi, OxiFn, OxiStr};

    #[oxi::export(eq)]
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Pair {
        pub a: i32,
        pub b: f64,
    }

    #[oxi::export]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    #[repr(i32)]
    pub enum Mode {
        Fast = 0,
        Exact = 1,
    }

    #[oxi::export(class)]
    pub struct Counter {
        val: i32,
    }

    #[oxi::export]
    impl Counter {
        #[oxi::constructor]
        pub fn new(init: i32) -> Self {
            Self { val: init }
        }

        #[oxi::export]
        pub fn add(&mut self, delta: i32) -> i32 {
            self.val += delta;
            self.val
        }

        #[oxi::export]
        pub fn value(&self) -> i32 {
            self.val
        }

        #[oxi::export]
        pub fn with_mode(&self, m: Mode) -> i32 {
            match m {
                Mode::Fast => self.val,
                Mode::Exact => self.val * 2,
            }
        }
    }

    #[oxi::export]
    pub fn greet(_oxi: &Oxi<'_>, name: OxiStr<'_>) -> String {
        format!("hi, {}", name.as_str())
    }

    #[oxi::export]
    pub fn flip_pair(p: Pair) -> Pair {
        Pair { a: p.a + 1, b: -p.b }
    }

    #[oxi::export(types(i32, f64))]
    pub fn clamp_num<T: PartialOrd + Copy>(v: T, lo: T, hi: T) -> T {
        if v < lo { lo } else if v > hi { hi } else { v }
    }

    #[oxi::export(index_generic(T, kind = "sort_by"))]
    pub fn sort_by(_oxi: &mut Oxi<'_>, _len: i32, _cmp: OxiFn<'_, (i32, i32), i32>) -> Vec<i32> {
        Vec::new()
    }

    #[oxi::export]
    pub fn check_positive(n: i32) -> Result<(), String> {
        if n > 0 { Ok(()) } else { Err("must be positive".into()) }
    }
}

#[test]
fn module_generates_valid_shim_and_export_meta() {
    assert!(demo::OXS_SHIM.contains("export struct Pair implements Eq"));
    assert!(demo::OXS_SHIM.contains("export enum Mode"));
    assert!(demo::OXS_SHIM.contains("export class Counter"));
    assert!(demo::OXS_SHIM.contains("export function clampNumI32"));
    assert!(demo::OXS_SHIM.contains("export function clampNumF64"));
    assert!(demo::OXS_SHIM.contains("export function sortBy<T>(items: T[], cmp: (a: T, b: T) => i32): T[]"));
    assert!(demo::OXS_SHIM.contains("export function checkPositive(n: i32): Result<bool, string>"));
    assert!(demo::OXS_EXPORTS.iter().any(|e| e.field == "oxb_demo_clamp_num_i32"));
    assert!(demo::OXS_EXPORTS.iter().any(|e| e.field == "oxb_demo_clamp_num_f64"));
    assert!(demo::OXS_EXPORTS.iter().any(|e| e.field == "oxb_demo_counter_drop"));
}

/// The two tests below share the static `Counter` handle table (live count) and the pending buffer:
/// run them one at a time (BA-8N3-13, a flaky `live() == 1` under parallel tests).
static SHARED_STATICS: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn handle_table_deinit_borrow_and_deferred_drop() {
    let _serial = SHARED_STATICS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    unsafe {
        let h = demo::oxb_demo_counter_new(10);
        assert!(h > 0);
        assert_eq!(demo::oxb_demo_counter_live(), 1);
        assert_eq!(demo::oxb_demo_counter_add(h, 5), 15);
        assert_eq!(demo::oxb_demo_counter_with_mode(h, demo::Mode::Exact as i32), 30);
        assert_eq!(demo::oxb_demo_counter_drop(h), 1);
        assert_eq!(demo::oxb_demo_counter_live(), 0);
        assert_eq!(demo::oxb_demo_counter_drop(h), 0);
    }

    // Re-entrant drop inside borrow is deferred until the borrow ends; stale handle traps.
    let table: oxi_bindgen::HandleTable<String> = oxi_bindgen::HandleTable::new();
    let h = table.insert(String::from("alive"));
    assert_eq!(table.live_count(), 1);
    table.with(h, |s| {
        assert_eq!(s, "alive");
        assert_eq!(table.drop_handle(h), 1);
        // Deferred: still alive inside `with`, decremented once `with` exits.
        assert_eq!(table.live_count(), 1);
    });
    assert_eq!(table.live_count(), 0);

    let err = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        table.with(h, |_| {});
    }));
    assert!(err.is_err(), "stale handle must panic deterministically");
}

#[test]
fn handle_table_rejects_reentrant_mut_borrow() {
    let table: oxi_bindgen::HandleTable<i32> = oxi_bindgen::HandleTable::new();
    let h = table.insert(7);
    let err = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        table.with_mut(h, |_| {
            table.with(h, |_| {});
        });
    }));
    assert!(err.is_err());
    assert_eq!(table.drop_handle(h), 1);
    assert_eq!(table.live_count(), 0);
}

#[test]
fn wire_roundtrip_flat_and_nested() {
    let p = demo::Pair { a: -42, b: 3.25 };
    let mut w = oxi_bindgen::WireWriter::new();
    oxi_bindgen::OxiWire::write_wire(&p, &mut w);
    let b = w.finish();
    let p2: demo::Pair = oxi_bindgen::OxiWire::read_wire(&mut oxi_bindgen::WireReader::new(&b));
    assert_eq!(p, p2);
}

#[test]
fn native_raw_calls_roundtrip_pending() {
    let _serial = SHARED_STATICS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    unsafe {
        let h = demo::oxb_demo_counter_new(4);
        assert_eq!(demo::oxb_demo_counter_value(h), 4);
        assert_eq!(demo::oxb_demo_counter_drop(h), 1);

        let len = demo::oxb_demo_flip_pair(-42, 3.25);
        assert!(len > 0);
        let out = oxi_bindgen::rt::take_pending();
        assert_eq!(out.len(), len as usize);
        let got: demo::Pair = oxi_bindgen::OxiWire::read_wire(&mut oxi_bindgen::WireReader::new(&out));
        assert_eq!(got, demo::Pair { a: -41, b: -3.25 });

        assert_eq!(demo::oxb_demo_clamp_num_i32(100, 0, 10), 10);
        assert_eq!(demo::oxb_demo_clamp_num_f64(-2.5, 0.0, 1.0).to_bits(), 0.0f64.to_bits());
        assert_eq!(demo::oxb_demo_check_positive(1), 0);
        let err_code = demo::oxb_demo_check_positive(0);
        assert!(err_code < 0);
        let eb = oxi_bindgen::rt::take_pending();
        assert_eq!(eb.len(), (-(err_code + 1)) as usize);
        assert_eq!(String::from_utf8(eb).unwrap(), "must be positive");
    }
    let _ = (demo::greet, demo::sort_by);
}
