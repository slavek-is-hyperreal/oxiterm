//! The `host:fs@1` capability object: handles, statuses, budgets (stage 8.IO).
#![cfg(unix)]
#![allow(clippy::doc_markdown, clippy::many_single_char_names, clippy::similar_names, clippy::too_many_lines, clippy::cast_possible_wrap, clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::single_char_pattern, clippy::unnecessary_to_owned, clippy::redundant_closure_for_method_calls, clippy::map_unwrap_or)]

use oxiscript_abi::idl::Interface;
use oxiscript_hostio::fs::{parse_grant, FsProvider, MAX_OPS_PER_TURN, MAX_WRITE_TOTAL};
use oxiscript_runtime::capability::{Capability, CapabilityProvider, HostError, InstanceCtx, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

static N: AtomicU32 = AtomicU32::new(0);

struct Rig {
    base: PathBuf,
    cap: Box<dyn Capability>,
    itf: Interface,
    dir: i32,
}

impl Rig {
    fn new(specs: &[&str]) -> Rig {
        let base = std::env::temp_dir().join(format!("oxs-io-prov-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(base.join("a")).unwrap();
        std::fs::create_dir_all(base.join("b")).unwrap();
        let grants: Vec<_> = specs.iter().map(|s| parse_grant(&s.replace("@", &format!("{}/", base.display()))).unwrap()).collect();
        let p = FsProvider::new(&grants, 64).unwrap();
        let itf = p.interface().clone();
        let mut cap = p.instantiate(&InstanceCtx { namespace: "t".into(), seed: 0x1234_5678 });
        let dir = match call(&mut cap, &itf, "root", &[Value::I32(0)]) {
            Ok(Some(Value::I32(h))) => h,
            other => panic!("{other:?}"),
        };
        Rig { base, cap, itf, dir }
    }
    fn c(&mut self, f: &str, rest: &[Value]) -> Result<Option<Value>, HostError> {
        let mut args = vec![Value::I32(self.dir)];
        args.extend_from_slice(rest);
        call(&mut self.cap, &self.itf, f, &args)
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn call(cap: &mut Box<dyn Capability>, itf: &Interface, f: &str, args: &[Value]) -> Result<Option<Value>, HostError> {
    let func = itf.fns.iter().find(|x| x.name == f).unwrap_or_else(|| panic!("no fn {f}"));
    cap.call(func, args)
}

fn s(v: &str) -> Value {
    Value::Str(v.to_string())
}

#[test]
fn bad_and_foreign_handles_are_denied_never_trusted() {
    let mut r = Rig::new(&["@a", "@b:ro"]);
    for forged in [0, 1, -1, 7, i32::MAX, i32::MIN, r.dir ^ 1, r.dir.wrapping_add(1), r.dir.wrapping_sub(1)] {
        if forged == r.dir {
            continue;
        }
        let got = call(&mut r.cap, &r.itf, "kind", &[Value::I32(forged), s("")]);
        // a forged number is either unknown (Denied) or, with astronomically small chance, one of
        // the other grant's handles (a different directory the operator also granted)
        let other = call(&mut r.cap, &r.itf, "root", &[Value::I32(1)]).unwrap();
        if Some(Value::I32(forged)) != other {
            assert_eq!(got, Err(HostError::Denied), "handle {forged}");
        }
    }
    assert_eq!(call(&mut r.cap, &r.itf, "is_read_only", &[Value::I32(99)]), Err(HostError::Denied));
    assert_eq!(r.c("kind", &[s("")]).unwrap(), Some(Value::I32(2)));
}

#[test]
fn roots_have_names_modes_and_stable_handles() {
    let mut r = Rig::new(&["@a", "two=@b:ro"]);
    assert_eq!(call(&mut r.cap, &r.itf, "root_count", &[]), Ok(Some(Value::I32(2))));
    assert_eq!(call(&mut r.cap, &r.itf, "root_name", &[Value::I32(0)]), Ok(Some(s("a"))));
    assert_eq!(call(&mut r.cap, &r.itf, "root_name", &[Value::I32(1)]), Ok(Some(s("two"))));
    assert_eq!(call(&mut r.cap, &r.itf, "root_name", &[Value::I32(2)]), Err(HostError::Status(25)));
    assert_eq!(call(&mut r.cap, &r.itf, "root", &[Value::I32(-1)]), Err(HostError::Status(25)));
    let h0 = call(&mut r.cap, &r.itf, "root", &[Value::I32(0)]).unwrap();
    assert_eq!(h0, call(&mut r.cap, &r.itf, "root", &[Value::I32(0)]).unwrap(), "the same handle every time");
    let h1 = match call(&mut r.cap, &r.itf, "root", &[Value::I32(1)]).unwrap() {
        Some(Value::I32(h)) => h,
        other => panic!("{other:?}"),
    };
    assert_eq!(call(&mut r.cap, &r.itf, "is_read_only", &[Value::I32(h1)]), Ok(Some(Value::I32(1))));
    assert_eq!(call(&mut r.cap, &r.itf, "is_read_only", &[Value::I32(r.dir)]), Ok(Some(Value::I32(0))));
    // a write through the read-only grant is refused; the same call on the other grant works
    let w = [Value::I32(h1), s("x.txt"), Value::Bytes(b"x".to_vec())];
    assert_eq!(call(&mut r.cap, &r.itf, "write_file", &w), Err(HostError::Status(18)));
    assert!(!r.base.join("b/x.txt").exists());
    assert_eq!(r.c("write_file", &[s("x.txt"), Value::Bytes(b"x".to_vec())]), Ok(None));
    assert!(r.base.join("a/x.txt").exists());
    // each grant is its own world: a's file is not in b
    assert_eq!(call(&mut r.cap, &r.itf, "exists", &[Value::I32(h1), s("x.txt")]), Ok(Some(Value::I32(0))));
}

#[test]
fn every_call_is_charged_and_the_turn_budget_resets() {
    let mut r = Rig::new(&["@a"]);
    r.c("exists", &[s("x")]).unwrap();
    assert!(r.cap.take_fuel_cost() > 0, "a path call costs host time and is charged");
    assert_eq!(r.cap.take_fuel_cost(), 0, "read and reset");
    r.cap.begin_turn();
    for _ in 0..MAX_OPS_PER_TURN {
        r.c("exists", &[s("x")]).unwrap();
    }
    assert_eq!(r.c("exists", &[s("x")]), Err(HostError::Status(22)), "call number {} of a turn", MAX_OPS_PER_TURN + 1);
    r.cap.begin_turn();
    assert!(r.c("exists", &[s("x")]).is_ok());
}

#[test]
fn bad_arguments_and_limits_have_statuses() {
    let mut r = Rig::new(&["@a"]);
    r.c("write_file", &[s("f"), Value::Bytes(vec![b'a'; 100])]).unwrap();
    assert_eq!(r.c("read", &[s("f"), Value::I64(-1), Value::I32(10)]), Err(HostError::Status(25)));
    assert_eq!(r.c("read", &[s("f"), Value::I64(0), Value::I32(-1)]), Err(HostError::Status(25)));
    assert_eq!(r.c("read", &[s("f"), Value::I64(0), Value::I32(65_537)]), Err(HostError::Status(25)));
    assert_eq!(r.c("list", &[s(""), Value::I32(-1)]), Err(HostError::Status(25)));
    assert_eq!(r.c("read", &[s("../f"), Value::I64(0), Value::I32(1)]), Err(HostError::Status(17)));
    assert_eq!(r.c("read", &[s("nope"), Value::I64(0), Value::I32(1)]), Err(HostError::Status(16)));
    assert_eq!(r.c("read", &[s("f"), Value::I64(98), Value::I32(10)]), Ok(Some(Value::Bytes(b"aa".to_vec()))));
    assert_eq!(r.c("read_str", &[s("f"), Value::I64(0), Value::I32(3)]), Err(HostError::Status(25)));
}

#[test]
fn a_run_may_write_only_so_much() {
    let mut r = Rig::new(&["@a"]);
    let chunk = vec![b'z'; 64 * 1024];
    let per_turn = (oxiscript_hostio::fs::MAX_BYTES_PER_TURN / chunk.len() as u64) as usize;
    let mut written = 0u64;
    let mut stopped = false;
    'outer: for _turn in 0..(MAX_WRITE_TOTAL / oxiscript_hostio::fs::MAX_BYTES_PER_TURN + 2) {
        r.cap.begin_turn();
        for _ in 0..per_turn {
            match r.c("write_file", &[s("big"), Value::Bytes(chunk.clone())]) {
                Ok(_) => written += chunk.len() as u64,
                Err(HostError::Status(22)) => {
                    stopped = true;
                    break 'outer;
                }
                Err(e) => panic!("{e:?}"),
            }
        }
    }
    assert!(stopped, "the write quota never stopped the program");
    assert!(written <= MAX_WRITE_TOTAL, "wrote {written}");
}
