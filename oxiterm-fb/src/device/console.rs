//! Console ownership for the OxiDE runner: the Linux virtual terminal goes into graphics mode,
//! keyboard and pointer are grabbed, and everything is put back on every way out.
//!
//! Why: with the VT in text mode the kernel console keeps drawing on the framebuffer (the shell's
//! echo of every key, the `gpm` mouse cursor) over our picture. `KDSETMODE(KD_GRAPHICS)` stops the
//! console drawing, `EVIOCGRAB` on the evdev devices stops the keys and mouse reaching the VT, the
//! shell and gpm.
//!
//! Restore ([`restore`]) is one idempotent, async-signal-safe function over atomics (no locks),
//! called from [`ConsoleGuard`]'s `Drop`, from the panic hook and, after SIGINT/SIGTERM/SIGHUP/
//! SIGQUIT set a flag the loop polls, from the normal exit path. A second signal while the first
//! is still pending (a loop that no longer reaches its `poll`) restores from the handler itself and
//! exits. Restore sets the VT back to text mode, shows the text cursor, discards the keys that
//! queued on the tty while we owned it (so the shell does not run them afterwards) and releases the
//! grabs. `SIGKILL` cannot be caught: the console then stays in graphics mode until
//! `oxide restore-console` is run on it (grabs die with the process, so the keyboard works again).

use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};

const KDGETMODE: libc::c_ulong = 0x4B3B;
const KDSETMODE: libc::c_ulong = 0x4B3A;
const KD_TEXT: libc::c_int = 0;
const KD_GRAPHICS: libc::c_int = 1;
const EVIOCGRAB: libc::c_ulong = super::ioc(1, b'E', 0x90, 4);

static TTY_FD: AtomicI32 = AtomicI32::new(-1);
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// Most evdev devices grabbed at once.
const MAX_GRABS: usize = 32;
/// Grabbed evdev fds (`-1` = free slot). Atomics, not a `Mutex`: [`restore`] runs in a signal
/// handler and in a panic hook, where a lock could deadlock or be poisoned.
static GRABBED: [AtomicI32; MAX_GRABS] = [const { AtomicI32::new(-1) }; MAX_GRABS];
/// Set by the signal handler; the feed's `wait` reports it as a quit.
pub static SIGNALLED: AtomicBool = AtomicBool::new(false);
/// Signals received so far.
static SIGNALS: AtomicU32 = AtomicU32::new(0);

/// Opens `path` as a Linux VT without making it our controlling terminal and without blocking
/// (`O_NOCTTY | O_NONBLOCK`): it must be a character device that answers `KDGETMODE`. A regular
/// file, a FIFO, a pty or `/dev/null` is refused before anything is written to it.
fn open_vt(p: &str) -> Result<(File, libc::c_int), String> {
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(p)
        .map_err(|e| format!("{p}: {e} (run from the text console, or use --no-vt for a test over SSH)"))?;
    if !f.metadata().is_ok_and(|m| m.file_type().is_char_device()) {
        return Err(format!("{p} is not a character device (a Linux virtual console like /dev/tty2 is needed)"));
    }
    let mut mode: libc::c_int = 0;
    // SAFETY: KDGETMODE writes one int through the pointer to a valid local.
    if unsafe { libc::ioctl(f.as_raw_fd(), KDGETMODE as libc::Ioctl, &raw mut mode) } != 0 {
        return Err(format!("{p} is not a Linux virtual console ({}); run from the console, or use --no-vt for a test over SSH", std::io::Error::last_os_error()));
    }
    Ok((f, mode))
}

/// Opens the controlling terminal (or `path`) and checks it is a Linux VT.
fn open_tty(path: Option<&str>) -> Result<File, String> {
    Ok(open_vt(path.unwrap_or("/dev/tty"))?.0)
}

/// RAII owner of the console. Dropping it restores everything.
pub struct ConsoleGuard {
    _tty: Option<File>,
}

impl ConsoleGuard {
    /// Takes the console: graphics mode on `tty` (default: the controlling terminal) and the text
    /// cursor hidden. `take_vt = false` leaves the VT alone (SSH tests that only write the
    /// framebuffer). Installs the panic hook and the signal handlers either way.
    pub fn take(tty: Option<&str>, take_vt: bool) -> Result<Self, String> {
        install_panic_hook();
        install_signals();
        let tty = if take_vt {
            let f = open_tty(tty)?;
            // Keep our own fd alive for the restore, hide the cursor, then stop the console.
            let fd = f.as_raw_fd();
            TTY_FD.store(fd, Ordering::SeqCst);
            ACTIVE.store(true, Ordering::SeqCst);
            write_tty(fd, b"\x1b[?25l");
            // SAFETY: KDSETMODE takes the mode by value.
            if unsafe { libc::ioctl(fd, KDSETMODE as libc::Ioctl, KD_GRAPHICS) } != 0 {
                let e = std::io::Error::last_os_error();
                restore();
                return Err(format!("KDSETMODE(KD_GRAPHICS): {e}"));
            }
            Some(f)
        } else {
            None
        };
        Ok(Self { _tty: tty })
    }

    /// Grabs an evdev device exclusively (its events stop reaching the console and gpm). The
    /// grab is released by [`restore`] and by closing the fd.
    pub fn grab(fd: i32) -> Result<(), String> {
        let Some(slot) = GRABBED.iter().find(|s| s.compare_exchange(-1, fd, Ordering::SeqCst, Ordering::SeqCst).is_ok()) else {
            return Err(format!("more than {MAX_GRABS} input devices"));
        };
        // SAFETY: EVIOCGRAB takes an int by value.
        if unsafe { libc::ioctl(fd, EVIOCGRAB as libc::Ioctl, 1 as libc::c_int) } != 0 {
            slot.store(-1, Ordering::SeqCst);
            return Err(format!("EVIOCGRAB: {}", std::io::Error::last_os_error()));
        }
        Ok(())
    }

    /// Releases the grab of `fd` and forgets it. Called before the fd is closed, so [`restore`]
    /// never issues an ioctl on a descriptor number that may since belong to another file.
    pub fn ungrab(fd: i32) {
        for s in &GRABBED {
            if s.compare_exchange(fd, -1, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
                // SAFETY: releasing a grab on an fd that is still open (the caller owns it).
                unsafe {
                    libc::ioctl(fd, EVIOCGRAB as libc::Ioctl, 0 as libc::c_int);
                }
            }
        }
    }
}

impl Drop for ConsoleGuard {
    fn drop(&mut self) {
        restore();
    }
}

fn write_tty(fd: i32, bytes: &[u8]) {
    // SAFETY: plain write of a valid slice; failure is ignored (restore must not fail).
    unsafe {
        let _ = libc::write(fd, bytes.as_ptr().cast(), bytes.len());
    }
}

/// Discards input queued on the tty (keys typed while the VT was ours: without a grab they reach
/// the tty's line buffer, and the shell would read and run them after we exit).
fn flush_input(fd: i32) {
    // SAFETY: tcflush on an fd; an error is ignored (restore must not fail).
    unsafe {
        libc::tcflush(fd, libc::TCIFLUSH);
    }
}

/// Puts the console back. Idempotent, never panics, lock-free and async-signal-safe (atomics,
/// `ioctl`, `write`, `tcflush`), so it can run in a panic hook and in a signal handler.
pub fn restore() {
    for s in &GRABBED {
        let fd = s.swap(-1, Ordering::SeqCst);
        if fd >= 0 {
            // SAFETY: releasing a grab on an fd we still hold (DeviceFeed ungrabs before closing).
            unsafe {
                libc::ioctl(fd, EVIOCGRAB as libc::Ioctl, 0 as libc::c_int);
            }
        }
    }
    if ACTIVE.swap(false, Ordering::SeqCst) {
        let fd = TTY_FD.swap(-1, Ordering::SeqCst);
        if fd >= 0 {
            // Always back to text mode: a VT found already in graphics mode at start was left so by
            // a killed run, and "restoring" that would keep the console blank.
            // SAFETY: KDSETMODE takes the mode by value; the fd is still open (owned by the guard).
            unsafe {
                libc::ioctl(fd, KDSETMODE as libc::Ioctl, KD_TEXT);
            }
            write_tty(fd, b"\x1b[?25h");
            flush_input(fd);
        }
    }
}

/// `true` when a signal arrives while an earlier one is still unanswered: the loop is not reaching
/// its `poll` any more, so the handler restores and exits by itself.
pub fn second_signal_exits(signals_before: u32) -> bool {
    signals_before >= 1
}

fn install_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore();
        prev(info);
    }));
}

extern "C" fn on_signal(sig: libc::c_int) {
    SIGNALLED.store(true, Ordering::SeqCst);
    if second_signal_exits(SIGNALS.fetch_add(1, Ordering::SeqCst)) {
        restore();
        // SAFETY: _exit is async-signal-safe and skips destructors that could lock.
        unsafe { libc::_exit(128 + sig) };
    }
}

fn install_signals() {
    for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT] {
        // SAFETY: a zeroed sigaction with a handler that only stores to an atomic. No SA_RESTART,
        // so a blocked poll returns EINTR and the loop notices the flag.
        unsafe {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as usize;
            libc::sigemptyset(&raw mut sa.sa_mask);
            sa.sa_flags = 0;
            libc::sigaction(sig, &raw const sa, std::ptr::null_mut());
        }
    }
}

/// `oxide restore-console`: sets the VT of `tty` (default: the controlling terminal) back to text
/// mode and shows the cursor. For a console left in graphics mode by a killed runner.
/// Refuses anything that is not a Linux VT (regular file, FIFO, pty, `/dev/null`) before writing.
pub fn restore_console(tty: Option<&str>) -> Result<(), String> {
    let p = tty.unwrap_or("/dev/tty");
    let (f, _) = open_vt(p)?;
    // SAFETY: KDSETMODE takes the mode by value.
    if unsafe { libc::ioctl(f.as_raw_fd(), KDSETMODE as libc::Ioctl, KD_TEXT) } != 0 {
        return Err(format!("KDSETMODE(KD_TEXT) on {p}: {}", std::io::Error::last_os_error()));
    }
    write_tty(f.as_raw_fd(), b"\x1b[?25h");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn scratch(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("oxide-ba-{}-{name}", std::process::id()));
        let _ = std::fs::remove_file(&d);
        d
    }

    #[test]
    fn ba_restore_console_refuses_files_fifos_null_and_ptys_without_writing() {
        let f = scratch("plain");
        std::fs::write(&f, b"keep").unwrap();
        assert!(restore_console(Some(f.to_str().unwrap())).is_err());
        assert_eq!(std::fs::read(&f).unwrap(), b"keep", "a regular file is not written");
        std::fs::remove_file(&f).unwrap();

        let fifo = scratch("fifo");
        let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        // SAFETY: mkfifo with a valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        // Must return at once (O_NONBLOCK; a FIFO is not a char device), not hang.
        assert!(restore_console(Some(fifo.to_str().unwrap())).is_err());
        std::fs::remove_file(&fifo).unwrap();

        assert!(restore_console(Some("/dev/null")).is_err(), "/dev/null is a char device but not a VT");
        assert!(restore_console(Some("/nonexistent/tty9")).is_err());
        let (master, slave) = pty();
        assert!(restore_console(Some(&slave)).is_err(), "a pty is not a VT");
        drop(master);
    }

    /// A fresh pty pair: the master and the slave's path.
    fn pty() -> (File, String) {
        // SAFETY: standard posix_openpt / grantpt / unlockpt / ptsname_r on a fresh master fd.
        unsafe {
            let m = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY);
            assert!(m >= 0);
            assert_eq!(libc::grantpt(m), 0);
            assert_eq!(libc::unlockpt(m), 0);
            let mut buf = [0 as libc::c_char; 128];
            assert_eq!(libc::ptsname_r(m, buf.as_mut_ptr(), buf.len()), 0);
            let name = std::ffi::CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned();
            (std::os::fd::FromRawFd::from_raw_fd(m), name)
        }
    }

    #[test]
    fn ba_typed_ahead_keys_are_discarded_on_restore() {
        let (mut master, slave) = pty();
        let s = OpenOptions::new().read(true).write(true).custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK).open(&slave).unwrap();
        // Keys typed at the console while the runner held it (no grab): `rm -rf ~` + Enter.
        master.write_all(b"rm -rf ~\n").unwrap();
        let queued = |fd: i32| {
            let mut n: libc::c_int = 0;
            // SAFETY: FIONREAD writes one int.
            unsafe { libc::ioctl(fd, libc::FIONREAD, &raw mut n) };
            n
        };
        for _ in 0..100 {
            if queued(s.as_raw_fd()) > 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(queued(s.as_raw_fd()) > 0, "the line is queued on the tty");
        flush_input(s.as_raw_fd());
        assert_eq!(queued(s.as_raw_fd()), 0, "nothing is left for the shell to run");
    }

    #[test]
    fn ba_grab_slots_are_lock_free_and_reusable() {
        // A non-evdev fd: EVIOCGRAB fails and the slot is given back.
        let f = File::open("/dev/null").unwrap();
        assert!(ConsoleGuard::grab(f.as_raw_fd()).is_err());
        assert!(GRABBED.iter().all(|s| s.load(Ordering::SeqCst) != f.as_raw_fd()));
        // restore with nothing grabbed and no VT is a no-op, twice.
        restore();
        restore();
    }

    #[test]
    fn ba_the_second_signal_exits() {
        assert!(!second_signal_exits(0));
        assert!(second_signal_exits(1));
        assert!(second_signal_exits(7));
    }
}
