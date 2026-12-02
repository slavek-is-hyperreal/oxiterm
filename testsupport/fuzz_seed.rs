//! Shared seed convention for every randomized test (included with
//! `#[path = "..."] mod fuzz_seed;`, no extra crate).
//!
//! * `OXI_FUZZ_SEED` unset (merge gate, local `cargo test`): every generator keeps its fixed
//!   default seed, so runs are reproducible and identical to before.
//! * `OXI_FUZZ_SEED=<n>` set (nightly): every generator derives its seed from `n` mixed with a
//!   per-test name, so different tests never share a stream and every night explores new inputs.
//! * A manual knob a test already had (`BA_SEED`, `OXI_SEED`, ...) overrides both.
//!
//! When a test that asked for a seed panics, a panic hook prints the effective seed and a
//! one-line reproduction command right after the panic message (it lands in the test output
//! and so in the uploaded gate logs).
#![allow(dead_code, clippy::all, clippy::pedantic, clippy::nursery)]

use std::cell::RefCell;
use std::sync::Once;

/// Which seed the current thread's test effectively used: `(knob, value)`; `None` knob = the
/// fixed default seeds were used.
type Used = (Option<String>, u64);

thread_local! {
    static USED: RefCell<Option<Used>> = const { RefCell::new(None) };
}

fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn fnv1a(s: &str) -> u64 {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    h
}

/// Pure core: `default` when `base` is `None`, else a nonzero seed mixed from `base` and `name`.
pub fn derive(base: Option<u64>, name: &str, default: u64) -> u64 {
    match base {
        None => default,
        Some(b) => splitmix(b ^ fnv1a(name)) | 1,
    }
}

/// Pure core for range loops: 0 when `base` is `None`, else a 32-bit offset (cannot overflow
/// `seed * k + c` for realistic counts, and keeps the unset run bit-identical).
pub fn derive_offset(base: Option<u64>, name: &str) -> u64 {
    match base {
        None => 0,
        Some(b) => splitmix(b ^ fnv1a(name) ^ 0x0FF5_E7) & 0xFFFF_FFFF,
    }
}

/// `OXI_FUZZ_SEED` as a number (a non-number is hashed, so `OXI_FUZZ_SEED=abc` also works).
pub fn base() -> Option<u64> {
    let v = std::env::var("OXI_FUZZ_SEED").ok()?;
    let v = v.trim();
    if v.is_empty() {
        return None;
    }
    Some(v.parse::<u64>().unwrap_or_else(|_| fnv1a(v)))
}

fn install_hook() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            prev(info);
            USED.with(|u| {
                if let Some((knob, value)) = &*u.borrow() {
                    let t = std::thread::current();
                    let name = t.name().unwrap_or("<test>");
                    match knob {
                        Some(k) => eprintln!(
                            "[fuzz-seed] effective seed: {k}={value}\n[fuzz-seed] reproduce: {k}={value} cargo test -p {} --release --test {} -- {name}",
                            env!("CARGO_PKG_NAME"),
                            env!("CARGO_CRATE_NAME"),
                        ),
                        None => eprintln!(
                            "[fuzz-seed] fixed default seeds (OXI_FUZZ_SEED unset): plain `cargo test -p {} --release --test {} -- {name}` reproduces; OXI_FUZZ_SEED=<n> explores other inputs",
                            env!("CARGO_PKG_NAME"),
                            env!("CARGO_CRATE_NAME"),
                        ),
                    }
                }
            });
        }));
    });
}

fn note(knob: Option<&str>, value: u64) {
    install_hook();
    USED.with(|u| *u.borrow_mut() = Some((knob.map(str::to_string), value)));
}

fn note_base(b: Option<u64>) {
    match b {
        Some(v) => note(Some("OXI_FUZZ_SEED"), v),
        None => note(None, 0),
    }
}

/// Seed for generator `name`: `default` when `OXI_FUZZ_SEED` is unset.
pub fn seed(name: &str, default: u64) -> u64 {
    let b = base();
    note_base(b);
    derive(b, name, default)
}

/// Like `seed`, but a manual knob (`BA_SEED`, ...) wins when set.
pub fn seed_ov(knob: &str, name: &str, default: u64) -> u64 {
    if let Some(v) = std::env::var(knob).ok().and_then(|s| s.trim().parse::<u64>().ok()) {
        note(Some(knob), v);
        return v;
    }
    seed(name, default)
}

/// Offset to add to a loop's seeds (`for seed in 0..n { let seed = seed + off; ... }`): 0 unset.
/// An empty `name` always gives 0 (a caller that was given an explicit manual range).
pub fn offset(name: &str) -> u64 {
    if name.is_empty() {
        return 0;
    }
    let b = base();
    note_base(b);
    derive_offset(b, name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unset_keeps_default_set_differs() {
        assert_eq!(derive(None, "t", 42), 42);
        assert_eq!(derive_offset(None, "t"), 0);
        let a = derive(Some(1), "t", 42);
        let b = derive(Some(2), "t", 42);
        let c = derive(Some(1), "u", 42);
        assert!(a != b && a != c && a != 42 && a & 1 == 1);
        assert_eq!(a, derive(Some(1), "t", 42));
        assert!(derive_offset(Some(1), "t") != derive_offset(Some(2), "t"));
        assert!(derive_offset(Some(1), "t") <= 0xFFFF_FFFF);
    }
}
