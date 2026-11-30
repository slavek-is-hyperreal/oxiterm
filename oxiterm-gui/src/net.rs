//! WebSocket thin-client transport. Socket I/O lives on its own thread; the window thread only
//! polls a channel and is woken through a callback (an `EventLoopProxy` in the real app).

use std::net::TcpStream;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::JoinHandle;
use std::time::Duration;

use oxiterm_renderer::render::display_list::DisplayList;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Error as WsError, Message, WebSocket};

use crate::proto::{self, ServerMsg};

/// What the network thread reports.
#[derive(Debug)]
pub enum NetEvent {
    /// A new display list (only the newest matters; older ones are dropped by [`Connection::poll`]).
    Frame(Box<DisplayList>),
    /// The server ended the session or the socket closed. No further events follow.
    Closed(String),
}

/// A live connection.
pub struct Connection {
    tx: Sender<Vec<u8>>,
    rx: Receiver<NetEvent>,
    thread: Option<JoinHandle<()>>,
}

/// `ws://host:port` and `wss://...` URLs: a bare authority gets the `/ws` path, `page` goes into the
/// query like the browser client does.
pub fn endpoint(url: &str, page: Option<&str>) -> Result<String, String> {
    let mut u = url::Url::parse(url).map_err(|e| format!("bad --connect URL: {e}"))?;
    if !matches!(u.scheme(), "ws" | "wss") {
        return Err(format!("--connect needs a ws:// or wss:// URL, got {}://", u.scheme()));
    }
    if u.path() == "/" || u.path().is_empty() {
        u.set_path("/ws");
    }
    if let Some(p) = page {
        u.query_pairs_mut().append_pair("page", p);
    }
    Ok(u.to_string())
}

fn set_timeout(ws: &mut WebSocket<MaybeTlsStream<TcpStream>>, d: Duration) {
    match ws.get_mut() {
        MaybeTlsStream::Plain(s) => {
            let _ = s.set_read_timeout(Some(d));
            let _ = s.set_nodelay(true);
        }
        #[cfg(feature = "tls")]
        MaybeTlsStream::Rustls(s) => {
            let _ = s.sock.set_read_timeout(Some(d));
            let _ = s.sock.set_nodelay(true);
        }
        _ => {}
    }
}

impl Connection {
    /// Connects (blocking) and starts the I/O thread. `handshake` messages are sent first, in
    /// order; `wake` is called after every event pushed to the channel.
    pub fn connect(
        url: &str,
        handshake: Vec<Vec<u8>>,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Self, String> {
        let (mut ws, _resp) = tungstenite::connect(url).map_err(|e| format!("connect {url}: {e}"))?;
        set_timeout(&mut ws, Duration::from_millis(8));
        for m in handshake {
            ws.send(Message::Binary(m)).map_err(|e| format!("handshake: {e}"))?;
        }
        let (tx, out_rx) = mpsc::channel::<Vec<u8>>();
        let (ev_tx, rx) = mpsc::channel::<NetEvent>();
        let thread = std::thread::Builder::new()
            .name("oxiterm-gui-net".into())
            .spawn(move || {
                let reason = run(&mut ws, &out_rx, &ev_tx, &wake);
                let _ = ev_tx.send(NetEvent::Closed(reason));
                wake();
                let _ = ws.close(None);
            })
            .map_err(|e| format!("thread: {e}"))?;
        Ok(Self { tx, rx, thread: Some(thread) })
    }

    /// Queues a message for the server.
    pub fn send(&self, msg: Vec<u8>) {
        let _ = self.tx.send(msg);
    }

    /// Everything that arrived since the last call; only the newest frame is kept.
    pub fn poll(&self) -> Vec<NetEvent> {
        let mut frame: Option<NetEvent> = None;
        let mut out = Vec::new();
        loop {
            match self.rx.try_recv() {
                Ok(NetEvent::Frame(f)) => frame = Some(NetEvent::Frame(f)),
                Ok(closed) => {
                    out.push(closed);
                }
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }
        if let Some(f) = frame {
            out.insert(0, f);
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

fn run(
    ws: &mut WebSocket<MaybeTlsStream<TcpStream>>,
    out_rx: &Receiver<Vec<u8>>,
    ev_tx: &Sender<NetEvent>,
    wake: &impl Fn(),
) -> String {
    loop {
        loop {
            match out_rx.try_recv() {
                Ok(m) => {
                    if let Err(e) = ws.send(Message::Binary(m)) {
                        return format!("send: {e}");
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return "client closed".into(),
            }
        }
        match ws.read() {
            Ok(Message::Binary(b)) => match proto::parse_server(&b) {
                Ok(ServerMsg::List(l)) => {
                    if ev_tx.send(NetEvent::Frame(l)).is_err() {
                        return "window closed".into();
                    }
                    wake();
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
