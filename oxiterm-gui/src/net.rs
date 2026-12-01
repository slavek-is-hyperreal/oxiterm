//! WebSocket thin-client transport. All socket I/O (connect, upgrade, reads, writes) lives on its
//! own thread, so a silent or hostile server cannot block the window thread. The window thread
//! polls a single "latest" slot and is woken through a callback (an `EventLoopProxy` in the real
//! app).
//!
//! Hostile-server bounds: connect and upgrade have a timeout, writes have a timeout (a server that
//! stops reading ends the session), the outgoing queue is bounded, a WebSocket message is capped
//! at the inflate budget, and at most ONE decoded frame is ever held (the newest).

use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use oxiterm_renderer::render::display_list::DisplayList;
use tungstenite::client::IntoClientRequest;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Error as WsError, HandshakeError, Message, WebSocket};

use crate::proto::{self, ServerMsg, MAX_INFLATED};

/// TCP connect timeout, and the budget for the whole TLS + upgrade exchange.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
/// A write that makes no progress this long ends the session (the server stopped reading).
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// Outgoing messages queued for the net thread; further input is dropped while it is full.
pub const OUT_QUEUE: usize = 256;

/// What the network thread reports.
#[derive(Debug)]
pub enum NetEvent {
    /// The newest display list (older ones were dropped before they were ever decoded twice).
    Frame(Box<DisplayList>),
    /// The server ended the session or the socket closed. No further events follow.
    Closed(String),
}

#[derive(Default)]
struct Slot {
    frame: Option<Box<DisplayList>>,
    token: Option<String>,
    closed: Option<String>,
}

struct Shared {
    slot: Mutex<Slot>,
    /// A wake is already in flight (coalesces wakes so a flood cannot queue unbounded events).
    woke: AtomicBool,
}

/// A live connection.
pub struct Connection {
    tx: SyncSender<Vec<u8>>,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

/// `ws://host:port` and `wss://...` URLs: a bare authority gets the `/ws` path, `page` goes into the
/// query like the browser client does. Credentials in the URL (`user:pass@`) are dropped.
pub fn endpoint(url: &str, page: Option<&str>) -> Result<String, String> {
    let mut u = url::Url::parse(url).map_err(|e| format!("bad --connect URL: {e}"))?;
    if !matches!(u.scheme(), "ws" | "wss") {
        return Err(format!("--connect needs a ws:// or wss:// URL, got {}://", u.scheme()));
    }
    if u.host_str().is_none() {
        return Err("--connect URL has no host".into());
    }
    let _ = u.set_username("");
    let _ = u.set_password(None);
    if u.path() == "/" || u.path().is_empty() {
        u.set_path("/ws");
    }
    if let Some(p) = page {
        u.query_pairs_mut().append_pair("page", p);
    }
    Ok(u.to_string())
}

type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

fn sock(ws: &mut Ws) -> Option<&TcpStream> {
    match ws.get_ref() {
        MaybeTlsStream::Plain(s) => Some(s),
        #[cfg(feature = "tls")]
        MaybeTlsStream::Rustls(s) => Some(&s.sock),
        _ => None,
    }
}

fn config() -> WebSocketConfig {
    WebSocketConfig {
        max_message_size: Some(MAX_INFLATED),
        max_frame_size: Some(MAX_INFLATED),
        ..WebSocketConfig::default()
    }
}

#[cfg(feature = "tls")]
fn install_crypto() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    // Explicit provider: with several providers linked (feature unification) rustls refuses to
    // pick one and panics. An already installed default is fine.
    ONCE.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

fn open(url: &str, handshake: &[Vec<u8>]) -> Result<Ws, String> {
    let parsed = url::Url::parse(url).map_err(|e| format!("bad URL: {e}"))?;
    let shown = crate::token::redacted(&parsed);
    let host = parsed.host_str().ok_or("URL has no host")?.to_string();
    let port = parsed.port_or_known_default().ok_or("URL has no port")?;
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let addrs = (host.as_str(), port).to_socket_addrs().map_err(|e| format!("resolve {shown}: {e}"))?;
    let mut last = format!("connect {shown}: no address");
    let mut stream = None;
    for a in addrs {
        let left = deadline.saturating_duration_since(Instant::now()).max(Duration::from_millis(50));
        match TcpStream::connect_timeout(&a, left) {
            Ok(s) => {
                stream = Some(s);
                break;
            }
            Err(e) => last = format!("connect {shown}: {e}"),
        }
    }
    let stream = stream.ok_or(last)?;
    let _ = stream.set_nodelay(true);
    let left = deadline.saturating_duration_since(Instant::now()).max(Duration::from_millis(50));
    let _ = stream.set_read_timeout(Some(left));
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
    #[cfg(feature = "tls")]
    install_crypto();
    let request = url.into_client_request().map_err(|e| format!("request {shown}: {e}"))?;
    let mut ws = match tungstenite::client_tls_with_config(request, stream, Some(config()), None) {
        Ok((ws, _resp)) => ws,
        Err(HandshakeError::Interrupted(_)) => return Err(format!("connect {shown}: handshake timed out")),
        Err(HandshakeError::Failure(WsError::Io(e)))
            if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) =>
        {
            return Err(format!("connect {shown}: handshake timed out"))
        }
        Err(HandshakeError::Failure(e)) => return Err(format!("connect {shown}: {e}")),
    };
    if let Some(s) = sock(&mut ws) {
        let _ = s.set_read_timeout(Some(Duration::from_millis(8)));
        let _ = s.set_write_timeout(Some(WRITE_TIMEOUT));
    }
    for m in handshake {
        ws.send(Message::Binary(m.clone())).map_err(|e| format!("handshake: {e}"))?;
    }
    Ok(ws)
}

impl Connection {
    /// Connects (blocking, but bounded by [`CONNECT_TIMEOUT`] for TCP and again for TLS plus the
    /// upgrade), sends `handshake` in order and starts the I/O thread. Call it off the window
    /// thread (the app does). `wake` is called after events are stored.
    #[allow(clippy::needless_pass_by_value)] // the signature is used by tests and callers
    pub fn connect(
        url: &str,
        handshake: Vec<Vec<u8>>,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Self, String> {
        let parsed = url::Url::parse(url).map_err(|e| format!("bad URL: {e}"))?;
        if !matches!(parsed.scheme(), "ws" | "wss") || parsed.host_str().is_none() {
            return Err(format!("not a ws:// or wss:// URL: {}", crate::token::redacted(&parsed)));
        }
        let mut ws = open(url, &handshake)?;
        let (tx, out_rx) = mpsc::sync_channel::<Vec<u8>>(OUT_QUEUE);
        let shared = Arc::new(Shared { slot: Mutex::new(Slot::default()), woke: AtomicBool::new(false) });
        let sh = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("oxiterm-gui-net".into())
            .spawn(move || {
                let notify = |sh: &Shared| {
                    if !sh.woke.swap(true, Ordering::AcqRel) {
                        wake();
                    }
                };
                let reason = run(&mut ws, &out_rx, &sh, &notify);
                let _ = ws.close(None);
                sh.slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner).closed = Some(reason);
                notify(&sh);
            })
            .map_err(|e| format!("thread: {e}"))?;
        Ok(Self { tx, shared, thread: Some(thread) })
    }

    /// Queues a message for the server; dropped when the bounded queue is full.
    pub fn send(&self, msg: Vec<u8>) {
        if let Err(TrySendError::Full(_)) = self.tx.try_send(msg) {}
    }

    /// The app token the server issued (or, empty, revoked) with `0x35` since the last call.
    pub fn take_token(&self) -> Option<String> {
        self.shared.slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner).token.take()
    }

    /// What arrived since the last call: the newest frame, then the end of the session.
    pub fn poll(&self) -> Vec<NetEvent> {
        self.shared.woke.store(false, Ordering::Release);
        let mut slot = self.shared.slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut out = Vec::new();
        if let Some(f) = slot.frame.take() {
            out.push(NetEvent::Frame(f));
        }
        if let Some(c) = slot.closed.take() {
            out.push(NetEvent::Closed(c));
        }
        out
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        // Dropping `tx` ends the thread's loop; do not block the window thread on a dead server.
        let _ = self.thread.take();
    }
}

fn run(ws: &mut Ws, out_rx: &Receiver<Vec<u8>>, sh: &Shared, notify: &impl Fn(&Shared)) -> String {
    loop {
        loop {
            match out_rx.try_recv() {
                Ok(m) => match ws.send(Message::Binary(m)) {
                    Ok(()) => {}
                    Err(WsError::Io(e))
                        if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) =>
                    {
                        return "write timeout: the server stopped reading".into();
                    }
                    Err(e) => return format!("send: {e}"),
                },
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return "client closed".into(),
            }
        }
        match ws.read() {
            Ok(Message::Binary(b)) => match proto::parse_server(&b) {
                Ok(ServerMsg::List(l)) => {
                    sh.slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner).frame = Some(l);
                    notify(sh);
                }
                Ok(ServerMsg::Token(t)) => {
                    sh.slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner).token = Some(t);
                    notify(sh);
                }
                Ok(ServerMsg::Gone(code)) => return format!("server ended the session (0xFF {code})"),
                Ok(ServerMsg::Ignored) => {}
                Err(e) => return e,
            },
            Ok(Message::Close(_)) => return "server closed the connection".into(),
            Ok(_) => {}
            Err(WsError::Io(e))
                if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(WsError::ConnectionClosed | WsError::AlreadyClosed) => {
                return "connection closed".into();
            }
            Err(e) => return format!("read: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_adds_ws_path_and_page() {
        assert_eq!(endpoint("ws://127.0.0.1:9", None).unwrap(), "ws://127.0.0.1:9/ws");
        assert_eq!(
            endpoint("wss://h.example/ws", Some("demos/counter.thtml")).unwrap(),
            "wss://h.example/ws?page=demos%2Fcounter.thtml"
        );
        assert!(endpoint("http://x", None).is_err());
    }
}
