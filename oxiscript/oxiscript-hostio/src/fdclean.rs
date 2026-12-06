//! Marks every descriptor of this process from 3 up close-on-exec, so a `host:proc` child sees
//! only 0, 1 and 2 (BA-IO2-02).
//!
//! Descriptors that Rust opens are close-on-exec already, but `oxi` can INHERIT descriptors without
//! the flag from whatever started it (a CI runner, a shell with `exec 9<file`, a supervisor), and
//! `Command` passes those on to every child. Safe Rust has no way to name a descriptor it did not
//! open (`BorrowedFd::borrow_raw` is unsafe, and rustix 1 has no `close_range`), so this module
//! holds the one `unsafe` block of the crate. It was approved for the 8.IO slice 2 BAD ACTOR round
//! under the rule "inform, don't forbid"; `tests/bad_actor_slice2.rs` fails if a second one appears.

/// Sets `FD_CLOEXEC` on every open descriptor >= 3. `false` when the process cannot list its
/// descriptors at all (then the caller must not start a child: it could inherit anything).
pub fn mark_inherited_cloexec() -> bool {
    // The numbers are collected first and the directory is closed before any of them is touched.
    // No number comes from the guest: only from the kernel's listing of this process.
    let Some(fds) = list("/proc/self/fd").or_else(|| list("/dev/fd")) else { return false };
    for n in fds.into_iter().filter(|n| *n >= 3) {
        set_cloexec(n);
    }
    true
}

/// Whether this process can list its descriptors at all (checked when the grant is made, so the
/// operator hears about it at start rather than as a failed run).
pub fn can_list() -> bool {
    list("/proc/self/fd").or_else(|| list("/dev/fd")).is_some()
}

fn list(dir: &str) -> Option<Vec<i32>> {
    let rd = std::fs::read_dir(dir).ok()?;
    let v: Vec<i32> = rd.filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok()).collect();
    // an empty listing means the directory is not what it claims (0, 1 and 2 are always open,
    // or at least the listing's own descriptor is)
    if v.is_empty() {
        None
    } else {
        Some(v)
    }
}

#[allow(unsafe_code)]
fn set_cloexec(n: i32) {
    // SAFETY: `F_SETFD` changes one flag of the descriptor table entry and touches no memory. The
    // borrow lives only for this call and is never used to read, write or close. If `n` was closed
    // since the listing (the listing's own descriptor is) the call fails with EBADF, which is
    // ignored; if the number was reused, that descriptor gets close-on-exec, which is harmless
    // because `oxi` never runs another program that needs inherited descriptors.
    let fd = unsafe { std::os::fd::BorrowedFd::borrow_raw(n) };
    let _ = rustix::io::fcntl_setfd(fd, rustix::io::FdFlags::CLOEXEC);
}
