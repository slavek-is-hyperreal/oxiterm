//! `host:proc@1`: grants, argument handling, environment, limits and escape attempts (stage 8.IO slice 2).
#![cfg(unix)]
#![allow(clippy::many_single_char_names, clippy::struct_field_names, clippy::cloned_ref_to_slice_refs, clippy::similar_names, clippy::doc_markdown, clippy::too_many_lines, clippy::cast_possible_wrap, clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::type_complexity)]

use oxiscript_abi::idl::Interface;
use oxiscript_hostio::{ProcConfig, ProcProvider};
use oxiscript_runtime::capability::{Capability, CapabilityProvider, HostError, InstanceCtx, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

static N: AtomicU32 = AtomicU32::new(0);

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("oxs-proc-{}-{}-{tag}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&d).unwrap();
    d
}

struct Rig {
    cap: Box<dyn Capability>,
    itf: Interface,
}

#[derive(Debug)]
struct Out {
    code: i32,
    outcome: i32,
    truncated: i32,
    out: Vec<u8>,
    err: Vec<u8>,
}

/// The programs to grant. Where two of them are the same file (merged `/usr`, or a multi-call
/// coreutils where `true`, `false` and `echo` are one binary chosen by argv[0]), the later one is
/// granted as a private copy under the same base name: the provider refuses the same file twice,
/// and argv[0] (the name as typed) still picks the right tool.
fn distinct(progs: &[&str]) -> Vec<String> {
    use std::os::unix::fs::MetadataExt;
    // the provider compares device and inode, so hard links (not only symlinks) are the same file
    let mut seen: Vec<(u64, u64)> = Vec::new();
    let mut out = Vec::new();
    for p in progs {
        let canon = std::fs::canonicalize(p).unwrap_or_else(|_| PathBuf::from(p));
        let id = std::fs::metadata(&canon).map_or((0, 0), |m| (m.dev(), m.ino()));
        if seen.contains(&id) {
            let base = std::path::Path::new(p).file_name().unwrap();
            let copy = tmp("dup").join(base);
            std::fs::copy(&canon, &copy).unwrap();
            out.push(copy.to_str().unwrap().to_string());
        } else {
            seen.push(id);
            out.push((*p).to_string());
        }
    }
    out
}

fn rig_with(progs: &[&str], cfg: ProcConfig) -> Rig {
    let programs = distinct(progs);
    let p = ProcProvider::new(&programs, cfg).unwrap();
    let itf = p.interface().clone();
    let cap = p.instantiate(&InstanceCtx { namespace: "t".into(), seed: 0x1234_5678 });
    Rig { cap, itf }
}

fn rig(progs: &[&str]) -> Rig {
    rig_with(progs, ProcConfig::default())
}

fn cfg(timeout: u64, kib: usize, env: &[&str]) -> ProcConfig {
    ProcConfig::new(timeout, kib, env.iter().map(ToString::to_string).collect()).unwrap()
}

fn s(v: &str) -> Value {
    Value::Str(v.to_string())
}

fn st(r: &Result<Option<Value>, HostError>) -> i32 {
    match r {
        Err(HostError::Status(n)) => *n,
        Err(HostError::Denied) => 2,
        other => panic!("expected a status, got {other:?}"),
    }
}

impl Rig {
    fn c(&mut self, f: &str, args: &[Value]) -> Result<Option<Value>, HostError> {
        let func = self.itf.fns.iter().find(|x| x.name == f).unwrap_or_else(|| panic!("no fn {f}")).clone();
        self.cap.call(&func, args)
    }
    fn i(&mut self, f: &str, args: &[Value]) -> i32 {
        match self.c(f, args) {
            Ok(Some(Value::I32(v))) => v,
            other => panic!("{f}: {other:?}"),
        }
    }
    fn bytes(&mut self, f: &str, args: &[Value]) -> Vec<u8> {
        match self.c(f, args) {
            Ok(Some(Value::Bytes(v))) => v,
            other => panic!("{f}: {other:?}"),
        }
    }
    fn all(&mut self, f: &str, h: &Value, size: i32) -> Vec<u8> {
        let mut v = Vec::new();
        while (v.len() as i32) < size {
            v.extend(self.bytes(f, &[h.clone(), Value::I32(v.len() as i32), Value::I32(65536)]));
        }
        v
    }
    /// Builds and runs a command; `Err` is the status of `run`.
    fn go(&mut self, prog: i32, args: &[&str], stdin: &[u8], timeout_ms: i32) -> Result<Out, i32> {
        let cmd = self.i("command", &[Value::I32(prog)]);
        for a in args {
            self.c("arg", &[Value::I32(cmd), s(a)]).unwrap();
        }
        if !stdin.is_empty() {
            self.c("stdin", &[Value::I32(cmd), Value::Bytes(stdin.to_vec())]).unwrap();
        }
        let r = self.c("run", &[Value::I32(cmd), Value::I32(timeout_ms)]);
        let Ok(Some(Value::I32(run))) = r else { return Err(st(&r)) };
        let h = Value::I32(run);
        let n = self.i("stdout_size", &[h.clone()]);
        let m = self.i("stderr_size", &[h.clone()]);
        let o = Out {
            code: self.i("exit_code", &[h.clone()]),
            outcome: self.i("outcome", &[h.clone()]),
            truncated: self.i("truncated", &[h.clone()]),
            out: self.all("stdout", &h, n),
            err: self.all("stderr", &h, m),
        };
        self.c("release", &[h]).unwrap();
        Ok(o)
    }
}

fn text(v: &[u8]) -> String {
    String::from_utf8_lossy(v).into_owned()
}

fn alive(pid: i32) -> bool {
    std::path::Path::new(&format!("/proc/{pid}")).exists() && std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "))
}

#[test]
fn grants_are_absolute_regular_executable_and_unique() {
    let d = tmp("grants");
    let plain = d.join("plain.txt");
    std::fs::write(&plain, "x").unwrap();
    let c = ProcConfig::default;
    for (bad, why) in [("echo", "absolute"), ("./echo", "absolute"), ("/nonexistent/prog", "no such"), ("/bin", "regular"), (plain.to_str().unwrap(), "executable"), ("", "")] {
        let e = ProcProvider::new(&[bad.to_string()], c()).err().unwrap_or_else(|| panic!("`{bad}` was accepted"));
        assert!(e.contains(why), "{bad}: {e}");
    }
    assert!(ProcProvider::new(&[], c()).is_err());
    let twice = d.join("true-again");
    std::os::unix::fs::symlink("/bin/true", &twice).unwrap();
    assert!(ProcProvider::new(&["/bin/true".to_string(), twice.to_str().unwrap().to_string()], c()).is_err(), "the same file twice");
    assert!(oxiscript_hostio::parse_programs(&["/bin/true,,/bin/false".to_string()]).is_err());
    assert_eq!(oxiscript_hostio::parse_programs(&["/bin/true,/bin/false".to_string(), "/bin/echo".to_string()]).unwrap().len(), 3);
    // a symlink is resolved at start; the program sees the name as typed
    let link = d.join("t");
    std::os::unix::fs::symlink("/bin/true", &link).unwrap();
    let mut r = rig(&[link.to_str().unwrap()]);
    assert_eq!(r.c("program_name", &[Value::I32(0)]).unwrap(), Some(Value::Str(link.to_str().unwrap().to_string())));
}

#[test]
fn meta_executors_and_loader_variables_are_warned_about() {
    for p in ["/bin/sh", "/usr/bin/env", "/usr/bin/find"] {
        if std::path::Path::new(p).exists() {
            let w = ProcProvider::new(&[p.to_string()], ProcConfig::default()).unwrap();
            assert!(w.warnings().iter().any(|m| m.contains("anything the operator can")), "{p}: {:?}", w.warnings());
        }
    }
    let w = ProcProvider::new(&["/bin/true".to_string()], cfg(5, 4, &["LD_PRELOAD"])).unwrap();
    assert!(w.warnings().iter().any(|m| m.contains("LD_PRELOAD")), "{:?}", w.warnings());
    assert_eq!(ProcProvider::new(&["/bin/true".to_string()], ProcConfig::default()).unwrap().warnings(), &[] as &[String]);
    for bad in ["", "1X", "A B", "A=B", "A-B"] {
        assert!(ProcConfig::new(5, 4, vec![bad.to_string()]).is_err(), "{bad}");
    }
    assert!(ProcConfig::new(0, 4, vec![]).is_err() && ProcConfig::new(601, 4, vec![]).is_err() && ProcConfig::new(5, 0, vec![]).is_err());
}

#[test]
fn exit_codes_and_output_are_returned() {
    let mut r = rig(&["/bin/true", "/bin/false", "/bin/echo"]);
    assert_eq!(r.i("program_count", &[]), 3);
    let t = r.go(0, &[], b"", 0).unwrap();
    assert_eq!((t.code, t.outcome, t.truncated), (0, 0, 0));
    let f = r.go(1, &[], b"", 0).unwrap();
    assert_eq!((f.code, f.outcome), (1, 0));
    let e = r.go(2, &["hello", "wörld"], b"", 0).unwrap();
    assert_eq!(text(&e.out), "hello wörld\n");
    assert_eq!(e.err, b"");
}

#[test]
fn arguments_are_never_interpreted() {
    let mut r = rig(&["/bin/echo"]);
    let nasty = ["; touch /nonexistent_dir/pwned", "$HOME", "`id`", "$(id)", "*", "~", "a b  c", "-n", "--", "\n", "'quoted'", "\"dq\"", "&& false", "| cat", "> out.txt", "\\", "-e", "x\\ny"];
    let o = r.go(0, &nasty, b"", 0).unwrap();
    let expect = format!("{}\n", nasty.join(" "));
    assert_eq!(text(&o.out), expect, "echo of a hostile argument list");
    assert!(!std::path::Path::new("out.txt").exists());
}

#[test]
fn argument_limits_and_text_rules() {
    let mut r = rig(&["/bin/true"]);
    let cmd = r.i("command", &[Value::I32(0)]);
    let h = Value::I32(cmd);
    assert_eq!(st(&r.c("arg", &[h.clone(), s("a\0b")])), 16, "NUL");
    assert_eq!(st(&r.c("arg", &[h.clone(), s(&"x".repeat(4097))])), 16, "one argument too long");
    for _ in 0..256 {
        r.c("arg", &[h.clone(), s("x")]).unwrap();
    }
    assert_eq!(st(&r.c("arg", &[h.clone(), s("x")])), 16, "257th argument");
    // total size: 32 arguments of 4096 bytes fit (128 KiB), 33 do not
    let c2 = r.i("command", &[Value::I32(0)]);
    let h2 = Value::I32(c2);
    let big = "y".repeat(4095);
    for _ in 0..32 {
        r.c("arg", &[h2.clone(), s(&big)]).unwrap();
    }
    assert_eq!(st(&r.c("arg", &[h2.clone(), s(&big)])), 16, "128 KiB in all");
    // stdin
    let c3 = r.i("command", &[Value::I32(0)]);
    let h3 = Value::I32(c3);
    r.c("stdin", &[h3.clone(), Value::Bytes(vec![0; 1024 * 1024])]).unwrap();
    assert_eq!(st(&r.c("stdin", &[h3.clone(), Value::Bytes(vec![0])])), 17, "over 1 MiB of stdin");
    // bad index
    for idx in [-1, 1, 99, i32::MIN, i32::MAX] {
        assert_eq!(st(&r.c("command", &[Value::I32(idx)])), 16, "{idx}");
    }
    assert_eq!(st(&r.c("program_name", &[Value::I32(1)])), 16);
    // a refused call leaves the command usable and `discard` frees it
    r.c("discard", &[h]).unwrap();
    assert_eq!(st(&r.c("discard", &[Value::I32(cmd)])), 2, "freed twice");
}

#[test]
fn the_environment_is_empty_unless_the_operator_lists_variables() {
    // `env` with no arguments prints its environment
    let mut r = rig(&["/usr/bin/env"]);
    let o = r.go(0, &[], b"", 0).unwrap();
    assert_eq!(text(&o.out), "", "an inherited variable reached the child: {}", text(&o.out));
    std::env::set_var("OXS_PROC_TEST_VISIBLE", "yes");
    std::env::set_var("OXS_PROC_TEST_HIDDEN", "secret");
    let mut r = rig_with(&["/usr/bin/env"], cfg(10, 64, &["OXS_PROC_TEST_VISIBLE", "OXS_PROC_TEST_MISSING"]));
    let o = r.go(0, &[], b"", 0).unwrap();
    assert_eq!(text(&o.out), "OXS_PROC_TEST_VISIBLE=yes\n");
    // the program cannot add one: an argument that looks like an assignment is just an argument (env then runs it as a command and fails)
    let o = r.go(0, &["LD_PRELOAD=/tmp/evil.so", "/bin/true"], b"", 0).unwrap();
    assert!(!text(&o.out).contains("LD_PRELOAD"), "{}", text(&o.out));
}

#[test]
fn stdin_reaches_the_child_and_is_otherwise_empty() {
    let mut r = rig(&["/bin/cat"]);
    let o = r.go(0, &[], b"through a pipe", 0).unwrap();
    assert_eq!(text(&o.out), "through a pipe");
    // nothing given: stdin is /dev/null (cat ends at once instead of reading the operator's terminal)
    let t = Instant::now();
    let o = r.go(0, &[], b"", 0).unwrap();
    assert_eq!((o.code, o.out.len()), (0, 0));
    assert!(t.elapsed() < Duration::from_secs(5));
    // a megabyte through the pipe both ways
    let big: Vec<u8> = (0..1024 * 1024).map(|i| (i % 251) as u8).collect();
    let o = r.go(0, &[], &big, 0).unwrap();
    assert_eq!(o.out, big);
}

#[test]
fn a_child_that_never_reads_a_large_stdin_cannot_block_the_host() {
    let mut r = rig_with(&["/bin/sleep"], cfg(10, 64, &[]));
    let t = Instant::now();
    let o = r.go(0, &["30"], &vec![7u8; 1024 * 1024], 300).unwrap();
    assert_eq!(o.outcome, 2, "{o:?}");
    assert!(t.elapsed() < Duration::from_secs(5), "took {:?}", t.elapsed());
}

#[test]
fn the_time_limit_kills_the_child_and_the_operator_limit_caps_the_request() {
    let mut r = rig_with(&["/bin/sleep"], cfg(1, 64, &[]));
    let t = Instant::now();
    let o = r.go(0, &["30"], b"", 200).unwrap();
    assert_eq!((o.outcome, o.code), (2, -1), "{o:?}");
    assert!(t.elapsed() < Duration::from_secs(3), "took {:?}", t.elapsed());
    // the operator's limit is 1 s: a request for an hour (or 0) is lowered to it
    for req in [0, i32::MAX] {
        let t = Instant::now();
        let o = r.go(0, &["30"], b"", req).unwrap();
        assert_eq!(o.outcome, 2, "{o:?}");
        assert!(t.elapsed() < Duration::from_secs(4), "request {req}: took {:?}", t.elapsed());
    }
    // a negative timeout is a bad argument and the command is still consumed
    let cmd = r.i("command", &[Value::I32(0)]);
    assert_eq!(st(&r.c("run", &[Value::I32(cmd), Value::I32(-1)])), 16);
    assert_eq!(st(&r.c("discard", &[Value::I32(cmd)])), 2);
}

#[test]
fn a_signal_is_reported_as_outcome_one() {
    let mut r = rig(&["/bin/sh"]);
    let o = r.go(0, &["-c", "kill -9 $$"], b"", 0).unwrap();
    assert_eq!((o.outcome, o.code), (1, -1), "{o:?}");
}

#[test]
fn grandchildren_do_not_survive_the_run() {
    let mut r = rig_with(&["/bin/sh"], cfg(5, 64, &[]));
    // a background process that keeps the output pipes open and would run for a minute
    let o = r.go(0, &["-c", "sleep 60 & echo $!"], b"", 0).unwrap();
    assert_eq!(o.outcome, 0, "{o:?}");
    let pid: i32 = text(&o.out).trim().parse().expect("the shell prints the pid");
    let end = Instant::now() + Duration::from_secs(3);
    while alive(pid) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!alive(pid), "the background child {pid} outlived the run");
    // the same on a timeout
    let o = r.go(0, &["-c", "sleep 60 & echo $!; sleep 60"], b"", 400).unwrap();
    assert_eq!(o.outcome, 2);
    let pid: i32 = text(&o.out).trim().parse().unwrap();
    let end = Instant::now() + Duration::from_secs(3);
    while alive(pid) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!alive(pid), "the background child {pid} outlived the timeout");
}

#[test]
fn output_over_the_cap_is_dropped_and_reported() {
    let mut r = rig_with(&["/usr/bin/head", "/usr/bin/yes"], cfg(2, 4, &[]));
    // 100000 bytes of output, 4 KiB kept
    let o = r.go(0, &["-c", "100000", "/dev/zero"], b"", 0).unwrap();
    assert_eq!((o.code, o.out.len(), o.truncated), (0, 4096, 1), "{}", o.out.len());
    // an endless writer is stopped by the time limit and never fills memory
    let o = r.go(1, &[], b"", 500).unwrap();
    assert_eq!((o.outcome, o.out.len(), o.truncated & 1), (2, 4096, 1));
    // stderr has its own cap and bit
    let mut r = rig_with(&["/bin/sh"], cfg(5, 1, &[]));
    let o = r.go(0, &["-c", "head -c 5000 /dev/zero >&2"], b"", 0).unwrap();
    assert_eq!((o.err.len(), o.out.len(), o.truncated), (1024, 0, 2));
}

#[test]
fn ranged_reads_and_handles_are_checked() {
    let mut r = rig(&["/bin/echo", "/bin/true"]);
    let cmd = r.i("command", &[Value::I32(0)]);
    r.c("arg", &[Value::I32(cmd), s("0123456789")]).unwrap();
    let run = r.i("run", &[Value::I32(cmd), Value::I32(0)]);
    let rv = Value::I32(run);
    assert_eq!(r.bytes("stdout", &[rv.clone(), Value::I32(2), Value::I32(3)]), b"234");
    assert_eq!(r.bytes("stdout", &[rv.clone(), Value::I32(100), Value::I32(3)]), b"");
    assert_eq!(r.bytes("stdout", &[rv.clone(), Value::I32(0), Value::I32(0)]), b"");
    assert_eq!(st(&r.c("stdout", &[rv.clone(), Value::I32(-1), Value::I32(3)])), 16);
    assert_eq!(st(&r.c("stdout", &[rv.clone(), Value::I32(0), Value::I32(65537)])), 16);
    assert_eq!(st(&r.c("stdout", &[rv.clone(), Value::I32(0), Value::I32(-1)])), 16);
    // a Cmd is not a Run and a Run is not a Cmd, and forged numbers mean nothing
    let cmd2 = r.i("command", &[Value::I32(1)]);
    assert_eq!(st(&r.c("exit_code", &[Value::I32(cmd2)])), 2);
    assert_eq!(st(&r.c("arg", &[rv.clone(), s("x")])), 2);
    for forged in [0, 1, -1, 7, i32::MAX, i32::MIN, run ^ 1, run.wrapping_add(1), run.wrapping_sub(1), cmd2 ^ 1] {
        for f in ["exit_code", "outcome", "stdout_size", "release"] {
            assert_eq!(st(&r.c(f, &[Value::I32(forged)])), 2, "{f}({forged})");
        }
    }
    r.c("release", &[rv.clone()]).unwrap();
    assert_eq!(st(&r.c("exit_code", &[rv.clone()])), 2, "after release");
    assert_eq!(st(&r.c("release", &[rv])), 2, "released twice");
}

#[test]
fn live_handles_and_run_counts_are_limited() {
    let mut r = rig(&["/bin/true"]);
    // 8 live commands
    let hs: Vec<i32> = (0..8).map(|_| r.i("command", &[Value::I32(0)])).collect();
    assert_eq!(st(&r.c("command", &[Value::I32(0)])), 17);
    for h in &hs {
        r.c("discard", &[Value::I32(*h)]).unwrap();
    }
    // 8 live results, then a ninth run is refused until one is released
    let mut runs = Vec::new();
    r.cap.begin_turn();
    for _ in 0..8 {
        let c = r.i("command", &[Value::I32(0)]);
        runs.push(r.i("run", &[Value::I32(c), Value::I32(0)]));
    }
    let c = r.i("command", &[Value::I32(0)]);
    assert_eq!(st(&r.c("run", &[Value::I32(c), Value::I32(0)])), 17, "ninth run in one turn");
    r.cap.begin_turn();
    let c = r.i("command", &[Value::I32(0)]);
    assert_eq!(st(&r.c("run", &[Value::I32(c), Value::I32(0)])), 17, "no room for another result");
    for h in runs {
        r.c("release", &[Value::I32(h)]).unwrap();
    }
    // the run-wide limit is 256 starts
    let mut ok = 8;
    let mut refused = None;
    for i in 0..300 {
        r.cap.begin_turn();
        let c = r.i("command", &[Value::I32(0)]);
        match r.c("run", &[Value::I32(c), Value::I32(0)]) {
            Ok(Some(Value::I32(h))) => {
                ok += 1;
                r.c("release", &[Value::I32(h)]).unwrap();
            }
            other => {
                refused = Some((i, st(&other)));
                break;
            }
        }
    }
    assert_eq!(ok, 256, "refused at {refused:?}");
    assert_eq!(refused.map(|x| x.1), Some(17));
}

#[test]
fn a_run_costs_fuel_and_refusals_do_too() {
    let mut r = rig(&["/bin/true"]);
    assert_eq!(r.cap.take_fuel_cost(), 0);
    let _ = r.go(0, &["a", "b"], b"", 0).unwrap();
    assert!(r.cap.take_fuel_cost() >= 100_000, "a child costs real fuel");
    // refused calls are charged as well
    for _ in 0..10 {
        let _ = r.c("command", &[Value::I32(99)]);
    }
    assert_eq!(r.cap.take_fuel_cost(), 2000);
}

#[test]
fn a_replaced_executable_is_refused_not_run() {
    let d = tmp("replaced");
    let exe = d.join("tool");
    std::fs::copy("/bin/true", &exe).unwrap();
    let mut r = rig(&[exe.to_str().unwrap()]);
    assert_eq!(r.go(0, &[], b"", 0).unwrap().code, 0);
    // another file at the same name (what a program with write access to the directory could do)
    let other = d.join("other");
    std::fs::copy("/bin/false", &other).unwrap();
    std::fs::rename(&other, &exe).unwrap();
    assert_eq!(r.go(0, &[], b"", 0).err(), Some(19));
    // gone
    std::fs::remove_file(&exe).unwrap();
    assert_eq!(r.go(0, &[], b"", 0).err(), Some(19));
    // the command was consumed, nothing leaks: the next command works as far as handles go
    let _ = r.i("command", &[Value::I32(0)]);
}

#[test]
fn a_symlink_swapped_after_the_grant_changes_nothing() {
    let d = tmp("symlink");
    let link = d.join("tool");
    std::os::unix::fs::symlink("/bin/true", &link).unwrap();
    let mut r = rig(&[link.to_str().unwrap()]);
    assert_eq!(r.go(0, &[], b"", 0).unwrap().code, 0);
    // re-point the link at /bin/false and then at a file of the attacker's choosing
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink("/bin/false", &link).unwrap();
    assert_eq!(r.go(0, &[], b"", 0).unwrap().code, 0, "the file resolved at start still runs, not the new target");
    let evil = d.join("evil");
    std::fs::write(&evil, "#!/bin/sh\necho pwned > /nonexistent_dir/x\nexit 42\n").unwrap();
    std::fs::set_permissions(&evil, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&evil, &link).unwrap();
    assert_eq!(r.go(0, &[], b"", 0).unwrap().code, 0, "never the attacker's file");
}

#[test]
fn a_file_that_stops_being_executable_or_cannot_start_is_a_status() {
    let d = tmp("modes");
    let exe = d.join("tool");
    std::fs::copy("/bin/true", &exe).unwrap();
    let mut r = rig(&[exe.to_str().unwrap()]);
    std::fs::set_permissions(&exe, std::os::unix::fs::PermissionsExt::from_mode(0o644)).unwrap();
    assert_eq!(r.go(0, &[], b"", 0).err(), Some(19));
    // a file that is executable but not a program (no shebang, not ELF): the OS refuses it
    let junk = d.join("junk");
    std::fs::write(&junk, "not a program").unwrap();
    std::fs::set_permissions(&junk, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let mut r = rig(&[junk.to_str().unwrap()]);
    assert_eq!(r.go(0, &[], b"", 0).err(), Some(18));
}

#[test]
fn the_child_inherits_no_descriptors() {
    // the host holds sockets, files and pipes; the child may only see 0, 1, 2 and what `ls` opens itself
    let _keep: Vec<std::fs::File> = (0..5).map(|_| std::fs::File::open("/dev/null").unwrap()).collect();
    let _sock = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut r = rig(&["/bin/ls"]);
    let o = r.go(0, &["/proc/self/fd"], b"", 0).unwrap();
    let fds: Vec<i32> = text(&o.out).split_whitespace().map(|x| x.parse().unwrap()).collect();
    assert!(fds.iter().all(|f| *f <= 3), "the child can see descriptors {fds:?}");
}

#[test]
fn the_child_has_its_own_process_group_and_the_host_is_not_signalled() {
    let mut r = rig(&["/bin/sh"]);
    // `kill 0` signals the child's own process group: it must not be the host's
    let o = r.go(0, &["-c", "kill -TERM 0; sleep 1"], b"", 0).unwrap();
    assert_eq!(o.outcome, 1, "{o:?}");
    // we are still here
}
