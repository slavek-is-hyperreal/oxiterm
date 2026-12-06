//! The file-system sandbox behind `host:fs@1`: a granted directory and the operations on paths
//! below it. Unix only.
//!
//! The rule that carries the security: **a path is never handed to the operating system as a
//! string.** It is split into components, each component is checked on its own, and the walk goes
//! down one directory at a time with `openat(parent_fd, component, O_NOFOLLOW | O_DIRECTORY)`,
//! starting from a directory descriptor opened when the grant was made. There is no moment between
//! "check the path" and "use the path" that an attacker could use: the kernel refuses a symlink at
//! the moment it meets one, whatever the program or another process did before. The final
//! component is `fstatat(AT_SYMLINK_NOFOLLOW)`-ed before it is opened, opened with `O_NOFOLLOW |
//! O_NONBLOCK | O_NOCTTY`, `fstat`-ed again, and refused unless it is a regular file with the same
//! device and inode as before (so a device or FIFO is never opened for I/O, and one swapped in
//! between is refused).
//!
//! procfs is refused wherever it is met (the grant itself, a directory reached by the walk, an
//! opened file): `/proc/<pid>/mem` and `environ` are regular files there, and reading them would
//! show the memory of the host process. `append` refuses a file with more than one name (a hard
//! link may lead outside the grant).
//!
//! Not covered (documented in `docs/oxiscript/abi.md`): a hard link that already exists inside the
//! grant and points at a file outside it is the same file for `read` (a hard link is the same
//! file), a mount point below the grant, and a call blocked inside the kernel (NFS, FUSE).

use rustix::fs::{AtFlags, FileType, Mode, OFlags, RawMode, Stat};
use rustix::io::Errno;
use std::fs::File;
use std::os::fd::OwnedFd;
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Longest whole path, bytes.
pub const MAX_PATH: usize = 4096;
/// Longest single name, bytes.
pub const MAX_COMPONENT: usize = 255;
/// Deepest path, components.
pub const MAX_DEPTH: usize = 64;
/// Most entries one directory may have for `list` to work on it.
pub const MAX_DIR_ENTRIES: usize = 100_000;
/// Roughly how many bytes of a listing one call returns.
pub const LIST_PAGE_BYTES: usize = 32 * 1024;

/// Why an operation was refused. The numbers are the host statuses of `host:fs@1` (`fs.idl`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsErr {
    NotFound,
    BadPath,
    Denied,
    Refused,
    Exists,
    NotEmpty,
    Limit,
    Io,
    NotUtf8,
    BadArg,
}

impl FsErr {
    pub fn status(self) -> i32 {
        match self {
            FsErr::NotFound => 16,
            FsErr::BadPath => 17,
            FsErr::Denied => 18,
            FsErr::Refused => 19,
            FsErr::Exists => 20,
            FsErr::NotEmpty => 21,
            FsErr::Limit => 22,
            FsErr::Io => 23,
            FsErr::NotUtf8 => 24,
            FsErr::BadArg => 25,
        }
    }
}

impl From<Errno> for FsErr {
    fn from(e: Errno) -> FsErr {
        match e {
            Errno::NOENT => FsErr::NotFound,
            // a symlink where a directory (or, with O_NOFOLLOW, a file) was needed; a file where a
            // directory was needed; a directory where a file was needed; a device or socket
            Errno::LOOP | Errno::NOTDIR | Errno::ISDIR | Errno::NXIO | Errno::NODEV | Errno::OPNOTSUPP => FsErr::Refused,
            Errno::EXIST => FsErr::Exists,
            Errno::NOTEMPTY => FsErr::NotEmpty,
            Errno::ACCESS | Errno::PERM | Errno::ROFS => FsErr::Denied,
            Errno::NAMETOOLONG => FsErr::BadPath,
            Errno::NOSPC | Errno::DQUOT | Errno::FBIG | Errno::MFILE | Errno::NFILE | Errno::TXTBSY => FsErr::Limit,
            _ => FsErr::Io,
        }
    }
}

impl From<std::io::Error> for FsErr {
    fn from(e: std::io::Error) -> FsErr {
        match e.raw_os_error() {
            Some(n) => FsErr::from(Errno::from_raw_os_error(n)),
            None => FsErr::Io,
        }
    }
}

type R<T> = Result<T, FsErr>;

/// Splits a program-supplied relative path into checked components. `""` is the granted directory
/// itself (no components) and only when `allow_root`.
pub fn split_path(path: &str, allow_root: bool) -> R<Vec<&str>> {
    if path.len() > MAX_PATH || path.contains('\0') || path.contains('\\') || path.starts_with('/') {
        return Err(FsErr::BadPath);
    }
    if path.is_empty() {
        return if allow_root { Ok(Vec::new()) } else { Err(FsErr::BadPath) };
    }
    let mut out = Vec::new();
    for c in path.split('/') {
        if c.is_empty() || c == "." || c == ".." || c.len() > MAX_COMPONENT {
            return Err(FsErr::BadPath);
        }
        out.push(c);
        if out.len() > MAX_DEPTH {
            return Err(FsErr::BadPath);
        }
    }
    Ok(out)
}

/// What a directory entry is, as `fs.idl` numbers it for `kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Dir,
    Symlink,
    Other,
}

impl Kind {
    pub fn number(self) -> i32 {
        match self {
            Kind::File => 1,
            Kind::Dir => 2,
            Kind::Symlink => 3,
            Kind::Other => 4,
        }
    }
    fn letter(self) -> char {
        match self {
            Kind::File => 'f',
            Kind::Dir => 'd',
            Kind::Symlink => 'l',
            Kind::Other => 'o',
        }
    }
}

fn kind_of(st: &Stat) -> Kind {
    match FileType::from_raw_mode(st.st_mode as RawMode) {
        FileType::RegularFile => Kind::File,
        FileType::Directory => Kind::Dir,
        FileType::Symlink => Kind::Symlink,
        _ => Kind::Other,
    }
}

const DIR_FLAGS: OFlags = OFlags::RDONLY.union(OFlags::DIRECTORY).union(OFlags::NOFOLLOW).union(OFlags::CLOEXEC).union(OFlags::NOCTTY);
const FILE_FLAGS: OFlags = OFlags::NOFOLLOW.union(OFlags::NONBLOCK).union(OFlags::NOCTTY).union(OFlags::CLOEXEC);

fn file_mode() -> Mode {
    Mode::RUSR | Mode::WUSR | Mode::RGRP | Mode::ROTH
}

fn dir_mode() -> Mode {
    Mode::RWXU | Mode::RGRP | Mode::XGRP | Mode::ROTH | Mode::XOTH
}

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// The mode a `write_file` temporary file is created with: never wider than the mode the file will
/// have, so a replaced private file is never readable by others while the new bytes go in.
pub fn temp_mode(keep: Option<Mode>) -> Mode {
    keep.map_or(file_mode(), |m| m & file_mode())
}

/// Refuses a descriptor on procfs: its regular files include the memory and the environment of
/// the host process (`/proc/self/mem`, `/proc/<pid>/environ`), and its symlinks are not the only
/// way out. Linux and Android only; elsewhere there is no such file system to meet.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn not_procfs(fd: &impl std::os::fd::AsFd) -> R<()> {
    let st = rustix::fs::fstatfs(fd)?;
    if st.f_type == rustix::fs::PROC_SUPER_MAGIC {
        return Err(FsErr::Refused);
    }
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn not_procfs(_fd: &impl std::os::fd::AsFd) -> R<()> {
    Ok(())
}

/// A directory the operator granted: its descriptor, name and mode.
#[derive(Debug)]
pub struct Root {
    fd: OwnedFd,
    pub name: String,
    pub read_only: bool,
    /// Largest file read, appended to or grown to, bytes.
    pub max_file: u64,
}

/// Reads at most this many bytes into one buffer (the runtime caps host payloads at 64 KiB).
pub const MAX_CHUNK: usize = 64 * 1024;

impl Root {
    /// Opens the granted directory. Symlinks in the operator's own path are followed (the operator
    /// chose it); the result must be a directory and not the file-system root.
    pub fn open(dir: &Path, name: &str, read_only: bool, max_file: u64) -> Result<Arc<Root>, String> {
        let canon = std::fs::canonicalize(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        if canon.parent().is_none() {
            return Err(format!("{}: the file-system root cannot be granted", dir.display()));
        }
        let fd = rustix::fs::open(&canon, DIR_FLAGS & !OFlags::NOFOLLOW, Mode::empty()).map_err(|e| format!("{}: {e}", dir.display()))?;
        if not_procfs(&fd).is_err() {
            return Err(format!("{}: a directory on procfs cannot be granted (its files include the memory of this process)", dir.display()));
        }
        Ok(Arc::new(Root { fd, name: name.to_string(), read_only, max_file }))
    }

    fn dup(&self) -> R<OwnedFd> {
        Ok(rustix::io::fcntl_dupfd_cloexec(&self.fd, 0)?)
    }

    /// The directory descriptor of the first `comps` components below the root.
    fn walk(&self, comps: &[&str]) -> R<OwnedFd> {
        let mut cur = self.dup()?;
        for c in comps {
            cur = rustix::fs::openat(&cur, *c, DIR_FLAGS, Mode::empty())?;
            // a procfs mount below the grant (a container's root file system, say) is not entered,
            // not even to pass through it to another mount below
            not_procfs(&cur)?;
        }
        Ok(cur)
    }

    /// The parent directory and the last name of a non-empty component list.
    fn parent<'a>(&self, comps: &[&'a str]) -> R<(OwnedFd, &'a str)> {
        let (last, init) = comps.split_last().ok_or(FsErr::BadPath)?;
        Ok((self.walk(init)?, *last))
    }

    fn writable(&self) -> R<()> {
        if self.read_only {
            Err(FsErr::Denied)
        } else {
            Ok(())
        }
    }

    /// Opens a regular file for I/O. `pre` is the `fstatat` taken before, `fd` must be the same file.
    /// The flag is true when there was no file before (it was created).
    fn open_regular(parent: &OwnedFd, name: &str, flags: OFlags, create: bool) -> R<(File, Stat, bool)> {
        let pre = match rustix::fs::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) => {
                if kind_of(&st) != Kind::File {
                    return Err(FsErr::Refused);
                }
                Some(st)
            }
            Err(Errno::NOENT) if create => None,
            Err(e) => return Err(e.into()),
        };
        let mode = if create { OFlags::CREATE } else { OFlags::empty() };
        let fd = rustix::fs::openat(parent, name, FILE_FLAGS | flags | mode, file_mode())?;
        let st = rustix::fs::fstat(&fd)?;
        if kind_of(&st) != Kind::File {
            return Err(FsErr::Refused);
        }
        // a single procfs file bind-mounted into the grant
        not_procfs(&fd)?;
        if let Some(p) = &pre {
            if (p.st_dev, p.st_ino) != (st.st_dev, st.st_ino) {
                return Err(FsErr::Refused);
            }
        }
        Ok((File::from(fd), st, pre.is_none()))
    }

    /// `read`: at most `len` bytes from `offset`.
    pub fn read(&self, path: &str, offset: u64, len: usize) -> R<Vec<u8>> {
        let comps = split_path(path, false)?;
        let (parent, name) = self.parent(&comps)?;
        let (file, st, _) = Root::open_regular(&parent, name, OFlags::RDONLY, false)?;
        if st.st_size as u64 > self.max_file {
            return Err(FsErr::Limit);
        }
        let want = len.min(MAX_CHUNK);
        let mut buf = vec![0u8; want];
        let mut got = 0;
        while got < want {
            match file.read_at(&mut buf[got..], offset.saturating_add(got as u64)) {
                Ok(0) => break,
                Ok(n) => got += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e.into()),
            }
        }
        buf.truncate(got);
        Ok(buf)
    }

    /// `read_str`: like `read`, cut back to a character boundary; needs `len >= 4`.
    pub fn read_str(&self, path: &str, offset: u64, len: usize) -> R<String> {
        if len < 4 {
            return Err(FsErr::BadArg);
        }
        let bytes = self.read(path, offset, len)?;
        if bytes.first().is_some_and(|b| b & 0xC0 == 0x80) {
            return Err(FsErr::NotUtf8);
        }
        match std::str::from_utf8(&bytes) {
            Ok(s) => Ok(s.to_string()),
            // an incomplete character at the end of the chunk: leave it for the next read
            Err(e) if e.error_len().is_none() && e.valid_up_to() > 0 => Ok(String::from_utf8_lossy(&bytes[..e.valid_up_to()]).into_owned()),
            Err(_) => Err(FsErr::NotUtf8),
        }
    }

    /// `write_file`: atomic create or replace (temporary file in the same directory, then rename).
    /// Returns whether the name was new (nothing was there before).
    pub fn write_file(&self, path: &str, data: &[u8]) -> R<bool> {
        self.writable()?;
        if data.len() > MAX_CHUNK || data.len() as u64 > self.max_file {
            return Err(FsErr::Limit);
        }
        let comps = split_path(path, false)?;
        let (parent, name) = self.parent(&comps)?;
        // an existing regular file keeps its permission bits when it is replaced
        let (keep_mode, existed) = match rustix::fs::statat(&parent, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) if kind_of(&st) == Kind::Dir => return Err(FsErr::Refused),
            Ok(st) if kind_of(&st) == Kind::File => (Some(Mode::from_raw_mode(st.st_mode as RawMode & 0o777)), true),
            Ok(_) => (None, true),
            Err(Errno::NOENT) => (None, false),
            Err(e) => return Err(e.into()),
        };
        let tmp = format!(".oxs-tmp-{}-{}", std::process::id(), TMP_COUNTER.fetch_add(1, Ordering::Relaxed));
        let fd = rustix::fs::openat(&parent, tmp.as_str(), OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC, temp_mode(keep_mode))?;
        let file = File::from(fd);
        let done = (|| -> R<()> {
            std::io::Write::write_all(&mut &file, data)?;
            if let Some(m) = keep_mode {
                rustix::fs::fchmod(&file, m)?;
            }
            Ok(rustix::fs::renameat(&parent, tmp.as_str(), &parent, name)?)
        })();
        if done.is_err() {
            let _ = rustix::fs::unlinkat(&parent, tmp.as_str(), AtFlags::empty());
        }
        done.map(|()| !existed)
    }

    /// `append`: add to the end of a regular file, creating it when missing. A file with more than
    /// one name is refused: a hard link may be the same file as one outside the grant, and a
    /// write must never land there (`write_file` replaces the name instead). Returns whether the
    /// file was created.
    pub fn append(&self, path: &str, data: &[u8]) -> R<bool> {
        self.writable()?;
        if data.len() > MAX_CHUNK {
            return Err(FsErr::Limit);
        }
        let comps = split_path(path, false)?;
        let (parent, name) = self.parent(&comps)?;
        let (file, st, created) = Root::open_regular(&parent, name, OFlags::WRONLY | OFlags::APPEND, true)?;
        if st.st_nlink > 1 {
            return Err(FsErr::Refused);
        }
        if (st.st_size as u64).saturating_add(data.len() as u64) > self.max_file {
            return Err(FsErr::Limit);
        }
        std::io::Write::write_all(&mut &file, data)?;
        Ok(created)
    }

    /// `kind`: what is at `path` (a symlink or special file is reported, not followed).
    pub fn kind(&self, path: &str) -> R<Kind> {
        let comps = split_path(path, true)?;
        if comps.is_empty() {
            return Ok(Kind::Dir);
        }
        let (parent, name) = self.parent(&comps)?;
        Ok(kind_of(&rustix::fs::statat(&parent, name, AtFlags::SYMLINK_NOFOLLOW)?))
    }

    /// `size` of a regular file.
    pub fn size(&self, path: &str) -> R<u64> {
        let comps = split_path(path, false)?;
        let (parent, name) = self.parent(&comps)?;
        let st = rustix::fs::statat(&parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
        if kind_of(&st) != Kind::File {
            return Err(FsErr::Refused);
        }
        Ok(st.st_size as u64)
    }

    /// `exists`: false for "not there", an error for a refused or bad path.
    pub fn exists(&self, path: &str) -> R<bool> {
        match self.kind(path) {
            Ok(_) => Ok(true),
            Err(FsErr::NotFound) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// `mkdir`: one directory.
    pub fn mkdir(&self, path: &str) -> R<()> {
        self.writable()?;
        let comps = split_path(path, false)?;
        let (parent, name) = self.parent(&comps)?;
        Ok(rustix::fs::mkdirat(&parent, name, dir_mode())?)
    }

    /// `remove`: a file, a symlink (the link itself) or an empty directory.
    pub fn remove(&self, path: &str) -> R<()> {
        self.writable()?;
        let comps = split_path(path, false)?;
        let (parent, name) = self.parent(&comps)?;
        let st = rustix::fs::statat(&parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
        if kind_of(&st) == Kind::Dir {
            return match rustix::fs::unlinkat(&parent, name, AtFlags::REMOVEDIR) {
                Err(Errno::EXIST) => Err(FsErr::NotEmpty),
                other => Ok(other?),
            };
        }
        Ok(rustix::fs::unlinkat(&parent, name, AtFlags::empty())?)
    }

    /// `list`: sorted entries from number `offset`; returns the page and how many directory
    /// entries were scanned (for the fuel charge).
    pub fn list(&self, path: &str, offset: usize) -> R<(String, usize)> {
        let comps = split_path(path, true)?;
        let dirfd = self.walk(&comps)?;
        let dir = rustix::fs::Dir::read_from(&dirfd)?;
        let mut names: Vec<String> = Vec::new();
        let mut scanned = 0usize;
        for entry in dir {
            let entry = entry?;
            let raw = entry.file_name().to_bytes();
            if raw == b"." || raw == b".." {
                continue;
            }
            scanned += 1;
            if scanned > MAX_DIR_ENTRIES {
                return Err(FsErr::Limit);
            }
            if let Ok(s) = std::str::from_utf8(raw) {
                names.push(s.to_string());
            }
        }
        names.sort_unstable();
        let mut out = String::new();
        for name in names.iter().skip(offset) {
            let (kind, size) = match rustix::fs::statat(&dirfd, name.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
                Ok(st) => {
                    let k = kind_of(&st);
                    (k, if k == Kind::File { st.st_size as u64 } else { 0 })
                }
                // removed since the scan: skip it
                Err(Errno::NOENT) => continue,
                Err(e) => return Err(e.into()),
            };
            let record = format!("{}{} {}", kind.letter(), size, name);
            if !out.is_empty() {
                if out.len() + 1 + record.len() > LIST_PAGE_BYTES {
                    break;
                }
                out.push('\0');
            }
            out.push_str(&record);
        }
        Ok((out, scanned))
    }
}
