//! `host:net@1`: TCP to and from addresses the operator granted (stage 8.IO, slice 2).
//!
//! The program never supplies a host, an address or a port: it picks a grant by index. So:
//! * there is no program-triggered name lookup (a lookup would leak data);
//! * a grant that is a NAME is resolved once, at start, and only those addresses are used for the
//!   rest of the run (DNS rebinding cannot re-point it); after `connect` the peer address is
//!   checked against them again;
//! * a listener binds exactly the granted IP and port.

use oxiscript_abi::idl::{self, IdlFn, Interface};
use oxiscript_runtime::capability::{Capability, CapabilityProvider, HostError, InstanceCtx, Value};
use oxiscript_runtime::HandleTable;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::os::fd::AsFd;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const MAX_GRANTS: usize = 16;
pub const MAX_CONNS: usize = 16;
pub const MAX_LISTENERS: usize = 4;
pub const MAX_OPS_PER_TURN: u32 = 4096;
pub const MAX_BYTES_PER_TURN: u64 = 16 * 1024 * 1024;
pub const MAX_CONNS_PER_RUN: u64 = 1024;
pub const MAX_BYTES_PER_RUN: u64 = 1024 * 1024 * 1024;
pub const MAX_CHUNK: usize = 65536;
pub const MAX_TIMEOUT_MS: i32 = 30_000;
const OP_FUEL: u64 = 300;

const BAD_ARG: i32 = 16;
const REFUSED: i32 = 17;
const TIMED_OUT: i32 = 18;
const CLOSED: i32 = 19;
const LIMIT: i32 = 20;
const IO: i32 = 21;

/// How a granted name is turned into addresses (replaceable in tests).
pub type Resolver = dyn Fn(&str, u16) -> std::io::Result<Vec<SocketAddr>> + Send + Sync;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostPort {
    pub host: String,
    pub port: u16,
}

fn split_host_port(spec: &str, flag: &str) -> Result<(String, u16), String> {
    let (host, port) = spec.rsplit_once(':').ok_or_else(|| format!("{flag}={spec}: expected HOST:PORT"))?;
    let port: u16 = Some(port).filter(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())).and_then(|p| p.parse().ok()).ok_or_else(|| format!("{flag}={spec}: the port must be a number from 1 to 65535"))?;
    if port == 0 {
        return Err(format!("{flag}={spec}: port 0 is not a grant"));
    }
    let host = if let Some(inner) = host.strip_prefix('[') {
        inner.strip_suffix(']').ok_or_else(|| format!("{flag}={spec}: a bracketed IPv6 address must end with `]`"))?
    } else {
        host
    };
    if host.is_empty() || host.len() > 253 {
        return Err(format!("{flag}={spec}: the host is empty or too long"));
    }
    Ok((host.to_string(), port))
}

/// `HOST:PORT` of `--allow-net`: a name or an IP literal (IPv6 in brackets) and a port 1..=65535.
pub fn parse_connect_grant(spec: &str) -> Result<HostPort, String> {
    let (host, port) = split_host_port(spec, "--allow-net")?;
    if host.parse::<IpAddr>().is_err() && !(host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_')) && !host.starts_with('.') && !host.starts_with('-')) {
        return Err(format!("--allow-net={spec}: the host is neither an IP address nor a plain name"));
    }
    Ok(HostPort { host, port })
}

/// `ADDR:PORT` of `--allow-listen`: an IP LITERAL (no name) and a port 1..=65535.
pub fn parse_listen_grant(spec: &str) -> Result<SocketAddr, String> {
    let (host, port) = split_host_port(spec, "--allow-listen")?;
    let ip: IpAddr = host.parse().map_err(|_| format!("--allow-listen={spec}: the address must be an IP literal such as 127.0.0.1 (a name could change)"))?;
    Ok(SocketAddr::new(ip, port))
}

/// IPv4-mapped IPv6 addresses compare as the IPv4 address they carry.
fn norm(a: SocketAddr) -> SocketAddr {
    match a {
        SocketAddr::V6(v6) => match v6.ip().to_ipv4_mapped() {
            Some(v4) => SocketAddr::new(IpAddr::V4(v4), v6.port()),
            None => SocketAddr::V6(v6),
        },
        v4 @ SocketAddr::V4(_) => v4,
    }
}

struct Connect {
    /// As the operator typed it.
    name: String,
    /// What it resolved to at start; the only addresses ever connected to.
    addrs: Vec<SocketAddr>,
}

struct Listen {
    name: String,
    addr: SocketAddr,
    /// A grant may be listened on once at a time.
    taken: Arc<Mutex<bool>>,
}

pub struct NetProvider {
    itf: Interface,
    connects: Arc<Vec<Connect>>,
    listens: Arc<Vec<Listen>>,
    conns_made: Arc<AtomicU64>,
    bytes_moved: Arc<AtomicU64>,
    warnings: Vec<String>,
}

impl NetProvider {
    /// Grants from `--allow-net` and `--allow-listen` (at least one in all). Names are resolved
    /// here, once, with the system resolver.
    pub fn new(connects: &[String], listens: &[String]) -> Result<NetProvider, String> {
        NetProvider::with_resolver(connects, listens, &|h, p| Ok((h, p).to_socket_addrs()?.collect()))
    }

    pub fn with_resolver(connects: &[String], listens: &[String], resolve: &Resolver) -> Result<NetProvider, String> {
        if connects.len() + listens.len() == 0 || connects.len() > MAX_GRANTS || listens.len() > MAX_GRANTS {
            return Err(format!("host:net needs between 1 and {MAX_GRANTS} grants of each kind"));
        }
        let mut cs: Vec<Connect> = Vec::new();
        let mut warnings = Vec::new();
        for spec in connects {
            let hp = parse_connect_grant(spec)?;
            let addrs: Vec<SocketAddr> = if let Ok(ip) = hp.host.parse::<IpAddr>() {
                vec![norm(SocketAddr::new(ip, hp.port))]
            } else {
                let mut v: Vec<SocketAddr> = resolve(&hp.host, hp.port).map_err(|e| format!("--allow-net={spec}: cannot resolve `{}` ({})", hp.host, e.kind()))?.into_iter().map(norm).collect();
                v.dedup();
                v
            };
            if addrs.is_empty() {
                return Err(format!("--allow-net={spec}: `{}` resolved to no address", hp.host));
            }
            if addrs.iter().any(|a| a.port() != hp.port) {
                return Err(format!("--allow-net={spec}: the resolver answered with another port"));
            }
            if cs.iter().any(|c| c.name == *spec) {
                return Err(format!("--allow-net={spec}: granted twice"));
            }
            cs.push(Connect { name: spec.clone(), addrs });
        }
        let mut ls: Vec<Listen> = Vec::new();
        for spec in listens {
            let addr = parse_listen_grant(spec)?;
            if ls.iter().any(|l| l.addr == addr) {
                return Err(format!("--allow-listen={spec}: granted twice"));
            }
            if !addr.ip().is_loopback() {
                warnings.push(format!("--allow-listen={spec}: this address is not loopback: anyone who can reach it can connect to the program"));
            }
            ls.push(Listen { name: spec.clone(), addr, taken: Arc::new(Mutex::new(false)) });
        }
        let itf = idl::parse(idl::NET_IDL).expect("bundled net.idl parses").remove(0);
        Ok(NetProvider { itf, connects: Arc::new(cs), listens: Arc::new(ls), conns_made: Arc::new(AtomicU64::new(0)), bytes_moved: Arc::new(AtomicU64::new(0)), warnings })
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// The grants, for the operator's start-up notice.
    pub fn describe(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .connects
            .iter()
            .map(|c| {
                let a: Vec<String> = c.addrs.iter().map(ToString::to_string).collect();
                if a.len() == 1 && a[0] == c.name || a.len() == 1 && c.name.starts_with('[') { format!("connect {}", c.name) } else { format!("connect {} -> {}", c.name, a.join(", ")) }
            })
            .collect();
        v.extend(self.listens.iter().map(|l| format!("listen {}", l.name)));
        v
    }
}

impl CapabilityProvider for NetProvider {
    fn interface(&self) -> &Interface {
        &self.itf
    }

    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn Capability> {
        Box::new(NetCap {
            connects: Arc::clone(&self.connects),
            listens: Arc::clone(&self.listens),
            conns_made: Arc::clone(&self.conns_made),
            bytes_moved: Arc::clone(&self.bytes_moved),
            conns: HandleTable::new(MAX_CONNS, ctx.seed ^ 0x636f_6e00),
            lis: HandleTable::new(MAX_LISTENERS, ctx.seed ^ 0x6c69_7300),
            ops: 0,
            bytes: 0,
            fuel: 0,
        })
    }
}

/// An open connection and the bytes of its last `recv`.
struct Conn {
    stream: TcpStream,
    last: Vec<u8>,
}

struct Lis {
    l: TcpListener,
    grant: usize,
}

struct NetCap {
    connects: Arc<Vec<Connect>>,
    listens: Arc<Vec<Listen>>,
    conns_made: Arc<AtomicU64>,
    bytes_moved: Arc<AtomicU64>,
    conns: HandleTable<Conn>,
    lis: HandleTable<Lis>,
    ops: u32,
    bytes: u64,
    fuel: u64,
}

impl Drop for NetCap {
    fn drop(&mut self) {
        // free the listen grants this instance still holds
        let held: Vec<usize> = self.lis.iter().map(|(_, l)| l.grant).collect();
        for g in held {
            *self.listens[g].taken.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = false;
        }
    }
}

fn st(n: i32) -> HostError {
    HostError::Status(n)
}

fn arg_i32(args: &[Value], i: usize) -> Result<i32, HostError> {
    match args.get(i) {
        Some(Value::I32(v)) => Ok(*v),
        _ => Err(HostError::Trap("net: expected i32 argument".to_string())),
    }
}

fn arg_bytes(args: &[Value], i: usize) -> Result<&[u8], HostError> {
    match args.get(i) {
        Some(Value::Bytes(b)) => Ok(b),
        _ => Err(HostError::Trap("net: expected bytes argument".to_string())),
    }
}

fn timeout_of(args: &[Value], i: usize) -> Result<Duration, HostError> {
    let t = arg_i32(args, i)?;
    if !(1..=MAX_TIMEOUT_MS).contains(&t) {
        return Err(st(BAD_ARG));
    }
    Ok(Duration::from_millis(t as u64))
}

fn map_io(e: &std::io::Error) -> HostError {
    use std::io::ErrorKind::{BrokenPipe, ConnectionAborted, ConnectionRefused, ConnectionReset, NotConnected, TimedOut, UnexpectedEof, WouldBlock};
    st(match e.kind() {
        WouldBlock | TimedOut => TIMED_OUT,
        ConnectionRefused => REFUSED,
        BrokenPipe | ConnectionAborted | ConnectionReset | NotConnected | UnexpectedEof => CLOSED,
        _ => IO,
    })
}

impl NetCap {
    fn op(&mut self) -> Result<(), HostError> {
        self.ops += 1;
        self.fuel = self.fuel.saturating_add(OP_FUEL);
        if self.ops > MAX_OPS_PER_TURN {
            return Err(st(LIMIT));
        }
        Ok(())
    }

    fn moved(&mut self, n: usize) -> Result<(), HostError> {
        self.bytes = self.bytes.saturating_add(n as u64);
        let total = self.bytes_moved.fetch_add(n as u64, Ordering::Relaxed).saturating_add(n as u64);
        if self.bytes > MAX_BYTES_PER_TURN || total > MAX_BYTES_PER_RUN {
            return Err(st(LIMIT));
        }
        Ok(())
    }

    /// Whether `n` more bytes fit in the budgets, without counting them: checked BEFORE a read, so a
    /// refusal never comes after bytes were taken off the socket.
    fn room_for(&self, n: usize) -> Result<(), HostError> {
        if self.bytes.saturating_add(n as u64) > MAX_BYTES_PER_TURN || self.bytes_moved.load(Ordering::Relaxed).saturating_add(n as u64) > MAX_BYTES_PER_RUN {
            return Err(st(LIMIT));
        }
        Ok(())
    }

    fn new_conn(&self) -> Result<(), HostError> {
        if self.conns_made.fetch_add(1, Ordering::Relaxed) >= MAX_CONNS_PER_RUN {
            return Err(st(LIMIT));
        }
        Ok(())
    }

    fn connect(&mut self, index: i32, timeout: Duration) -> Result<TcpStream, HostError> {
        let g = usize::try_from(index).ok().and_then(|i| self.connects.get(i)).ok_or_else(|| st(BAD_ARG))?;
        if self.conns.len() >= MAX_CONNS {
            return Err(st(LIMIT));
        }
        self.new_conn()?;
        let deadline = Instant::now() + timeout;
        let mut last = st(REFUSED);
        for a in &g.addrs {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(st(TIMED_OUT));
            }
            match TcpStream::connect_timeout(a, left) {
                Ok(s) => {
                    // the other end must be an address from the start-up resolution
                    match s.peer_addr() {
                        Ok(p) if g.addrs.contains(&norm(p)) => {
                            let _ = s.set_nodelay(true);
                            return Ok(s);
                        }
                        _ => last = st(REFUSED),
                    }
                }
                Err(e) => last = map_io(&e),
            }
        }
        Err(last)
    }

    fn accept(&mut self, handle: u32, timeout: Duration) -> Result<TcpStream, HostError> {
        let l = self.lis.get(handle).ok_or(HostError::Denied)?;
        if self.conns.len() >= MAX_CONNS {
            return Err(st(LIMIT));
        }
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let fd = l.l.as_fd();
            let mut fds = [rustix::event::PollFd::new(&fd, rustix::event::PollFlags::IN)];
            let ts = rustix::event::Timespec { tv_sec: i64::try_from(left.as_secs()).unwrap_or(i64::MAX), tv_nsec: i64::from(left.subsec_nanos()) };
            match rustix::event::poll(&mut fds, Some(&ts)) {
                Ok(0) => return Err(st(TIMED_OUT)),
                Ok(_) => {}
                Err(rustix::io::Errno::INTR) => continue,
                Err(_) => return Err(st(IO)),
            }
            match l.l.accept() {
                Ok((s, _peer)) => {
                    let _ = s.set_nonblocking(false);
                    let _ = s.set_nodelay(true);
                    self.new_conn()?;
                    return Ok(s);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::Interrupted => {
                    if Instant::now() >= deadline {
                        return Err(st(TIMED_OUT));
                    }
                }
                // the peer gave up between poll and accept: wait for the next one
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionAborted => {}
                Err(e) => return Err(map_io(&e)),
            }
        }
    }
}

impl Capability for NetCap {
    fn begin_turn(&mut self) {
        self.ops = 0;
        self.bytes = 0;
    }

    fn take_fuel_cost(&mut self) -> u64 {
        std::mem::take(&mut self.fuel)
    }

    fn call(&mut self, func: &IdlFn, args: &[Value]) -> Result<Option<Value>, HostError> {
        let name = func.name.as_str();
        match name {
            "connect_count" => return Ok(Some(Value::I32(self.connects.len() as i32))),
            "listen_count" => return Ok(Some(Value::I32(self.listens.len() as i32))),
            "connect_name" => {
                let g = usize::try_from(arg_i32(args, 0)?).ok().and_then(|i| self.connects.get(i)).ok_or_else(|| st(BAD_ARG))?;
                return Ok(Some(Value::Str(g.name.clone())));
            }
            "listen_name" => {
                let g = usize::try_from(arg_i32(args, 0)?).ok().and_then(|i| self.listens.get(i)).ok_or_else(|| st(BAD_ARG))?;
                return Ok(Some(Value::Str(g.name.clone())));
            }
            _ => {}
        }
        self.op()?;
        let h = arg_i32(args, 0)?;
        match name {
            "connect" => {
                let t = timeout_of(args, 1)?;
                let s = self.connect(h, t)?;
                Ok(Some(Value::I32(self.conns.insert(Conn { stream: s, last: Vec::new() }).ok_or_else(|| st(LIMIT))? as i32)))
            }
            "listen" => {
                let g = usize::try_from(h).ok().filter(|i| *i < self.listens.len()).ok_or_else(|| st(BAD_ARG))?;
                if self.lis.len() >= MAX_LISTENERS {
                    return Err(st(LIMIT));
                }
                let grant = &self.listens[g];
                let mut taken = grant.taken.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if *taken {
                    return Err(st(LIMIT));
                }
                let l = TcpListener::bind(grant.addr).map_err(|e| map_io(&e))?;
                l.set_nonblocking(true).map_err(|e| map_io(&e))?;
                *taken = true;
                drop(taken);
                Ok(Some(Value::I32(self.lis.insert(Lis { l, grant: g }).ok_or_else(|| st(LIMIT))? as i32)))
            }
            "local_port" => {
                let l = self.lis.get(h as u32).ok_or(HostError::Denied)?;
                let p = l.l.local_addr().map_err(|e| map_io(&e))?.port();
                Ok(Some(Value::I32(i32::from(p))))
            }
            "accept" => {
                let t = timeout_of(args, 1)?;
                let s = self.accept(h as u32, t)?;
                Ok(Some(Value::I32(self.conns.insert(Conn { stream: s, last: Vec::new() }).ok_or_else(|| st(LIMIT))? as i32)))
            }
            "recv" => {
                let max = arg_i32(args, 1)?;
                let t = timeout_of(args, 2)?;
                let max = usize::try_from(max).ok().filter(|m| (1..=MAX_CHUNK).contains(m)).ok_or_else(|| st(BAD_ARG))?;
                self.room_for(max)?;
                let c = self.conns.get_mut(h as u32).ok_or(HostError::Denied)?;
                c.stream.set_read_timeout(Some(t)).map_err(|e| map_io(&e))?;
                let mut buf = vec![0u8; max];
                let n = loop {
                    match c.stream.read(&mut buf) {
                        Ok(n) => break n,
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(e) => return Err(map_io(&e)),
                    }
                };
                buf.truncate(n);
                c.last = buf;
                // cannot fail: `room_for(max)` held and `n <= max`
                self.moved(n)?;
                Ok(Some(Value::I32(n as i32)))
            }
            "chunk" => {
                let c = self.conns.get(h as u32).ok_or(HostError::Denied)?;
                Ok(Some(Value::Bytes(c.last.clone())))
            }
            "write" => {
                let data = arg_bytes(args, 1)?;
                let t = timeout_of(args, 2)?;
                if data.len() > MAX_CHUNK {
                    return Err(st(BAD_ARG));
                }
                self.moved(data.len())?;
                let s = &mut self.conns.get_mut(h as u32).ok_or(HostError::Denied)?.stream;
                let deadline = Instant::now() + t;
                let mut rest = data;
                while !rest.is_empty() {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Err(st(TIMED_OUT));
                    }
                    s.set_write_timeout(Some(left)).map_err(|e| map_io(&e))?;
                    match s.write(rest) {
                        Ok(0) => return Err(st(CLOSED)),
                        Ok(n) => rest = &rest[n..],
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(e) => return Err(map_io(&e)),
                    }
                }
                Ok(None)
            }
            "close" => {
                self.conns.remove(h as u32).ok_or(HostError::Denied)?;
                Ok(None)
            }
            "close_listener" => {
                let l = self.lis.remove(h as u32).ok_or(HostError::Denied)?;
                let grant = l.grant;
                // close the socket first, then let the grant be taken again
                drop(l);
                *self.listens[grant].taken.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = false;
                Ok(None)
            }
            other => Err(HostError::Trap(format!("net: unexpected call `{other}`"))),
        }
    }
}
