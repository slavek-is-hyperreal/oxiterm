//! Console ownership for the OxiDE runner: the Linux virtual terminal goes into graphics mode,
//! keyboard and pointer are grabbed, and everything is put back on every way out.
//!
//! Why: with the VT in text mode the kernel console keeps drawing on the framebuffer (the shell's
//! echo of every key, the `gpm` mouse cursor) over our picture. `KDSETMODE(KD_GRAPHICS)` stops the
//! console drawing, `EVIOCGRAB` on the evdev devices stops the keys and mouse reaching the VT, the
//! shell and gpm.
//!
//! Restore ([`restore`]) is one idempotent function over statics, called from [`ConsoleGuard`]'s
//! `Drop`, from the panic hook and, after SIGINT/SIGTERM/SIGHUP set a flag the loop polls, from the
//! normal exit path. It sets the VT back to the mode it had, shows the text cursor and releases the
//! grabs. `SIGKILL` cannot be caught: the console then stays in graphics mode until
//! `oxide restore-console` is run on it (grabs die with the process, so the keyboard works again).

use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::Mutex;

const KDGETMODE: libc::c_ulong = 0x4B3B;
const KDSETMODE: libc::c_ulong = 0x4B3A;
const KD_TEXT: libc::c_int = 0;
const KD_GRAPHICS: libc::c_int = 1;
const EVIOCGRAB: libc::c_ulong = super::ioc(1, b'E', 0x90, 4);

static TTY_FD: AtomicI32 = AtomicI32::new(-1);
static SAVED_MODE: AtomicI32 = AtomicI32::new(KD_TEXT);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static GRABBED: Mutex<Vec<i32>> = Mutex::new(Vec::new());
/// Set by the signal handler; the feed's `wait` reports it as a quit.
pub static SIGNALLED: AtomicBool = AtomicBool::new(false);

/// Opens the controlling terminal (or `path`) and checks it is a Linux VT.
fn open_tty(path: Option<&str>) -> Result<File, String> {
    let p = path.unwrap_or("/dev/tty");
    let f = OpenOptions::new().read(true).write(true).open(p).map_err(|e| format!("{p}: {e} (run from the text console, or use --no-vt for a test over SSH)"))?;
    let mut mode: libc::c_int = 0;
    // SAFETY: KDGETMODE writes one int through the pointer to a valid local.
    if unsafe { libc::ioctl(f.as_raw_fd(), KDGETMODE as libc::Ioctl, &raw mut mode) } != 0 {
        return Err(format!("{p} is not a Linux virtual console ({}); run from the console, or use --no-vt for a test over SSH", std::io::Error::last_os_error()));
    }
    SAVED_MODE.store(mode, Ordering::SeqCst);
    Ok(f)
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
        // SAFETY: EVIOCGRAB takes an int by value.
        if unsafe { libc::ioctl(fd, EVIOCGRAB as libc::Ioctl, 1 as libc::c_int) } != 0 {
            return Err(format!("EVIOCGRAB: {}", std::io::Error::last_os_error()));
        }
        if let Ok(mut g) = GRABBED.lock() {
            g.push(fd);
        }
        Ok(())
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

/// Puts the console back. Idempotent, never panics, safe to call from a panic hook.
pub fn restore() {
    if let Ok(mut g) = GRABBED.lock() {
        for fd in g.drain(..) {
            // SAFETY: releasing a grab on an fd we opened; an already-closed fd just errors.
            unsafe {
                libc::ioctl(fd, EVIOCGRAB as libc::Ioctl, 0 as libc::c_int);
            }
        }
    }
    if ACTIVE.swap(false, Ordering::SeqCst) {
        let fd = TTY_FD.load(Ordering::SeqCst);
        if fd >= 0 {
            // SAFETY: KDSETMODE takes the mode by value; the fd is still open (owned by the guard).
            unsafe {
                libc::ioctl(fd, KDSETMODE as libc::Ioctl, SAVED_MODE.load(Ordering::SeqCst));
            }
            write_tty(fd, b"\x1b[?25h");
        }
    }
}

fn install_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore();
        prev(info);
    }));
}

extern "C" fn on_signal(_sig: libc::c_int) {
    SIGNALLED.store(true, Ordering::SeqCst);
}

fn install_signals() {
    for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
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
pub fn restore_console(tty: Option<&str>) -> Result<(), String> {
    let p = tty.unwrap_or("/dev/tty");
    let f = OpenOptions::new().read(true).write(true).open(p).map_err(|e| format!("{p}: {e}"))?;
    // SAFETY: KDSETMODE takes the mode by value.
    if unsafe { libc::ioctl(f.as_raw_fd(), KDSETMODE as libc::Ioctl, KD_TEXT) } != 0 {
        return Err(format!("KDSETMODE(KD_TEXT) on {p}: {}", std::io::Error::last_os_error()));
    }
    write_tty(f.as_raw_fd(), b"\x1b[?25h");
    Ok(())
}
