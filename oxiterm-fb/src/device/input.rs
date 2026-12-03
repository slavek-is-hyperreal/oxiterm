//! evdev devices: discovery by capability, reading, and the poll loop that is the runner's
//! [`EventFeed`] on hardware. Not executed by tests (the pure parts are in [`crate::evdev`]).

use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::atomic::Ordering;

use super::console::{ConsoleGuard, SIGNALLED};
use crate::evdev::{self, DeviceKind};
use crate::runner::{EventFeed, FeedEvent, WallClock};

const fn eviocgbit(ev: u16, len: usize) -> libc::c_ulong {
    super::ioc(2, b'E', 0x20 + ev as u8, len)
}
const fn eviocgabs(abs: u16) -> libc::c_ulong {
    super::ioc(2, b'E', 0x40 + abs as u8, 24)
}
const fn eviocgname(len: usize) -> libc::c_ulong {
    super::ioc(2, b'E', 0x06, len)
}
const BTN_TOOL_FINGER: usize = 0x145;

fn bit(bits: &[u8], n: usize) -> bool {
    bits.get(n / 8).is_some_and(|b| b & (1 << (n % 8)) != 0)
}

pub struct Device {
    file: File,
    pub kind: DeviceKind,
    pub name: String,
    pub path: String,
}

fn get_bits(fd: i32, ev: u16, len: usize) -> Vec<u8> {
    let mut buf = vec![0u8; len];
    // SAFETY: EVIOCGBIT writes at most `len` bytes into `buf`.
    if unsafe { libc::ioctl(fd, eviocgbit(ev, len) as libc::Ioctl, buf.as_mut_ptr()) } < 0 {
        buf.fill(0);
    }
    buf
}

fn abs_range(fd: i32, axis: u16) -> Option<(i32, i32)> {
    let mut info = [0i32; 6];
    // SAFETY: EVIOCGABS fills a 24-byte `input_absinfo` (six i32).
    if unsafe { libc::ioctl(fd, eviocgabs(axis) as libc::Ioctl, info.as_mut_ptr()) } < 0 || info[2] <= info[1] {
        return None;
    }
    Some((info[1], info[2]))
}

/// Looks at one event node: keyboard, relative pointer, touchscreen/tablet, touchpad or none.
fn classify(file: &File) -> Option<(DeviceKind, String)> {
    let fd = file.as_raw_fd();
    let types = get_bits(fd, 0, 4);
    let keys = get_bits(fd, u16::from(evdev::EV_KEY as u8), 96);
    let rel = get_bits(fd, evdev::EV_REL, 2);
    let abs = get_bits(fd, evdev::EV_ABS, 8);
    let mut name = [0u8; 80];
    // SAFETY: EVIOCGNAME writes at most 80 bytes.
    let n = unsafe { libc::ioctl(fd, eviocgname(80) as libc::Ioctl, name.as_mut_ptr()) };
    let name = String::from_utf8_lossy(&name[..(n.max(1) as usize - 1).min(79)]).to_string();
    let has_btn_left = bit(&keys, usize::from(evdev::BTN_LEFT));
    let is_kbd = bit(&types, 1) && [evdev::KEY_A, evdev::KEY_ENTER, evdev::KEY_SPACE].iter().all(|&k| bit(&keys, usize::from(k)));
    if is_kbd {
        return Some((DeviceKind::Keyboard, name));
    }
    if bit(&types, 2) && bit(&rel, usize::from(evdev::REL_X)) && bit(&rel, usize::from(evdev::REL_Y)) && has_btn_left {
        return Some((DeviceKind::Relative, name));
    }
    if bit(&types, 3) && bit(&abs, usize::from(evdev::ABS_X)) && bit(&abs, usize::from(evdev::ABS_Y)) {
        let x = abs_range(file.as_raw_fd(), evdev::ABS_X)?;
        let y = abs_range(file.as_raw_fd(), evdev::ABS_Y)?;
        if bit(&keys, BTN_TOOL_FINGER) {
            return Some((DeviceKind::Touchpad { x, y }, name));
        }
        if bit(&keys, usize::from(evdev::BTN_TOUCH)) || has_btn_left {
            return Some((DeviceKind::Absolute { x, y }, name));
        }
    }
    None
}

/// Every keyboard and pointing device under `/dev/input/event*` that can be opened. Devices
/// that cannot be opened are reported in the second list (usually: not in group `input`).
pub fn discover() -> (Vec<Device>, Vec<String>) {
    let mut found = Vec::new();
    let mut denied = Vec::new();
    let Ok(rd) = std::fs::read_dir("/dev/input") else { return (found, vec!["/dev/input: cannot read".into()]) };
    let mut paths: Vec<_> = rd.flatten().map(|e| e.path()).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("event"))).collect();
    paths.sort();
    for p in paths {
        let path = p.display().to_string();
        match OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC).open(&p) {
            Ok(file) => {
                if let Some((kind, name)) = classify(&file) {
                    found.push(Device { file, kind, name, path });
                }
            }
            Err(e) => denied.push(format!("{path}: {e}")),
        }
    }
    (found, denied)
}

/// The runner's input on hardware: poll over the devices, whole `input_event` records, and the
/// signal flag.
pub struct DeviceFeed {
    devices: Vec<Device>,
    clock: WallClock,
    buf: Vec<u8>,
}

impl DeviceFeed {
    /// `grab`: take the devices exclusively (needed so keys do not reach the console).
    pub fn new(devices: Vec<Device>, grab: bool) -> Result<Self, String> {
        if grab {
            for d in &devices {
                ConsoleGuard::grab(d.file.as_raw_fd()).map_err(|e| format!("{}: {e}", d.path))?;
            }
        }
        Ok(Self { devices, clock: WallClock::new(), buf: vec![0; evdev::record_size(std::mem::size_of::<libc::c_ulong>()) * 64] })
    }

    pub fn devices(&self) -> &[Device] {
        &self.devices
    }
}

impl Drop for DeviceFeed {
    fn drop(&mut self) {
        // Release before the fds close, so the console restore never touches a reused fd number.
        for d in &self.devices {
            ConsoleGuard::ungrab(d.file.as_raw_fd());
        }
    }
}

/// Most `read`s per device per wake-up: a device that floods events cannot keep the loop from
/// rendering (the rest is read on the next turn; `poll` reports it ready at once).
const MAX_READS_PER_WAKE: usize = 16;

impl EventFeed for DeviceFeed {
    fn now_ms(&mut self) -> f64 {
        self.clock.now_ms()
    }

    fn wait(&mut self, timeout_ms: Option<f64>) -> Result<Vec<FeedEvent>, String> {
        if SIGNALLED.load(Ordering::SeqCst) {
            return Ok(vec![FeedEvent::Quit]);
        }
        let mut fds: Vec<libc::pollfd> = self.devices.iter().map(|d| libc::pollfd { fd: d.file.as_raw_fd(), events: libc::POLLIN, revents: 0 }).collect();
        let t = crate::runner::poll_timeout(timeout_ms);
        // SAFETY: `fds` is a valid array of `len` pollfd structures.
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, t) };
        if n < 0 {
            let e = std::io::Error::last_os_error();
            return if e.kind() == std::io::ErrorKind::Interrupted {
                Ok(if SIGNALLED.load(Ordering::SeqCst) { vec![FeedEvent::Quit] } else { vec![] })
            } else {
                Err(format!("poll: {e}"))
            };
        }
        let mut out = Vec::new();
        let long = std::mem::size_of::<libc::c_ulong>();
        let mut gone = Vec::new();
        for (i, (d, p)) in self.devices.iter_mut().zip(&fds).enumerate() {
            if p.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                // An unplugged mouse is dropped; the others keep working.
                gone.push(i);
                continue;
            }
            if p.revents & libc::POLLIN == 0 {
                continue;
            }
            for _ in 0..MAX_READS_PER_WAKE {
                match d.file.read(&mut self.buf) {
                    Ok(0) => break,
                    Ok(got) => out.extend(evdev::parse_records(&self.buf[..got], long).into_iter().map(|r| FeedEvent::Input(d.kind, r))),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(e) if e.raw_os_error() == Some(libc::ENODEV) => {
                        gone.push(i);
                        break;
                    }
                    Err(e) => return Err(format!("{}: {e}", d.path)),
                }
            }
        }
        for i in gone.into_iter().rev() {
            let d = self.devices.remove(i);
            ConsoleGuard::ungrab(d.file.as_raw_fd());
            eprintln!("oxide: {} went away", d.path);
        }
        if self.devices.is_empty() {
            return Err("every input device went away".into());
        }
        Ok(out)
    }
}
