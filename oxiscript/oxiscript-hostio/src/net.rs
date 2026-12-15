//! `host:net@1`: TCP to and from addresses the operator granted (stage 8.IO, slice 2).
//!
//! The program never supplies a host, an address or a port: it picks a grant by index. So:
//! * there is no program-triggered name lookup (a lookup would leak data);
//! * a grant that is a NAME is resolved once, at start, and only those addresses are used for the
//!   rest of the run (DNS rebinding cannot re-point it); after `connect` the peer address is
//!   checked against them again;
//! * a listener binds exactly the granted IP and port.

use oxiscript_abi::idl::{self, IdlFn, Interface};
use oxiscript_runtime::capability::{CallbackEvent, Capability, CapabilityProvider, HostError, InstanceCtx, Value};
use oxiscript_runtime::caps::asyncop::{OpGauge, OpLimits, OpResult, Ops};
use oxiscript_runtime::HandleTable;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::os::fd::{AsFd, OwnedFd};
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
/// Awaitable operations in flight at once, per instance (`*_async`, stage 8.4a step A4).
pub const MAX_ASYNC_OPS: usize = 32;
/// Connections parked between `detach` and the child's `adopted` (stage 8.4 G3, D-64), at most, per run.
pub const MAX_PARKED: usize = 64;
const OP_FUEL: u64 = 300;
/// Fuel for every byte moved (read or written), on every connection.
const BYTE_FUEL: u64 = 1;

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

/// What kind of non-public address `ip` is, or `None` for an ordinary global address.
fn address_class(ip: IpAddr) -> Option<&'static str> {
    match ip {
        IpAddr::V4(v) if v.is_unspecified() => Some("unspecified (connects to this machine)"),
        IpAddr::V4(v) if v.is_multicast() || v.is_broadcast() => Some("multicast or broadcast"),
        IpAddr::V4(v) if v.is_loopback() => Some("this machine (loopback)"),
        IpAddr::V4(v) if v.is_private() || v.is_link_local() || v.octets()[0] == 100 && (v.octets()[1] & 0xc0) == 64 => Some("a private or link-local address"),
        IpAddr::V6(v) if v.is_unspecified() => Some("unspecified (connects to this machine)"),
        IpAddr::V6(v) if v.is_multicast() => Some("multicast or broadcast"),
        IpAddr::V6(v) if v.is_loopback() => Some("this machine (loopback)"),
        IpAddr::V6(v) if (v.segments()[0] & 0xfe00) == 0xfc00 || (v.segments()[0] & 0xffc0) == 0xfe80 => Some("a private or link-local address"),
        _ => None,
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

/// A connection taken out of one capability and parked for a child isolate: single-use, unguessable ticket.
struct Parked {
    ticket: i32,
    /// The capability instance that detached it: its tickets are closed with it.
    owner: u64,
    conn: Conn,
}

/// The tickets of one run, shared by the root's provider and the views of its children.
#[derive(Default)]
struct Pool {
    parked: Mutex<Vec<Parked>>,
    owners: AtomicU64,
    tickets: AtomicU64,
}

impl Pool {
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Parked>> {
        self.parked.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A fresh ticket: 31 bits, never 0, not parked now, from a mix of the instance seed and a counter, so a
    /// program cannot count its way to another capability's ticket.
    fn new_ticket(&self, seed: u64, parked: &[Parked]) -> i32 {
        loop {
            let n = self.tickets.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
            let mut z = seed ^ n.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^= z >> 31;
            let t = (z & 0x7fff_ffff) as i32;
            if t != 0 && !parked.iter().any(|p| p.ticket == t) {
                return t;
            }
        }
    }
}

pub struct NetProvider {
    itf: Interface,
    /// The tickets of connections moved into children (shared by the views children get).
    pool: Arc<Pool>,
    /// A child's view holds exactly one moved connection and no grant (see `claim_moved`).
    moved_in: Arc<Mutex<Option<Conn>>>,
    connects: Arc<Vec<Connect>>,
    listens: Arc<Vec<Listen>>,
    conns_made: Arc<AtomicU64>,
    bytes_moved: Arc<AtomicU64>,
    warnings: Vec<String>,
    gauge: Arc<OpGauge>,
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
            // The answer of a lookup comes from whoever runs the name's DNS: a public name that leads
            // to this machine or the local network is worth a line (BA-IO2-09). A literal that is
            // not a destination at all is reported even when typed.
            let literal = hp.host.parse::<IpAddr>().is_ok();
            let localhost = hp.host.eq_ignore_ascii_case("localhost") || hp.host.to_ascii_lowercase().ends_with(".localhost");
            for a in &addrs {
                match address_class(a.ip()) {
                    Some(what @ ("unspecified (connects to this machine)" | "multicast or broadcast")) => warnings.push(format!("--allow-net={spec}: {} is {what}", a.ip())),
                    Some("this machine (loopback)") if localhost => {}
                    Some(what) if !literal => warnings.push(format!("--allow-net={spec}: `{}` resolved to {}, which is {what}", hp.host, a.ip())),
                    _ => {}
                }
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
        Ok(NetProvider {
            itf,
            pool: Arc::new(Pool::default()),
            moved_in: Arc::new(Mutex::new(None)),
            connects: Arc::new(cs),
            listens: Arc::new(ls),
            conns_made: Arc::new(AtomicU64::new(0)),
            bytes_moved: Arc::new(AtomicU64::new(0)),
            warnings,
            gauge: Arc::new(OpGauge::default()),
        })
    }

    /// Operations of the `*_async` calls in flight (`oxi run` hands it to `TimerControl::watch`, so its
    /// loop keeps pumping while a connection waits).
    pub fn gauge(&self) -> Arc<OpGauge> {
        Arc::clone(&self.gauge)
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

    /// The provider of a child isolate that was handed the connection parked under `ticket` (D-64): it has no
    /// connect and no listen grant (`connect_count` and `listen_count` are 0), shares the byte and connection
    /// counters of this run, and holds the one connection, which the child reads with `adopted`.
    fn claim_moved(&self, ticket: i32) -> Option<Arc<dyn CapabilityProvider>> {
        let conn = {
            let mut p = self.pool.lock();
            let i = p.iter().position(|x| x.ticket == ticket)?;
            p.remove(i).conn
        };
        Some(Arc::new(NetProvider {
            itf: self.itf.clone(),
            pool: Arc::clone(&self.pool),
            moved_in: Arc::new(Mutex::new(Some(conn))),
            connects: Arc::new(Vec::new()),
            listens: Arc::new(Vec::new()),
            conns_made: Arc::clone(&self.conns_made),
            bytes_moved: Arc::clone(&self.bytes_moved),
            warnings: Vec::new(),
            gauge: Arc::clone(&self.gauge),
        }))
    }

    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn Capability> {
        let mut aops = Ops::new(OpLimits { max_ops: MAX_ASYNC_OPS, ..OpLimits::default() }, LIMIT, ctx.seed ^ 0x6f70_6e00);
        aops.set_gauge(Arc::clone(&self.gauge));
        let mut conns = HandleTable::new(MAX_CONNS, ctx.seed ^ 0x636f_6e00);
        let adopted = self.moved_in.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take().and_then(|c| conns.insert(c));
        Box::new(NetCap {
            pool: Arc::clone(&self.pool),
            owner: self.pool.owners.fetch_add(1, Ordering::Relaxed),
            seed: ctx.seed,
            adopted,
            aops,
            connects: Arc::clone(&self.connects),
            listens: Arc::clone(&self.listens),
            conns_made: Arc::clone(&self.conns_made),
            bytes_moved: Arc::clone(&self.bytes_moved),
            conns,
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
    /// Made by `connect` (true) or by `accept` (false). The call, byte and connection budgets
    /// protect the hosts the program connects to; a listener's connections are bounded by fuel,
    /// the live-connection limit and the timeouts, so a peer cannot use up a budget that stops a
    /// server (BA-IO2-01).
    outgoing: bool,
}

struct Lis {
    l: TcpListener,
    grant: usize,
}

struct NetCap {
    pool: Arc<Pool>,
    /// This instance's number in the pool (its parked tickets are closed when it drops).
    owner: u64,
    seed: u64,
    /// The handle of the connection moved into this instance, until `adopted` took it.
    adopted: Option<u32>,
    connects: Arc<Vec<Connect>>,
    listens: Arc<Vec<Listen>>,
    conns_made: Arc<AtomicU64>,
    bytes_moved: Arc<AtomicU64>,
    conns: HandleTable<Conn>,
    lis: HandleTable<Lis>,
    ops: u32,
    bytes: u64,
    fuel: u64,
    /// The awaitable operations (`connect_begin`, `accept_begin`, `recv_begin`, `write_begin`).
    aops: Ops<NetOp>,
}

/// What one awaitable operation is doing. Polled, never blocking: the host asks `take_events` between
/// turns, and an operation that cannot finish yet stays as it is. Dropping it stops the OS work (a
/// half-made connection is closed, nothing more is read or written).
enum NetOp {
    Connect { addrs: Vec<SocketAddr>, next: usize, trying: Option<OwnedFd>, deadline: Instant, last: i32, reserved: Option<u32> },
    Accept { listener: u32, deadline: Instant, reserved: Option<u32> },
    Recv { conn: u32, max: usize, deadline: Instant },
    Write { conn: u32, data: Vec<u8>, sent: usize, deadline: Instant },
    /// Placeholder while a step runs.
    Busy,
}

impl NetOp {
    fn conn(&self) -> Option<u32> {
        match self {
            NetOp::Recv { conn, .. } | NetOp::Write { conn, .. } => Some(*conn),
            _ => None,
        }
    }

    fn reserved(&self) -> Option<u32> {
        match self {
            NetOp::Connect { reserved, .. } | NetOp::Accept { reserved, .. } => *reserved,
            _ => None,
        }
    }
}

impl Drop for NetCap {
    fn drop(&mut self) {
        // connections this instance parked and nobody took are closed with it
        self.pool.lock().retain(|p| p.owner != self.owner);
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

fn io_status(e: &std::io::Error) -> i32 {
    use std::io::ErrorKind::{BrokenPipe, ConnectionAborted, ConnectionRefused, ConnectionReset, NotConnected, TimedOut, UnexpectedEof, WouldBlock};
    match e.kind() {
        WouldBlock | TimedOut => TIMED_OUT,
        ConnectionRefused => REFUSED,
        BrokenPipe | ConnectionAborted | ConnectionReset | NotConnected | UnexpectedEof => CLOSED,
        _ => IO,
    }
}

fn map_io(e: &std::io::Error) -> HostError {
    st(io_status(e))
}

impl NetCap {
    /// One budgeted call: charged fuel and counted against the per-turn call limit.
    fn op(&mut self) -> Result<(), HostError> {
        self.ops += 1;
        self.fuel = self.fuel.saturating_add(OP_FUEL);
        if self.ops > MAX_OPS_PER_TURN {
            return Err(st(LIMIT));
        }
        Ok(())
    }

    /// Whether a call on handle `h` counts against the budgets: everything except calls on a
    /// listener and on an accepted connection (those are charged fuel only, see `Conn::outgoing`).
    /// An unknown handle is budgeted, so junk calls still hit the per-turn limit.
    fn budgeted(&self, name: &str, h: i32) -> bool {
        match name {
            "accept" | "accept_begin" | "local_port" => self.lis.get(h as u32).is_none(),
            "recv" | "recv_begin" | "chunk" | "write" | "write_begin" => self.conns.get(h as u32).is_none_or(|c| c.outgoing),
            _ => true,
        }
    }

    /// Counts `n` bytes moved: fuel always, the budgets only on an outgoing connection.
    fn moved(&mut self, n: usize, outgoing: bool) -> Result<(), HostError> {
        self.fuel = self.fuel.saturating_add(BYTE_FUEL.saturating_mul(n as u64));
        if !outgoing {
            return Ok(());
        }
        self.bytes = self.bytes.saturating_add(n as u64);
        let total = self.bytes_moved.fetch_add(n as u64, Ordering::Relaxed).saturating_add(n as u64);
        if self.bytes > MAX_BYTES_PER_TURN || total > MAX_BYTES_PER_RUN {
            return Err(st(LIMIT));
        }
        Ok(())
    }

    /// Whether `n` more bytes fit in the budgets, without counting them: checked BEFORE a read, so a
    /// refusal never comes after bytes were taken off the socket.
    fn room_for(&self, n: usize, outgoing: bool) -> Result<(), HostError> {
        if outgoing && (self.bytes.saturating_add(n as u64) > MAX_BYTES_PER_TURN || self.bytes_moved.load(Ordering::Relaxed).saturating_add(n as u64) > MAX_BYTES_PER_RUN) {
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

/// The result a step of an awaitable operation ends with, and the connection it made (if any).
type Finished = (OpResult, Option<u32>);

#[allow(clippy::unnecessary_wraps)] // every caller returns it as the `step` result
fn finished(status: i32) -> Option<Finished> {
    Some((OpResult::err(status), None))
}

impl NetCap {
    /// `detach`: takes the connection out of this instance and parks it under a fresh ticket. Refused (20) while
    /// an awaitable `recv` or `write` of the connection is in flight (the operation would lose its stream), or
    /// when the pool is full; a bad handle is `Denied`. The caller loses the handle: affine.
    fn detach(&mut self, h: i32) -> Result<Option<Value>, HostError> {
        self.fuel = self.fuel.saturating_add(OP_FUEL);
        let h = h as u32;
        if self.conns.get(h).is_none() {
            return Err(HostError::Denied);
        }
        if self.busy(h, false) || self.busy(h, true) {
            return Err(st(LIMIT));
        }
        let mut pool = self.pool.lock();
        if pool.len() >= MAX_PARKED {
            return Err(st(LIMIT));
        }
        let mut conn = self.conns.remove(h).ok_or(HostError::Denied)?;
        conn.last = Vec::new();
        let ticket = self.pool.new_ticket(self.seed ^ self.owner, &pool);
        pool.push(Parked { ticket, owner: self.owner, conn });
        Ok(Some(Value::I32(ticket)))
    }

    /// Whether a connection has an awaitable `recv` (`write == false`) or `write` that has not been
    /// delivered yet: a blocking call of the same kind is refused meanwhile, so `chunk` and the byte
    /// stream have one reader and one writer at a time.
    fn busy(&self, conn: u32, write: bool) -> bool {
        self.aops.iter_meta().any(|(_, m)| match m {
            NetOp::Recv { conn: c, .. } => !write && *c == conn,
            NetOp::Write { conn: c, .. } => write && *c == conn,
            _ => false,
        })
    }

    /// `connect_begin`, `accept_begin`, `recv_begin`, `write_begin`: validates like the blocking call,
    /// reserves what it needs and starts the operation. The closure `cb` (last argument) is consumed
    /// whatever happens: on an error it is queued for release before the error is returned.
    fn begin_async(&mut self, name: &str, args: &[Value]) -> Result<Option<Value>, HostError> {
        let cb = u32::try_from(arg_i32(args, args.len().saturating_sub(1))?).unwrap_or(0);
        match self.start_op(name, args) {
            Ok(meta) => {
                let h = self.aops.begin(cb, meta)?;
                Ok(Some(Value::I32(h as i32)))
            }
            Err(e) => self.aops.refuse(cb, e),
        }
    }

    fn start_op(&mut self, name: &str, args: &[Value]) -> Result<NetOp, HostError> {
        let h = arg_i32(args, 0)?;
        let now = Instant::now();
        if !self.aops.has_room() {
            return Err(st(LIMIT));
        }
        // connections an unfinished `connect_begin` / `accept_begin` will make count as open
        let incoming = self.aops.iter_meta().filter(|(_, m)| matches!(m, NetOp::Connect { .. } | NetOp::Accept { .. })).count();
        match name {
            "connect_begin" => {
                let t = timeout_of(args, 1)?;
                let g = usize::try_from(h).ok().and_then(|i| self.connects.get(i)).ok_or_else(|| st(BAD_ARG))?;
                if self.conns.len() + incoming >= MAX_CONNS {
                    return Err(st(LIMIT));
                }
                let addrs = g.addrs.clone();
                self.new_conn()?;
                Ok(NetOp::Connect { addrs, next: 0, trying: None, deadline: now + t, last: REFUSED, reserved: None })
            }
            "accept_begin" => {
                let t = timeout_of(args, 1)?;
                self.lis.get(h as u32).ok_or(HostError::Denied)?;
                if self.conns.len() + incoming >= MAX_CONNS {
                    return Err(st(LIMIT));
                }
                // one accept at a time per listener
                if self.aops.iter_meta().any(|(_, m)| matches!(m, NetOp::Accept { listener, .. } if *listener == h as u32)) {
                    return Err(st(LIMIT));
                }
                Ok(NetOp::Accept { listener: h as u32, deadline: now + t, reserved: None })
            }
            "recv_begin" => {
                let max = arg_i32(args, 1)?;
                let t = timeout_of(args, 2)?;
                let max = usize::try_from(max).ok().filter(|m| (1..=MAX_CHUNK).contains(m)).ok_or_else(|| st(BAD_ARG))?;
                let outgoing = self.conns.get(h as u32).ok_or(HostError::Denied)?.outgoing;
                if self.busy(h as u32, false) {
                    return Err(st(LIMIT));
                }
                self.room_for(max, outgoing)?;
                Ok(NetOp::Recv { conn: h as u32, max, deadline: now + t })
            }
            "write_begin" => {
                let data = arg_bytes(args, 1)?;
                let t = timeout_of(args, 2)?;
                if data.len() > MAX_CHUNK {
                    return Err(st(BAD_ARG));
                }
                let outgoing = self.conns.get(h as u32).ok_or(HostError::Denied)?.outgoing;
                if self.busy(h as u32, true) {
                    return Err(st(LIMIT));
                }
                self.moved(data.len(), outgoing)?;
                Ok(NetOp::Write { conn: h as u32, data: data.to_vec(), sent: 0, deadline: now + t })
            }
            other => Err(HostError::Trap(format!("net: unexpected call `{other}`"))),
        }
    }

    /// `close` / `close_listener` while operations wait on the handle: they end with "closed" (19), once,
    /// so a task awaiting a connection somebody else closed wakes up instead of waiting for ever.
    fn end_ops_on(&mut self, handle: u32, listener: bool) {
        let hit: Vec<u32> = self
            .aops
            .running_handles()
            .into_iter()
            .filter(|h| match self.aops.meta(*h) {
                Some(NetOp::Accept { listener: l, .. }) => listener && *l == handle,
                Some(m) => !listener && m.conn() == Some(handle),
                None => false,
            })
            .collect();
        for h in hit {
            self.aops.complete(h, OpResult::err(CLOSED));
        }
    }

    /// Gives every running operation one non-blocking step; the ones that end are completed (their `Done`
    /// event is produced by `ready_events`, in creation order).
    fn poll_ops(&mut self) {
        for h in self.aops.running_handles() {
            let Some(slot) = self.aops.meta_mut(h) else { continue };
            let mut op = std::mem::replace(slot, NetOp::Busy);
            let done = self.step(&mut op);
            let reserved = done.as_ref().and_then(|d| d.1);
            if let Some(slot) = self.aops.meta_mut(h) {
                *slot = op;
                if let (Some(r), NetOp::Connect { reserved, .. } | NetOp::Accept { reserved, .. }) = (reserved, &mut *slot) {
                    *reserved = Some(r);
                }
            }
            if let Some((res, _)) = done {
                self.aops.complete(h, res);
            }
        }
    }

    /// A connection that came from `connect` / `accept`: into the table, or "limit" when it filled up.
    fn adopt(&mut self, s: TcpStream, outgoing: bool) -> Option<Finished> {
        let _ = s.set_nonblocking(false);
        let _ = s.set_nodelay(true);
        match self.conns.insert(Conn { stream: s, last: Vec::new(), outgoing }) {
            Some(c) => Some((OpResult::ok(c as i32), Some(c))),
            None => finished(LIMIT),
        }
    }

    /// One step of one operation: `None` while it still waits, the result when it ended.
    fn step(&mut self, op: &mut NetOp) -> Option<Finished> {
        match op {
            NetOp::Busy => None,
            NetOp::Accept { listener, deadline, .. } => {
                let Some(l) = self.lis.get(*listener) else { return finished(CLOSED) };
                match l.l.accept() {
                    Ok((s, _peer)) => self.adopt(s, false),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::Interrupted || e.kind() == std::io::ErrorKind::ConnectionAborted => {
                        if Instant::now() >= *deadline {
                            finished(TIMED_OUT)
                        } else {
                            None
                        }
                    }
                    Err(e) => finished(io_status(&e)),
                }
            }
            NetOp::Recv { conn, max, deadline } => {
                let Some(outgoing) = self.conns.get(*conn).map(|c| c.outgoing) else { return finished(CLOSED) };
                // checked BEFORE the read, so a refusal never comes after bytes left the socket
                if self.room_for(*max, outgoing).is_err() {
                    return finished(LIMIT);
                }
                let c = self.conns.get_mut(*conn)?;
                let mut buf = vec![0u8; *max];
                let _ = c.stream.set_nonblocking(true);
                let r = c.stream.read(&mut buf);
                let _ = c.stream.set_nonblocking(false);
                match r {
                    Ok(n) => {
                        buf.truncate(n);
                        c.last = buf;
                        // cannot fail: `room_for(max)` held and `n <= max`
                        let _ = self.moved(n, outgoing);
                        Some((OpResult::ok(n as i32), None))
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::Interrupted => {
                        if Instant::now() >= *deadline {
                            finished(TIMED_OUT)
                        } else {
                            None
                        }
                    }
                    Err(e) => finished(io_status(&e)),
                }
            }
            NetOp::Write { conn, data, sent, deadline } => {
                let Some(c) = self.conns.get_mut(*conn) else { return finished(CLOSED) };
                let cut = |c: &mut Conn, sent: usize, status: i32| {
                    // part of the data went out: the stream is cut mid-message, so it is shut down and the
                    // answer is "closed" (BA-IO2-03), as for the blocking `write`
                    if sent > 0 {
                        let _ = c.stream.shutdown(std::net::Shutdown::Both);
                        finished(CLOSED)
                    } else {
                        finished(status)
                    }
                };
                loop {
                    if *sent == data.len() {
                        return Some((OpResult::ok(0), None));
                    }
                    let _ = c.stream.set_nonblocking(true);
                    let r = c.stream.write(&data[*sent..]);
                    let _ = c.stream.set_nonblocking(false);
                    match r {
                        Ok(0) => return cut(c, *sent, CLOSED),
                        Ok(n) => *sent += n,
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            return if Instant::now() >= *deadline { cut(c, *sent, TIMED_OUT) } else { None };
                        }
                        Err(e) => return cut(c, *sent, io_status(&e)),
                    }
                }
            }
            NetOp::Connect { addrs, next, trying, deadline, last, .. } => loop {
                if trying.is_none() {
                    let Some(a) = addrs.get(*next) else { return finished(*last) };
                    *next += 1;
                    match start_connect(a) {
                        Ok(fd) => *trying = Some(fd),
                        Err(code) => *last = code,
                    }
                    continue;
                }
                let fd = trying.as_ref().expect("checked");
                let mut fds = [rustix::event::PollFd::new(fd, rustix::event::PollFlags::OUT)];
                let zero = rustix::event::Timespec { tv_sec: 0, tv_nsec: 0 };
                match rustix::event::poll(&mut fds, Some(&zero)) {
                    Ok(0) | Err(rustix::io::Errno::INTR) => {
                        return if Instant::now() >= *deadline { finished(TIMED_OUT) } else { None };
                    }
                    Ok(_) => {}
                    Err(_) => {
                        *last = IO;
                        *trying = None;
                        continue;
                    }
                }
                let fd = trying.take().expect("checked");
                match rustix::net::sockopt::socket_error(&fd) {
                    Ok(Ok(())) => {
                        let s = TcpStream::from(fd);
                        // the other end must be an address from the start-up resolution
                        match s.peer_addr() {
                            Ok(p) if addrs.contains(&norm(p)) => return self.adopt(s, true),
                            _ => *last = REFUSED,
                        }
                    }
                    Ok(Err(errno)) => *last = io_status(&std::io::Error::from(errno)),
                    Err(_) => *last = IO,
                }
            },
        }
    }
}

/// Starts a non-blocking connect to `a`: the socket, still connecting (or already connected).
fn start_connect(a: &SocketAddr) -> Result<OwnedFd, i32> {
    use rustix::net::{AddressFamily, SocketFlags, SocketType};
    let family = if a.is_ipv4() { AddressFamily::INET } else { AddressFamily::INET6 };
    let fd = rustix::net::socket_with(family, SocketType::STREAM, SocketFlags::NONBLOCK | SocketFlags::CLOEXEC, None).map_err(|_| IO)?;
    match rustix::net::connect(&fd, a) {
        Ok(()) | Err(rustix::io::Errno::INPROGRESS | rustix::io::Errno::INTR) => Ok(fd),
        Err(e) => Err(io_status(&std::io::Error::from(e))),
    }
}

impl Capability for NetCap {
    fn has_external_pending(&self) -> bool {
        self.aops.undelivered()
    }

    fn begin_turn(&mut self) {
        self.ops = 0;
        self.bytes = 0;
    }

    fn take_fuel_cost(&mut self) -> u64 {
        std::mem::take(&mut self.fuel)
    }

    fn take_events(&mut self, max: usize) -> Vec<CallbackEvent> {
        self.poll_ops();
        self.aops.ready_events(max)
    }

    fn is_event_valid(&mut self, ev: &CallbackEvent) -> bool {
        self.aops.commit(ev)
    }

    fn take_releases(&mut self, max: usize) -> Vec<u32> {
        self.aops.take_releases(max)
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
            "adopted" => {
                self.fuel = self.fuel.saturating_add(OP_FUEL);
                return match self.adopted.take() {
                    Some(h) if self.conns.get(h).is_some() => Ok(Some(Value::I32(h as i32))),
                    _ => Err(HostError::Denied),
                };
            }
            "listen_name" => {
                let g = usize::try_from(arg_i32(args, 0)?).ok().and_then(|i| self.listens.get(i)).ok_or_else(|| st(BAD_ARG))?;
                return Ok(Some(Value::Str(g.name.clone())));
            }
            _ => {}
        }
        let h = arg_i32(args, 0)?;
        if name == "detach" {
            return self.detach(h);
        }
        if name == "discard" {
            self.fuel = self.fuel.saturating_add(OP_FUEL);
            let mut p = self.pool.lock();
            let i = p.iter().position(|x| x.ticket == h && x.owner == self.owner).ok_or(HostError::Denied)?;
            p.remove(i);
            return Ok(None);
        }
        // freeing is never refused (a program at its budget must still be able to close), and
        // calls on a listener or an accepted connection are charged fuel only (BA-IO2-01)
        if matches!(name, "close" | "close_listener" | "op_cancel") || !self.budgeted(name, h) {
            self.fuel = self.fuel.saturating_add(OP_FUEL);
        } else {
            self.op()?;
        }
        match name {
            "connect_begin" | "accept_begin" | "recv_begin" | "write_begin" => self.begin_async(name, args),
            "op_cancel" => {
                if let Some(op) = self.aops.cancel(h as u32)? {
                    // the operation is abandoned: a connection it had already made is closed, and its
                    // sockets and half-made connection drop with it
                    if let Some(c) = op.reserved() {
                        self.conns.remove(c);
                    }
                }
                Ok(None)
            }
            "connect" => {
                let t = timeout_of(args, 1)?;
                let s = self.connect(h, t)?;
                Ok(Some(Value::I32(self.conns.insert(Conn { stream: s, last: Vec::new(), outgoing: true }).ok_or_else(|| st(LIMIT))? as i32)))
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
                Ok(Some(Value::I32(self.conns.insert(Conn { stream: s, last: Vec::new(), outgoing: false }).ok_or_else(|| st(LIMIT))? as i32)))
            }
            "recv" => {
                let max = arg_i32(args, 1)?;
                let t = timeout_of(args, 2)?;
                let max = usize::try_from(max).ok().filter(|m| (1..=MAX_CHUNK).contains(m)).ok_or_else(|| st(BAD_ARG))?;
                let outgoing = self.conns.get(h as u32).ok_or(HostError::Denied)?.outgoing;
                if self.busy(h as u32, false) {
                    return Err(st(LIMIT));
                }
                self.room_for(max, outgoing)?;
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
                self.moved(n, outgoing)?;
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
                let outgoing = self.conns.get(h as u32).ok_or(HostError::Denied)?.outgoing;
                if self.busy(h as u32, true) {
                    return Err(st(LIMIT));
                }
                self.moved(data.len(), outgoing)?;
                let s = &mut self.conns.get_mut(h as u32).ok_or(HostError::Denied)?.stream;
                let deadline = Instant::now() + t;
                let mut rest = data;
                let r = loop {
                    if rest.is_empty() {
                        break Ok(None);
                    }
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        break Err(st(TIMED_OUT));
                    }
                    if let Err(e) = s.set_write_timeout(Some(left)) {
                        break Err(map_io(&e));
                    }
                    match s.write(rest) {
                        Ok(0) => break Err(st(CLOSED)),
                        Ok(n) => rest = &rest[n..],
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(e) => break Err(map_io(&e)),
                    }
                };
                // Part of the data went out and the rest did not: the stream is now cut mid-message,
                // and a program that retries would send the first part twice. "A timeout changes
                // nothing" can no longer hold, so the connection is shut down and the answer is
                // "closed" (BA-IO2-03).
                if r.is_err() && rest.len() < data.len() {
                    let _ = s.shutdown(std::net::Shutdown::Both);
                    return Err(st(CLOSED));
                }
                r
            }
            "close" => {
                self.conns.remove(h as u32).ok_or(HostError::Denied)?;
                self.end_ops_on(h as u32, false);
                Ok(None)
            }
            "close_listener" => {
                let l = self.lis.remove(h as u32).ok_or(HostError::Denied)?;
                self.end_ops_on(h as u32, true);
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
