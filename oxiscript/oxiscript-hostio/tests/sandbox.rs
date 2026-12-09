//! Escape attempts and normal use of the `host:fs@1` sandbox (stage 8.IO). Directories live under
//! `TMPDIR` (the test runner sets it to a scratch disk), one per test, removed at the end.
#![cfg(unix)]
#![allow(clippy::doc_markdown, clippy::many_single_char_names, clippy::similar_names, clippy::too_many_lines, clippy::cast_possible_wrap, clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::single_char_pattern, clippy::unnecessary_to_owned, clippy::redundant_closure_for_method_calls, clippy::map_unwrap_or)]

use oxiscript_hostio::sandbox::{split_path, FsErr, Kind, Root, MAX_COMPONENT, MAX_DEPTH, MAX_PATH};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

static N: AtomicU32 = AtomicU32::new(0);

/// `base/grant` is what the program gets; `base/outside` holds a file it must never touch.
struct Fixture {
    base: PathBuf,
}

impl Fixture {
    fn new() -> Fixture {
        let base = std::env::temp_dir().join(format!("oxs-io-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(base.join("grant")).unwrap();
        std::fs::create_dir_all(base.join("outside")).unwrap();
        std::fs::write(base.join("outside/secret.txt"), "TOP SECRET").unwrap();
        Fixture { base }
    }
    fn grant(&self) -> PathBuf {
        self.base.join("grant")
    }
    fn outside(&self) -> PathBuf {
        self.base.join("outside")
    }
    fn root(&self, read_only: bool) -> std::sync::Arc<Root> {
        Root::open(&self.grant(), "g", read_only, 64 * 1024 * 1024).unwrap()
    }
    fn secret_intact(&self) {
        assert_eq!(std::fs::read_to_string(self.outside().join("secret.txt")).unwrap(), "TOP SECRET", "a file outside the grant changed");
        let names: Vec<_> = std::fs::read_dir(self.outside()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names.len(), 1, "something was created outside the grant: {names:?}");
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

#[test]
fn round_trip_of_every_operation() {
    let f = Fixture::new();
    let r = f.root(false);
    r.write_file("a.txt", b"hello").unwrap();
    assert_eq!(r.read("a.txt", 0, 100).unwrap(), b"hello");
    assert_eq!(r.read("a.txt", 1, 3).unwrap(), b"ell");
    assert_eq!(r.read("a.txt", 5, 10).unwrap(), b"", "at the end");
    assert_eq!(r.read("a.txt", 99, 10).unwrap(), b"", "past the end");
    r.append("a.txt", b" world").unwrap();
    assert_eq!(r.read("a.txt", 0, 100).unwrap(), b"hello world");
    r.append("new.log", b"x").unwrap();
    assert_eq!(r.size("new.log").unwrap(), 1);
    r.write_file("a.txt", b"replaced").unwrap();
    assert_eq!(r.read("a.txt", 0, 100).unwrap(), b"replaced");
    r.mkdir("sub").unwrap();
    assert_eq!(r.mkdir("sub"), Err(FsErr::Exists));
    r.write_file("sub/b.bin", &[0, 1, 2]).unwrap();
    assert_eq!(r.kind("sub").unwrap(), Kind::Dir);
    assert_eq!(r.kind("sub/b.bin").unwrap(), Kind::File);
    assert_eq!(r.kind("").unwrap(), Kind::Dir);
    assert!(r.exists("sub/b.bin").unwrap());
    assert!(!r.exists("sub/none").unwrap());
    assert!(!r.exists("nodir/none").unwrap(), "a missing directory on the path is just 'not there'");
    let (page, scanned) = r.list("", 0).unwrap();
    assert_eq!(page, "f8 a.txt\0f1 new.log\0d0 sub");
    assert_eq!(scanned, 3);
    assert_eq!(r.list("sub", 0).unwrap().0, "f3 b.bin");
    assert_eq!(r.list("", 1).unwrap().0, "f1 new.log\0d0 sub");
    assert_eq!(r.list("", 3).unwrap().0, "");
    assert_eq!(r.remove("sub"), Err(FsErr::NotEmpty));
    r.remove("sub/b.bin").unwrap();
    r.remove("sub").unwrap();
    r.remove("a.txt").unwrap();
    assert_eq!(r.remove("a.txt"), Err(FsErr::NotFound));
    assert_eq!(r.read("a.txt", 0, 1), Err(FsErr::NotFound));
    // no temporary files are left behind by write_file
    let left: Vec<_> = std::fs::read_dir(f.grant()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left.len(), 1, "unexpected files left: {left:?}");
    f.secret_intact();
}

#[test]
fn binary_bytes_and_utf8_text() {
    let f = Fixture::new();
    let r = f.root(false);
    let all: Vec<u8> = (0..=255u8).collect();
    r.write_file("all.bin", &all).unwrap();
    assert_eq!(r.read("all.bin", 0, 1000).unwrap(), all);
    let text = "zażółć gęślą jaźń \u{1F600} end";
    r.write_file("t.txt", text.as_bytes()).unwrap();
    assert_eq!(r.read_str("t.txt", 0, 1000).unwrap(), text);
    // a chunk that ends inside a character is cut back to the boundary; reading on from there works
    let mut got = String::new();
    let mut off = 0u64;
    loop {
        let part = r.read_str("t.txt", off, 5).unwrap();
        if part.is_empty() {
            break;
        }
        off += part.len() as u64;
        got.push_str(&part);
    }
    assert_eq!(got, text);
    // an offset inside a character, and a file that is not UTF-8
    assert_eq!(r.read_str("t.txt", 3, 10), Err(FsErr::NotUtf8));
    assert_eq!(r.read_str("all.bin", 0, 300), Err(FsErr::NotUtf8));
    assert_eq!(r.read_str("t.txt", 0, 3), Err(FsErr::BadArg));
}

#[test]
fn bad_paths_are_refused_before_any_system_call() {
    let long = "a".repeat(MAX_COMPONENT + 1);
    let deep = vec!["d"; MAX_DEPTH + 1].join("/");
    let huge = "a/".repeat(MAX_PATH);
    for p in ["/etc/passwd", "/", "..", "../x", "a/../b", "a/..", ".", "./a", "a/./b", "a//b", "a/", "a\0b", "a\\b", "", long.as_str(), deep.as_str(), huge.as_str()] {
        assert_eq!(split_path(p, false), Err(FsErr::BadPath), "path {p:?}");
    }
    assert_eq!(split_path("", true), Ok(vec![]));
    assert_eq!(split_path("/etc", true), Err(FsErr::BadPath));
    assert!(split_path(&"d/".repeat(MAX_DEPTH - 1).trim_end_matches('/').to_string(), false).is_ok());
    assert!(split_path(&"a".repeat(MAX_COMPONENT), false).is_ok());
    let f = Fixture::new();
    let r = f.root(false);
    for p in ["/etc/passwd", "../outside/secret.txt", "a/../../outside/secret.txt"] {
        assert_eq!(r.read(p, 0, 10), Err(FsErr::BadPath));
        assert_eq!(r.write_file(p, b"x"), Err(FsErr::BadPath));
        assert_eq!(r.append(p, b"x"), Err(FsErr::BadPath));
        assert_eq!(r.mkdir(p), Err(FsErr::BadPath));
        assert_eq!(r.remove(p), Err(FsErr::BadPath));
        assert_eq!(r.kind(p), Err(FsErr::BadPath));
        assert_eq!(r.list(p, 0), Err(FsErr::BadPath));
    }
    assert_eq!(r.remove(""), Err(FsErr::BadPath), "the granted directory itself is never removed");
    assert_eq!(r.write_file("", b"x"), Err(FsErr::BadPath));
    f.secret_intact();
}

#[test]
fn a_very_long_name_that_passes_the_syntax_check_fails_cleanly() {
    let f = Fixture::new();
    let r = f.root(false);
    // 255 bytes is a legal name on most file systems; 255 + the tmp prefix does not matter
    let name = "n".repeat(MAX_COMPONENT);
    r.write_file(&name, b"ok").unwrap();
    assert_eq!(r.read(&name, 0, 10).unwrap(), b"ok");
}

#[test]
fn symlinks_inside_the_grant_never_lead_outside() {
    let f = Fixture::new();
    let r = f.root(false);
    symlink(f.outside().join("secret.txt"), f.grant().join("file_link")).unwrap();
    symlink(f.outside(), f.grant().join("dir_link")).unwrap();
    symlink("../outside/secret.txt", f.grant().join("rel_link")).unwrap();
    symlink("nowhere", f.grant().join("dangling")).unwrap();
    // reads
    for p in ["file_link", "rel_link", "dir_link/secret.txt", "dangling"] {
        assert!(matches!(r.read(p, 0, 100), Err(FsErr::Refused | FsErr::NotFound)), "read {p}");
        assert_ne!(r.read(p, 0, 100), Ok(b"TOP SECRET".to_vec()));
    }
    assert_eq!(r.read("file_link", 0, 100), Err(FsErr::Refused));
    assert_eq!(r.read("dir_link/secret.txt", 0, 100), Err(FsErr::Refused));
    // directory listing, stat of something beyond a symlinked directory, creating below one
    assert_eq!(r.list("dir_link", 0), Err(FsErr::Refused));
    assert_eq!(r.kind("dir_link/secret.txt"), Err(FsErr::Refused));
    assert_eq!(r.exists("dir_link/secret.txt"), Err(FsErr::Refused));
    assert_eq!(r.mkdir("dir_link/new"), Err(FsErr::Refused));
    assert_eq!(r.write_file("dir_link/new.txt", b"x"), Err(FsErr::Refused));
    assert_eq!(r.append("dir_link/new.txt", b"x"), Err(FsErr::Refused));
    assert_eq!(r.remove("dir_link/secret.txt"), Err(FsErr::Refused));
    // the link itself is reported, not followed
    assert_eq!(r.kind("file_link").unwrap(), Kind::Symlink);
    assert_eq!(r.kind("dir_link").unwrap(), Kind::Symlink);
    assert_eq!(r.size("file_link"), Err(FsErr::Refused));
    // appending through a link, also a dangling one (which would create the target outside)
    assert_eq!(r.append("file_link", b"X"), Err(FsErr::Refused));
    assert_eq!(r.append("dangling", b"X"), Err(FsErr::Refused));
    // the listing shows links as links
    let (page, _) = r.list("", 0).unwrap();
    assert!(page.contains("l0 dir_link") && page.contains("l0 file_link"), "{page:?}");
    f.secret_intact();
    // writing to the name of a link replaces the LINK (a rename), the file it pointed at stays
    r.write_file("file_link", b"mine").unwrap();
    assert_eq!(r.kind("file_link").unwrap(), Kind::File);
    f.secret_intact();
    // removing a link removes the link only
    r.remove("rel_link").unwrap();
    r.remove("dir_link").unwrap();
    f.secret_intact();
    assert!(f.outside().is_dir());
}

#[test]
fn a_symlink_swapped_in_between_calls_is_refused_at_the_moment_of_use() {
    let f = Fixture::new();
    let r = f.root(false);
    r.mkdir("d").unwrap();
    r.write_file("d/f.txt", b"inside").unwrap();
    assert_eq!(r.read("d/f.txt", 0, 100).unwrap(), b"inside");
    // another process replaces the directory with a link to the outside
    std::fs::remove_file(f.grant().join("d/f.txt")).unwrap();
    std::fs::remove_dir(f.grant().join("d")).unwrap();
    symlink(f.outside(), f.grant().join("d")).unwrap();
    std::fs::write(f.outside().join("f.txt"), "outside copy").unwrap();
    assert_eq!(r.read("d/f.txt", 0, 100), Err(FsErr::Refused));
    assert_eq!(r.write_file("d/f.txt", b"x"), Err(FsErr::Refused));
    assert_eq!(r.remove("d/f.txt"), Err(FsErr::Refused));
    assert_eq!(std::fs::read_to_string(f.outside().join("f.txt")).unwrap(), "outside copy");
    // and a file swapped for a link to the secret
    std::fs::remove_file(f.grant().join("d")).unwrap();
    std::fs::write(f.grant().join("g.txt"), "g").unwrap();
    assert_eq!(r.read("g.txt", 0, 10).unwrap(), b"g");
    std::fs::remove_file(f.grant().join("g.txt")).unwrap();
    symlink(f.outside().join("secret.txt"), f.grant().join("g.txt")).unwrap();
    assert_eq!(r.read("g.txt", 0, 10), Err(FsErr::Refused));
    assert_eq!(std::fs::read_to_string(f.outside().join("secret.txt")).unwrap(), "TOP SECRET");
}

#[test]
fn a_hard_link_is_not_written_through_by_write_file() {
    let f = Fixture::new();
    let r = f.root(false);
    // the operator (or someone else) linked a file from outside into the grant: writing REPLACES
    // the name in the grant (rename), the shared inode and the outside name are untouched
    std::fs::hard_link(f.outside().join("secret.txt"), f.grant().join("hl")).unwrap();
    r.write_file("hl", b"new").unwrap();
    assert_eq!(std::fs::read_to_string(f.outside().join("secret.txt")).unwrap(), "TOP SECRET");
    assert_eq!(r.read("hl", 0, 10).unwrap(), b"new");
}

#[test]
fn read_only_grant_changes_nothing() {
    let f = Fixture::new();
    std::fs::write(f.grant().join("keep.txt"), "keep").unwrap();
    std::fs::create_dir(f.grant().join("dir")).unwrap();
    let r = f.root(true);
    assert_eq!(r.read("keep.txt", 0, 10).unwrap(), b"keep");
    assert_eq!(r.list("", 0).unwrap().0, "d0 dir\0f4 keep.txt");
    assert_eq!(r.write_file("keep.txt", b"x"), Err(FsErr::Denied));
    assert_eq!(r.write_file("new.txt", b"x"), Err(FsErr::Denied));
    assert_eq!(r.append("keep.txt", b"x"), Err(FsErr::Denied));
    assert_eq!(r.mkdir("m"), Err(FsErr::Denied));
    assert_eq!(r.remove("keep.txt"), Err(FsErr::Denied));
    assert_eq!(r.remove("dir"), Err(FsErr::Denied));
    assert_eq!(std::fs::read_to_string(f.grant().join("keep.txt")).unwrap(), "keep");
    let names: Vec<_> = std::fs::read_dir(f.grant()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names.len(), 2, "{names:?}");
}

#[test]
fn fifos_and_device_links_are_refused_without_blocking() {
    let f = Fixture::new();
    let r = f.root(false);
    let fifo = f.grant().join("pipe");
    rustix::fs::mknodat(rustix::fs::CWD, &fifo, rustix::fs::FileType::Fifo, rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR, 0).unwrap();
    // would block forever if it were opened for I/O
    assert_eq!(r.read("pipe", 0, 10), Err(FsErr::Refused));
    assert_eq!(r.append("pipe", b"x"), Err(FsErr::Refused));
    assert_eq!(r.size("pipe"), Err(FsErr::Refused));
    assert_eq!(r.kind("pipe").unwrap(), Kind::Other);
    assert!(r.list("", 0).unwrap().0.starts_with("o0 pipe"));
    // write_file replaces the name, never opens the pipe
    r.write_file("pipe", b"now a file").unwrap();
    assert_eq!(r.kind("pipe").unwrap(), Kind::File);
    symlink("/dev/null", f.grant().join("null")).unwrap();
    symlink("/dev/zero", f.grant().join("zero")).unwrap();
    assert_eq!(r.read("null", 0, 10), Err(FsErr::Refused));
    assert_eq!(r.read("zero", 0, 10), Err(FsErr::Refused));
    // a directory is not a file
    r.mkdir("d").unwrap();
    assert_eq!(r.read("d", 0, 10), Err(FsErr::Refused));
    assert_eq!(r.write_file("d", b"x"), Err(FsErr::Refused));
    assert_eq!(r.append("d", b"x"), Err(FsErr::Refused));
    assert_eq!(r.list("pipe", 0), Err(FsErr::Refused));
}

#[test]
fn size_limit_applies_to_reads_and_growth() {
    let f = Fixture::new();
    let r = Root::open(&f.grant(), "g", false, 1024).unwrap();
    r.write_file("ok.bin", &[7u8; 1024]).unwrap();
    assert_eq!(r.read("ok.bin", 0, 10).unwrap().len(), 10);
    assert_eq!(r.append("ok.bin", b"x"), Err(FsErr::Limit));
    assert_eq!(r.write_file("big.bin", &[0u8; 1025]), Err(FsErr::Limit));
    std::fs::write(f.grant().join("huge.bin"), vec![0u8; 5000]).unwrap();
    assert_eq!(r.read("huge.bin", 0, 10), Err(FsErr::Limit));
    assert_eq!(r.append("huge.bin", b"x"), Err(FsErr::Limit));
    assert_eq!(r.size("huge.bin").unwrap(), 5000, "stat is not limited");
}

#[test]
fn grants_of_the_filesystem_root_or_a_file_are_refused() {
    let f = Fixture::new();
    assert!(Root::open(Path::new("/"), "r", false, 1 << 20).is_err());
    assert!(Root::open(&f.grant().join("../grant/.."), "r", false, 1 << 20).is_ok(), "a path the operator wrote is canonicalised");
    std::fs::write(f.grant().join("file"), "x").unwrap();
    assert!(Root::open(&f.grant().join("file"), "r", false, 1 << 20).is_err());
    assert!(Root::open(&f.grant().join("missing"), "r", false, 1 << 20).is_err());
    // the operator may grant a directory through a symlink; the grant is the real directory
    symlink(f.grant(), f.base.join("via_link")).unwrap();
    let r = Root::open(&f.base.join("via_link"), "r", false, 1 << 20).unwrap();
    assert_eq!(r.read("file", 0, 10).unwrap(), b"x");
}

#[test]
fn listing_is_sorted_paged_and_skips_names_that_are_not_utf8() {
    let f = Fixture::new();
    let r = f.root(false);
    for n in ["b", "a", "c", "Z"] {
        std::fs::write(f.grant().join(n), n).unwrap();
    }
    let bad = std::ffi::OsStr::from_bytes(b"bad\xff");
    std::fs::write(f.grant().join(bad), "x").unwrap();
    assert_eq!(r.list("", 0).unwrap().0, "f1 Z\0f1 a\0f1 b\0f1 c");
    // many entries: pages are bounded and, followed by offset, cover everything exactly once
    let g = f.grant().join("many");
    std::fs::create_dir(&g).unwrap();
    for i in 0..3000 {
        std::fs::write(g.join(format!("file-with-a-longish-name-{i:05}")), "").unwrap();
    }
    let mut seen = Vec::new();
    let mut off = 0usize;
    loop {
        let (page, _) = r.list("many", off as i32 as usize).unwrap();
        if page.is_empty() {
            break;
        }
        assert!(page.len() <= oxiscript_hostio::sandbox::LIST_PAGE_BYTES + 100, "page of {} bytes", page.len());
        let recs: Vec<&str> = page.split('\0').collect();
        off += recs.len();
        seen.extend(recs.iter().map(|s| s.to_string()));
    }
    assert_eq!(seen.len(), 3000);
    let mut sorted = seen.clone();
    sorted.sort();
    assert_eq!(seen, sorted);
}

#[test]
fn file_descriptors_are_not_leaked() {
    let f = Fixture::new();
    let r = f.root(false);
    let count = || std::fs::read_dir("/proc/self/fd").map(|d| d.count()).unwrap_or(0);
    r.write_file("x", b"1").unwrap();
    let before = count();
    for _ in 0..300 {
        let _ = r.read("x", 0, 1);
        let _ = r.read("nope/x", 0, 1);
        let _ = r.list("", 0);
        let _ = r.append("x", b"y");
        let _ = r.write_file("x", b"z");
        let _ = r.read("../x", 0, 1);
    }
    // other tests run in parallel and open descriptors too: only a real leak (300 x ...) shows
    assert!(count() < before + 100, "descriptors {before} -> {}", count());
}

#[test]
fn replacing_a_file_keeps_its_permission_bits() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let r = f.root(false);
    std::fs::write(f.grant().join("private.txt"), "old").unwrap();
    std::fs::set_permissions(f.grant().join("private.txt"), std::fs::Permissions::from_mode(0o600)).unwrap();
    r.write_file("private.txt", b"new").unwrap();
    let mode = std::fs::metadata(f.grant().join("private.txt")).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "a rewrite must not widen the permissions");
    assert_eq!(r.read("private.txt", 0, 10).unwrap(), b"new");
    // a new file is created readable and writable for its owner
    r.write_file("fresh.txt", b"x").unwrap();
    let fresh = std::fs::metadata(f.grant().join("fresh.txt")).unwrap().permissions().mode() & 0o777;
    assert_eq!(fresh & 0o600, 0o600, "mode {fresh:o}");
}
