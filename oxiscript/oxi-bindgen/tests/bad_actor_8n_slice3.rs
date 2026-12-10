//! BAD ACTOR 8.N slice 3 (oxi-bindgen runtime): attacks on the handle table and the wire format.
//! Report: docs/stages/8.N/bad-actor-slice3.md.

use oxi_bindgen::{HandleTable, WireReader};

/// BA-8N3-01: a callback that runs while Rust holds `&self` of a handle (`with`) can create new
/// objects of the same class. If that grows the slot vector, the reference handed to the Rust
/// method must stay valid: it is the address the nested borrow of the same handle sees.
#[test]
fn ba_8n3_01_borrow_survives_table_growth_during_callback() {
    let table: HandleTable<Vec<u32>> = HandleTable::new();
    let h = table.insert(vec![1, 2, 3]);
    table.with(h, |outer| {
        let before = core::ptr::from_ref(outer);
        // what a callback into OxiScript may do: construct many objects of the same class
        let more: Vec<i32> = (0..4096u32).map(|i| table.insert(vec![i])).collect();
        let now = table.with(h, core::ptr::from_ref);
        assert_eq!(before, now, "the slot moved while Rust held a reference to it (use after free)");
        assert_eq!(outer.as_slice(), &[1, 2, 3]);
        for m in more {
            assert_eq!(table.drop_handle(m), 1);
        }
    });
    assert_eq!(table.live_count(), 1);
}

/// Same for `with_mut` (`&mut self` methods such as `IntBag.mutateEach`): growth from a callback
/// must not move the value under the exclusive borrow.
#[test]
fn ba_8n3_01_mut_borrow_survives_table_growth_during_callback() {
    let table: HandleTable<Vec<u32>> = HandleTable::new();
    let h = table.insert(vec![7]);
    table.with_mut(h, |v| {
        let before = core::ptr::from_mut(v) as usize;
        for i in 0..4096u32 {
            let _ = table.insert(vec![i]);
        }
        v.push(8);
        assert_eq!(before, core::ptr::from_mut(v) as usize);
    });
    assert_eq!(table.with(h, Clone::clone), vec![7, 8]);
}

/// Deferred drop of the borrowed handle while the table grows, then reuse of the slot.
#[test]
fn ba_8n3_01_deferred_drop_with_growth_and_slot_reuse() {
    let table: HandleTable<String> = HandleTable::new();
    let h = table.insert("held".to_string());
    table.with(h, |s| {
        assert_eq!(table.drop_handle(h), 1, "deinit during the borrow is deferred");
        for i in 0..1000 {
            let _ = table.insert(format!("{i}"));
        }
        assert_eq!(s, "held");
    });
    // the deferred drop happened at the end of the borrow: the old handle is stale now
    assert_eq!(table.drop_handle(h), 0);
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| table.with(h, String::len)));
    assert!(r.is_err(), "a stale handle must not reach the new occupant of its slot");
}

/// Forged handles: zero, negative, a wrong generation, an index past the end.
#[test]
fn ba_8n3_forged_handles_are_refused() {
    let table: HandleTable<u8> = HandleTable::new();
    let h = table.insert(1);
    for forged in [0, -1, i32::MIN, h + 1, h ^ (1 << 16), (h & !0xFFFF) | 0xFFFF] {
        assert_eq!(table.drop_handle(forged), 0, "forged {forged:#x}");
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| table.with(forged, |v| *v)));
        assert!(r.is_err(), "forged handle {forged:#x} reached a value");
    }
    assert_eq!(table.drop_handle(h), 1);
    assert_eq!(table.drop_handle(h), 0, "double free is a no-op");
}

/// Wire reader: lengths near `u32::MAX` must not overflow the cursor arithmetic or allocate.
#[test]
fn ba_8n3_wire_reader_huge_lengths_fail_cleanly() {
    let mut buf = Vec::new();
    buf.extend_from_slice(&u32::MAX.to_le_bytes());
    buf.extend_from_slice(b"abc");
    let r = std::panic::catch_unwind(|| {
        let mut rd = WireReader::new(&buf);
        let _ = rd.read_bytes();
    });
    assert!(r.is_err(), "a length past the buffer must be refused (trap 10 in Wasm)");
    let r2 = std::panic::catch_unwind(|| {
        let mut rd = WireReader::new(&buf);
        let _ = rd.read_str();
    });
    assert!(r2.is_err());
}
