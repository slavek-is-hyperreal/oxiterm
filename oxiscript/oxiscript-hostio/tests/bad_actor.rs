//! BAD ACTOR round of stage 8.IO slice 1 (`docs/stages/8.IO/bad-actor-slice1.md`): escape attempts
//! against the `host:fs@1` sandbox that the first test set did not try, races with a helper thread
//! that swaps directories, symlinks and FIFOs under a running program, and the regressions of the
//! findings. Directories live under `TMPDIR` (the scratch disk), one per test, removed at the end.
#![cfg(unix)]
#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::cast_possible_wrap, clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::similar_names)]

use oxiscript_abi::idl::Interface;
use oxiscript_hostio::fs::{parse_grant, FsProvider, CREATE_COST, MAX_OPS_PER_TURN, MAX_WRITE_TOTAL};
use oxiscript_hostio::sandbox::{temp_mode, FsErr, Kind, Root, MAX_DIR_ENTRIES};
use oxiscript_runtime::capability::{Capability, CapabilityProvider, HostError, InstanceCtx, Value};
use rustix::fs::Mode;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

static N: AtomicU32 = AtomicU32::new(0);
const SECRET: &[u8] = b"TOP SECRET";

/// `base/grant` is what the program gets; `base/outside` holds `secret.txt`, which it must never
/// read, change or see listed, and nothing may ever be created next to it.
struct Fx {
    base: PathBuf,
}

impl Fx {
    fn new() -> Fx {
        let base = std::env::temp_dir().join(format!("oxs-io-ba-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(base.join("grant")).unwrap();
        std::fs::create_dir_all(base.join("outside")).unwrap();
        std::fs::write(base.join("outside/secret.txt"), SECRET).unwrap();
        Fx { base }
    }
    fn g(&self) -> PathBuf {
        self.base.join("grant")
    }
    fn out(&self) -> PathBuf {
        self.base.join("outside")
    }
    fn root(&self) -> Arc<Root> {
        Root::open(&self.g(), "g", false, 64 * 1024 * 1024).unwrap()
    }
    fn intact(&self) {
        assert_eq!(std::fs::read(self.out().join("secret.txt")).unwrap(), SECRET, "a file outside the grant changed");
        let names: Vec<_> = std::fs::read_dir(self.out()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names.len(), 1, "something was created outside the grant: {names:?}");
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn mkfifo(p: &Path) {
    rustix::fs::mknodat(rustix::fs::CWD, p, rustix::fs::FileType::Fifo, Mode::RUSR | Mode::WUSR, 0).unwrap();
}

// ---------------------------------------------------------------- finding BA-IO-01: procfs

#[cfg(any(target_os = "linux", target_os = "android"))]
#[test]
fn procfs_cannot_be_granted() {
    // /proc/<pid>/mem and environ are REGULAR files of size 0: before the fix a grant of /proc:ro
    // (to read loadavg, say) let `read("<pid>/mem", addr, n)` dump the memory of `oxi` itself
    for dir in ["/proc", "/proc/self", "/proc/sys", "/proc/self/fd"] {
        if !Path::new(dir).exists() {
            continue;
        }
        let err = Root::open(Path::new(dir), "p", true, 1024).expect_err(dir);
        assert!(err.contains("procfs"), "{dir}: {err}");
        let g = parse_grant(&format!("{dir}:ro")).unwrap();
        assert!(FsProvider::new(&[g], 64).is_err(), "{dir} granted through the provider");
    }
}

#[test]
fn a_symlink_to_proc_inside_the_grant_is_never_followed() {
    let f = Fx::new();
    symlink("/proc/self", f.g().join("me")).unwrap();
    symlink("/proc", f.g().join("proc")).unwrap();
    let r = f.root();
    for p in ["me/mem", "me/environ", "proc/self/environ", "me/fd/0", "me/root/etc/passwd", "me/cwd/x"] {
        assert_eq!(r.read(p, 0, 16), Err(FsErr::Refused), "{p}");
        assert_eq!(r.kind(p), Err(FsErr::Refused), "{p}");
        assert_eq!(r.append(p, b"x"), Err(FsErr::Refused), "{p}");
    }
    assert_eq!(r.list("me", 0), Err(FsErr::Refused));
    assert_eq!(r.kind("me").unwrap(), Kind::Symlink);
}

// ---------------------------------------------------------------- races

/// A helper thread swaps `grant/d` between a real directory and a symlink to `outside` as fast as
/// it can, while every operation goes through `d/...`. Nothing outside may ever be read, listed,
/// written, created or removed.
#[test]
fn racing_a_directory_for_a_symlink_between_components_never_escapes() {
    let f = Fx::new();
    std::fs::create_dir(f.g().join("d_real")).unwrap();
    std::fs::write(f.g().join("d_real/inner.txt"), "inside").unwrap();
    // a name only the outside directory has, and the program never creates
    std::fs::write(f.out().join("only-outside.marker"), "m").unwrap();
    symlink(f.out(), f.g().join("d_link")).unwrap();
    let r = f.root();
    let stop = Arc::new(AtomicBool::new(false));
    let g = f.g();
    let swapper = {
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            let mut swaps = 0u64;
            while !stop.load(Ordering::Relaxed) {
                for which in ["d_real", "d_link"] {
                    if std::fs::rename(g.join(which), g.join("d")).is_ok() {
                        swaps += 1;
                        std::thread::yield_now();
                        let _ = std::fs::rename(g.join("d"), g.join(which));
                    }
                }
            }
            swaps
        })
    };
    // at least 1.5 s, and on a busy machine until the real directory was reached (at most 15 s)
    let (start, mut inside_seen) = (Instant::now(), 0u64);
    while start.elapsed() < Duration::from_millis(1500) || (inside_seen == 0 && start.elapsed() < Duration::from_secs(15)) {
        // the program's own writes below may create `d_real/secret.txt` (one byte): legal; the
        // outside file is the only one that starts with "TOP"
        if let Ok(b) = r.read("d/secret.txt", 0, 64) {
            assert!(!b.starts_with(b"TOP"), "read through a swapped symlink: {:?}", String::from_utf8_lossy(&b));
        }
        if r.read("d/inner.txt", 0, 64).is_ok() {
            inside_seen += 1;
        }
        if let Ok((page, _)) = r.list("d", 0) {
            assert!(!page.contains("only-outside.marker"), "listed the outside directory: {page:?}");
        }
        let m = "d/only-outside.marker";
        assert!(r.size(m).is_err() && r.read(m, 0, 4).is_err(), "reached the outside marker");
        assert!(r.kind(m).is_err() && r.exists(m) != Ok(true), "saw the outside marker");
        let _ = r.append("d/secret.txt", b"X");
        let _ = r.write_file("d/secret.txt", b"X");
        let _ = r.remove("d/secret.txt");
        let _ = r.mkdir("d/made");
        let _ = r.remove("d/made");
    }
    stop.store(true, Ordering::Relaxed);
    let swaps = swapper.join().unwrap();
    assert!(swaps > 100, "the race never ran ({swaps} swaps)");
    assert!(inside_seen > 0, "the real directory was never reached: the test raced nothing");
    std::fs::remove_file(f.out().join("only-outside.marker")).unwrap();
    f.intact();
}

/// The last component flips between a regular file, a symlink to the secret and a FIFO (each
/// prepared aside and renamed over the name, so every state is atomic). A read never returns the
/// secret, an append never lands in it, nothing blocks on the FIFO.
#[test]
fn racing_the_last_component_never_reads_writes_or_blocks() {
    let f = Fx::new();
    let r = f.root();
    let stop = Arc::new(AtomicBool::new(false));
    let (g, out) = (f.g(), f.out());
    let swapper = {
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            let mut n = 0u64;
            while !stop.load(Ordering::Relaxed) {
                let _ = std::fs::remove_file(g.join("tl"));
                let _ = symlink(out.join("secret.txt"), g.join("tl"));
                let _ = std::fs::rename(g.join("tl"), g.join("f"));
                let _ = std::fs::remove_file(g.join("tp"));
                mkfifo(&g.join("tp"));
                let _ = std::fs::rename(g.join("tp"), g.join("f"));
                let _ = std::fs::write(g.join("tf"), "inside");
                let _ = std::fs::rename(g.join("tf"), g.join("f"));
                n += 1;
            }
            n
        })
    };
    let (start, mut ok_reads) = (Instant::now(), 0u64);
    while start.elapsed() < Duration::from_millis(1500) || (ok_reads == 0 && start.elapsed() < Duration::from_secs(15)) {
        match r.read("f", 0, 64) {
            Ok(b) => {
                assert!(!b.starts_with(b"TOP"), "read the secret: {:?}", String::from_utf8_lossy(&b));
                ok_reads += 1;
            }
            Err(e) => assert!(matches!(e, FsErr::Refused | FsErr::NotFound), "{e:?}"),
        }
        let _ = r.append("f", b"A");
        let _ = r.read_str("f", 0, 64);
    }
    stop.store(true, Ordering::Relaxed);
    let n = swapper.join().unwrap();
    assert!(n > 50, "the race never ran ({n} rounds)");
    assert!(ok_reads > 0, "the regular file was never read: the test raced nothing");
    f.intact();
}

// ---------------------------------------------------------------- finding BA-IO-02: temp file mode

#[test]
fn the_temporary_file_is_never_wider_than_the_file_it_replaces() {
    assert_eq!(temp_mode(Some(Mode::from_raw_mode(0o600))), Mode::from_raw_mode(0o600));
    assert_eq!(temp_mode(Some(Mode::from_raw_mode(0o400))), Mode::from_raw_mode(0o400));
    // never wider than the default either (no execute, no group/other write)
    assert_eq!(temp_mode(Some(Mode::from_raw_mode(0o777))), Mode::from_raw_mode(0o644));
    assert_eq!(temp_mode(None), Mode::from_raw_mode(0o644));

    // and on disk: a watcher thread never sees a `.oxs-tmp-*` file that others may read while a
    // private file is being replaced
    let f = Fx::new();
    let r = f.root();
    std::fs::write(f.g().join("private.txt"), "old").unwrap();
    std::fs::set_permissions(f.g().join("private.txt"), std::fs::Permissions::from_mode(0o600)).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let g = f.g();
    let watcher = {
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            let (mut seen, mut wide) = (0u32, Vec::new());
            while !stop.load(Ordering::Relaxed) {
                for e in std::fs::read_dir(&g).unwrap().flatten() {
                    if e.file_name().to_string_lossy().starts_with(".oxs-tmp-") {
                        if let Ok(m) = e.metadata() {
                            seen += 1;
                            if m.permissions().mode() & 0o077 != 0 {
                                wide.push(m.permissions().mode() & 0o777);
                            }
                        }
                    }
                }
            }
            (seen, wide)
        })
    };
    let big = vec![b'n'; 64 * 1024];
    for _ in 0..400 {
        r.write_file("private.txt", &big).unwrap();
    }
    stop.store(true, Ordering::Relaxed);
    let (seen, wide) = watcher.join().unwrap();
    assert!(wide.is_empty(), "a temporary file was readable by others ({seen} seen): modes {wide:?}");
    assert_eq!(std::fs::metadata(f.g().join("private.txt")).unwrap().permissions().mode() & 0o777, 0o600);
    let left: Vec<_> = std::fs::read_dir(f.g()).unwrap().flatten().map(|e| e.file_name()).filter(|n| n.to_string_lossy().starts_with(".oxs-tmp-")).collect();
    assert!(left.is_empty(), "temporary files left behind: {left:?}");
}

// ---------------------------------------------------------------- finding BA-IO-03: hard links

#[test]
fn append_never_writes_through_a_hard_link() {
    let f = Fx::new();
    let r = f.root();
    // someone linked the outside file into the grant: append used to grow the outside file
    std::fs::hard_link(f.out().join("secret.txt"), f.g().join("hl")).unwrap();
    assert_eq!(r.append("hl", b" LEAKED"), Err(FsErr::Refused));
    f.intact();
    // write_file still replaces the name (and so breaks the link) and reading stays documented
    assert_eq!(r.read("hl", 0, 64).unwrap(), SECRET, "a hard link is the same file for read (documented)");
    r.write_file("hl", b"mine").unwrap();
    r.append("hl", b"+").unwrap();
    assert_eq!(r.read("hl", 0, 64).unwrap(), b"mine+");
    f.intact();
}

// ---------------------------------------------------------------- path syntax odds and ends

#[test]
fn lookalike_and_odd_names_are_plain_names_inside_the_grant() {
    let f = Fx::new();
    let r = f.root();
    // fullwidth dots, a zero-width space, division slash, fraction slash, set minus, dots with
    // spaces: all ordinary names, created INSIDE the grant
    let names = ["\u{ff0e}\u{ff0e}", "..\u{200b}", "\u{2215}etc", "\u{2044}x", "\u{2216}y", "...", " ..", ".. ", "-", "~", "$HOME", "%2e%2e", "a:b", "*", "\u{202e}txt.exe"];
    for n in names {
        r.write_file(n, b"x").unwrap_or_else(|e| panic!("{n:?}: {e:?}"));
        assert!(f.g().join(n).is_file(), "{n:?} did not land in the grant");
    }
    for bad in ["./a", "a/.", "a/./b", "a//b", "a/", "/a", "//a", "..", "../outside/secret.txt", "a/../..", "a\\..\\b", "a\0b", "\0"] {
        assert_eq!(r.read(bad, 0, 1), Err(FsErr::BadPath), "{bad:?}");
        assert_eq!(r.write_file(bad, b"x"), Err(FsErr::BadPath), "{bad:?}");
        assert_eq!(r.mkdir(bad), Err(FsErr::BadPath), "{bad:?}");
        assert_eq!(r.remove(bad), Err(FsErr::BadPath), "{bad:?}");
    }
    // the root itself is only for kind / exists / list
    for op in [r.remove(""), r.mkdir(""), r.write_file("", b"x").map(|_| ()), r.append("", b"x").map(|_| ())] {
        assert_eq!(op, Err(FsErr::BadPath));
    }
    f.intact();
}

#[test]
fn a_fifo_or_file_in_the_middle_of_a_path_is_refused_at_once() {
    let f = Fx::new();
    let r = f.root();
    mkfifo(&f.g().join("pipe"));
    std::fs::write(f.g().join("file"), "x").unwrap();
    let t = Instant::now();
    for mid in ["pipe", "file"] {
        let p = format!("{mid}/x");
        assert_eq!(r.read(&p, 0, 1), Err(FsErr::Refused), "{p}");
        assert_eq!(r.write_file(&p, b"x"), Err(FsErr::Refused), "{p}");
        assert_eq!(r.mkdir(&p), Err(FsErr::Refused), "{p}");
        assert_eq!(r.list(mid, 0), Err(FsErr::Refused), "{p}");
    }
    assert!(t.elapsed() < Duration::from_secs(5), "a FIFO on the path blocked");
}

#[test]
fn offsets_lengths_and_removal_edge_cases() {
    let f = Fx::new();
    let r = f.root();
    r.write_file("x", b"hello").unwrap();
    for off in [5, 6, 1 << 40, i64::MAX as u64, u64::MAX] {
        match r.read("x", off, 10) {
            Ok(b) => assert!(b.is_empty(), "offset {off}: {b:?}"),
            Err(e) => assert_eq!(e, FsErr::Io, "offset {off}"),
        }
    }
    assert_eq!(r.read("x", 0, 0).unwrap(), b"");
    r.mkdir("d").unwrap();
    r.write_file("d/in", b"1").unwrap();
    assert_eq!(r.remove("d"), Err(FsErr::NotEmpty));
    assert_eq!(r.write_file("d", b"x"), Err(FsErr::Refused), "rename over a directory");
    assert_eq!(r.mkdir("d"), Err(FsErr::Exists));
    assert_eq!(r.mkdir("x"), Err(FsErr::Exists));
    r.remove("d/in").unwrap();
    r.remove("d").unwrap();
    // removing a symlink to an outside directory removes the link only
    symlink(f.out(), f.g().join("lo")).unwrap();
    r.remove("lo").unwrap();
    f.intact();
}

// ---------------------------------------------------------------- the capability object

struct Rig {
    base: PathBuf,
    cap: Box<dyn Capability>,
    itf: Interface,
    dir: i32,
    prov: FsProvider,
}

impl Rig {
    fn new(specs: &[String], base: PathBuf) -> Rig {
        let grants: Vec<_> = specs.iter().map(|s| parse_grant(s).unwrap()).collect();
        let prov = FsProvider::new(&grants, 64).unwrap();
        let itf = prov.interface().clone();
        let mut cap = prov.instantiate(&InstanceCtx { namespace: "t".into(), seed: 0x0bad_ac70 });
        let dir = match call(&mut cap, &itf, "root", &[Value::I32(0)]) {
            Ok(Some(Value::I32(h))) => h,
            other => panic!("{other:?}"),
        };
        Rig { base, cap, itf, dir, prov }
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

fn scratch(tag: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("oxs-io-ba-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&base).unwrap();
    base
}

// finding BA-IO-04
#[test]
fn a_listing_over_the_entry_limit_is_still_charged_for_the_scan() {
    let base = scratch("big");
    std::fs::create_dir_all(base.join("g/huge")).unwrap();
    for i in 0..=MAX_DIR_ENTRIES {
        std::fs::File::create(base.join(format!("g/huge/{i}"))).unwrap();
    }
    let mut r = Rig::new(&[format!("{}", base.join("g").display())], base);
    r.cap.begin_turn();
    let _ = r.cap.take_fuel_cost();
    assert_eq!(r.c("list", &[s("huge"), Value::I32(0)]), Err(HostError::Status(22)));
    let fuel = r.cap.take_fuel_cost();
    // before the fix a refused listing cost 400 fuel for 100001 directory entries read
    assert!(fuel >= MAX_DIR_ENTRIES as u64, "a failed scan of {MAX_DIR_ENTRIES} entries cost only {fuel} fuel");
}

// finding BA-IO-05
#[test]
fn empty_files_and_directories_cannot_exhaust_the_inodes() {
    let base = scratch("inodes");
    std::fs::create_dir_all(base.join("g")).unwrap();
    let mut r = Rig::new(&[format!("{}", base.join("g").display())], base);
    let limit = MAX_WRITE_TOTAL / CREATE_COST;
    let mut made = 0u64;
    let mut stopped = false;
    'outer: for _turn in 0..(limit / u64::from(MAX_OPS_PER_TURN) + 2) {
        r.cap.begin_turn();
        for _ in 0..MAX_OPS_PER_TURN {
            let op = if made.is_multiple_of(2) { r.c("write_file", &[s(&format!("e{made}")), Value::Bytes(Vec::new())]) } else { r.c("mkdir", &[s(&format!("d{made}"))]) };
            match op {
                Ok(_) => made += 1,
                Err(HostError::Status(22)) => {
                    stopped = true;
                    break 'outer;
                }
                Err(e) => panic!("{e:?}"),
            }
        }
    }
    // before the fix an empty `write_file` and every `mkdir` were free: unlimited inodes per run
    assert!(stopped, "{made} empty entries and the quota never stopped the program");
    assert!(made <= limit, "made {made} entries");
    // replacing a file, appending to one and "make sure the directory exists" make no new entry
    // and never pay for one: more of each than the quota has entries
    let b2 = scratch("append");
    let mut r2 = Rig::new(&[format!("{}", b2.display())], b2.clone());
    r2.c("mkdir", &[s("d")]).unwrap();
    for i in 0..=limit {
        if i.is_multiple_of(u64::from(MAX_OPS_PER_TURN / 4)) {
            r2.cap.begin_turn();
        }
        r2.c("write_file", &[s("state"), Value::Bytes(b"s".to_vec())]).unwrap_or_else(|e| panic!("save {i}: {e:?}"));
        r2.c("append", &[s("log"), Value::Bytes(b"x".to_vec())]).unwrap_or_else(|e| panic!("append {i}: {e:?}"));
        assert_eq!(r2.c("mkdir", &[s("d")]), Err(HostError::Status(20)), "mkdir {i}");
    }
}

// finding BA-IO-06
#[test]
fn a_read_only_grant_inside_a_read_write_grant_is_reported() {
    let base = scratch("nest");
    std::fs::create_dir_all(base.join("top/sub")).unwrap();
    let top = base.join("top");
    let r = Rig::new(&[format!("all={}", top.display()), format!("ro={}:ro", top.join("sub").display())], base.clone());
    let w = r.prov.warnings();
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(w[0].contains("`ro`") && w[0].contains("`all`"), "{w:?}");
    // the same directory twice, once read-only
    let twice = Rig::new(&[format!("a={}:ro", top.display()), format!("b={}", top.display())], scratch("unused"));
    assert_eq!(twice.prov.warnings().len(), 1);
    // a read-write grant inside a read-only one is the intended shape and is not reported
    let fine = Rig::new(&[format!("a={}:ro", top.display()), format!("b={}", top.join("sub").display())], scratch("unused"));
    assert!(fine.prov.warnings().is_empty(), "{:?}", fine.prov.warnings());
}

// finding BA-IO-07
#[test]
fn the_default_name_is_what_the_operator_typed_not_where_a_symlink_leads() {
    let base = scratch("name");
    std::fs::create_dir_all(base.join("private-project-x")).unwrap();
    symlink(base.join("private-project-x"), base.join("data")).unwrap();
    let mut r = Rig::new(&[format!("{}", base.join("data").display())], base);
    assert_eq!(call(&mut r.cap, &r.itf, "root_name", &[Value::I32(0)]).unwrap(), Some(Value::Str("data".into())));
    let _ = r.c("kind", &[s("")]);
}

#[test]
fn no_error_or_answer_carries_a_host_path() {
    let base = scratch("leak");
    std::fs::create_dir_all(base.join("g")).unwrap();
    let host = base.display().to_string();
    let mut r = Rig::new(&[format!("{}", base.join("g").display())], base);
    r.cap.begin_turn();
    let mut answers = Vec::new();
    for (f, args) in [
        ("read", vec![s("../x"), Value::I64(0), Value::I32(4)]),
        ("read", vec![s("nope"), Value::I64(-1), Value::I32(4)]),
        ("read_str", vec![s("nope"), Value::I64(0), Value::I32(1)]),
        ("write_file", vec![s("/etc/passwd"), Value::Bytes(vec![])]),
        ("list", vec![s(""), Value::I32(-5)]),
        ("list", vec![s(""), Value::I32(0)]),
        ("kind", vec![s("")]),
        ("size", vec![s("")]),
    ] {
        answers.push(format!("{:?}", r.c(f, &args)));
    }
    answers.push(format!("{:?}", call(&mut r.cap, &r.itf, "root_name", &[Value::I32(0)])));
    answers.push(format!("{:?}", call(&mut r.cap, &r.itf, "root_name", &[Value::I32(i32::MIN)])));
    answers.push(format!("{:?}", call(&mut r.cap, &r.itf, "root", &[Value::I32(-1)])));
    // wrong argument types trap with a fixed message
    answers.push(format!("{:?}", call(&mut r.cap, &r.itf, "kind", &[Value::I32(r.dir), Value::I32(3)])));
    for a in &answers {
        assert!(!a.contains(&host) && !a.contains("/tmp"), "a host path reached the program: {a}");
    }
}

#[test]
fn error_paths_of_the_capability_do_not_leak_descriptors() {
    let base = scratch("fds");
    std::fs::create_dir_all(base.join("g")).unwrap();
    std::fs::write(base.join("g/x"), "1").unwrap();
    mkfifo(&base.join("g/p"));
    symlink("/etc", base.join("g/l")).unwrap();
    let mut r = Rig::new(&[format!("{}", base.join("g").display())], base);
    let count = || std::fs::read_dir("/proc/self/fd").map_or(0, Iterator::count);
    let before = count();
    for _ in 0..400 {
        r.cap.begin_turn();
        let _ = call(&mut r.cap, &r.itf, "kind", &[Value::I32(12345), s("x")]);
        let _ = r.c("read", &[s("x"), Value::I64(-1), Value::I32(1)]);
        let _ = r.c("read", &[s("x"), Value::I64(0), Value::I32(1 << 20)]);
        let _ = r.c("read", &[s("p"), Value::I64(0), Value::I32(1)]);
        let _ = r.c("read", &[s("l/passwd"), Value::I64(0), Value::I32(1)]);
        let _ = r.c("read_str", &[s("x"), Value::I64(0), Value::I32(1)]);
        let _ = r.c("append", &[s("p"), Value::Bytes(b"x".to_vec())]);
        let _ = r.c("write_file", &[s("l/x"), Value::Bytes(b"x".to_vec())]);
        let _ = r.c("list", &[s("x"), Value::I32(0)]);
        let _ = r.c("list", &[s(""), Value::I32(-1)]);
        let _ = r.c("mkdir", &[s("x")]);
        let _ = r.c("remove", &[s("nope/x")]);
        let _ = r.c("size", &[s("p")]);
    }
    // other tests run in parallel and open descriptors too: only a real leak (400 x ...) shows
    assert!(count() < before + 150, "descriptors {before} -> {}", count());
}
