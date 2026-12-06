//! BA-IO2-02: descriptors that `oxi` itself INHERITED without close-on-exec (from a CI runner, a
//! shell's `exec 9<file`, a supervisor) never reach a `host:proc` child. Its own test binary: the
//! test clears close-on-exec on a descriptor, which is process-wide.
#![cfg(unix)]

use oxiscript_hostio::{ProcConfig, ProcProvider};
use oxiscript_runtime::capability::{CapabilityProvider, InstanceCtx, Value};

#[test]
fn ba_io2_02_an_inherited_descriptor_never_reaches_the_child() {
    // stand-ins for descriptors inherited from the parent: open, then clear close-on-exec
    let inherited: Vec<std::fs::File> = (0..3).map(|_| std::fs::File::open("/dev/null").unwrap()).collect();
    for f in &inherited {
        rustix::io::fcntl_setfd(f, rustix::io::FdFlags::empty()).unwrap();
        assert!(!rustix::io::fcntl_getfd(f).unwrap().contains(rustix::io::FdFlags::CLOEXEC));
    }
    let p = ProcProvider::new(&["/bin/ls".to_string()], ProcConfig::default()).unwrap();
    let itf = p.interface().clone();
    let mut cap = p.instantiate(&InstanceCtx { namespace: "t".into(), seed: 1 });
    let f = |n: &str| itf.fns.iter().find(|x| x.name == n).unwrap().clone();
    let Ok(Some(Value::I32(cmd))) = cap.call(&f("command"), &[Value::I32(0)]) else { panic!() };
    cap.call(&f("arg"), &[Value::I32(cmd), Value::Str("/proc/self/fd".into())]).unwrap();
    let Ok(Some(Value::I32(run))) = cap.call(&f("run"), &[Value::I32(cmd), Value::I32(0)]) else { panic!() };
    let Ok(Some(Value::Bytes(out))) = cap.call(&f("stdout"), &[Value::I32(run), Value::I32(0), Value::I32(65536)]) else { panic!() };
    let mut fds: Vec<i32> = String::from_utf8_lossy(&out).split_whitespace().map(|x| x.parse().unwrap()).collect();
    fds.sort_unstable();
    // 0, 1, 2 and the descriptor `ls` opens to list the directory
    assert!(fds.starts_with(&[0, 1, 2]) && fds.iter().all(|f| *f <= 3), "the child can see descriptors {fds:?}");
    drop(inherited);
}
