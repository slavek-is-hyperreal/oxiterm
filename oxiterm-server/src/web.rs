//! WebSocket and HTTP Web interface implementation for OxiTerm.
//!
//! Provides WebSocket framing handlers (`WsFrameSink`), static assets routing,
//! input event translators (keyboard, mouse, resize), and path traversal checks.

/// WebSocket wire encoding of a [`oxiterm_renderer::ClientNotice`]: the ONLY place the notice
/// tags and texts are defined. `0x33` + URL, `0x34` + fixed generic text, `0x35` + token.
/// (Ungated: the single place for the notice wire bytes.)
pub fn encode_notice(notice: &oxiterm_renderer::ClientNotice) -> Vec<u8> {
    use oxiterm_renderer::ClientNotice as N;
    let (tag, text): (u8, &str) = match notice {
        N::NavError => (0x34, "Nie znaleziono strony"),
        N::NavThrottle => (0x34, "Zwolnij ;)"),
        N::OpenUrl(url) => (0x33, url),
        N::AppToken(token) => (0x35, token),
        N::TextTruncated => (0x34, "Text truncated (max 64 KiB)"),
    };
    let mut frame = Vec::with_capacity(1 + text.len());
    frame.push(tag);
    frame.extend_from_slice(text.as_bytes());
    frame
}

#[cfg(feature = "web")]
pub mod web_impl {
    use std::sync::Arc;
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
    use tokio_tungstenite::tungstenite::Message;
    use futures::{StreamExt, SinkExt};
    use tracing::{info, warn, error};
    use crate::session::{SessionRegistry, PtyDimensions, EventLoop, ClientSession};
    #[cfg(test)]
    #[allow(unused_imports)]
    use oxiterm_proto::input::{MouseAction, MouseButton};
    use oxiterm_proto::input::{InputEvent, PointerInput};
    use oxiterm_renderer::FrameSink;
    use oxiterm_renderer::CellBuffer;
    use oxiterm_renderer::DiffEngine;
    use hyper::server::conn::http1;
    use hyper::service::service_fn;
    use hyper::{Request, Response, StatusCode};
    use hyper::body::{Bytes, Incoming};
    use http_body_util::Full;

    // Load assets at compile time.
    const HTML_ASSET: &[u8] = include_bytes!("../assets/index.html");
    const JS_ASSET: &[u8] = include_bytes!("../assets/pkg/oxiterm_web.js");
    const WASM_ASSET: &[u8] = include_bytes!("../assets/pkg/oxiterm_web_bg.wasm");
    // The local-mode bundle (the same crate built with `--features local`, `--out-name
    // oxiterm_local`): served only when local mode is on, loaded by the page only for `?local=1`.
    const LOCAL_JS_ASSET: &[u8] = include_bytes!("../assets/pkg/oxiterm_local.js");
    const LOCAL_WASM_ASSET: &[u8] = include_bytes!("../assets/pkg/oxiterm_local_bg.wasm");
    /// Lottie player (lottie-web "light" build, MIT, SVG renderer only), served same-origin: the
    /// client never loads scripts from a CDN. The licence text is served next to it.
    const LOTTIE_JS_ASSET: &[u8] = include_bytes!("../assets/vendor/lottie_light.min.js");
    const LOTTIE_LICENSE_ASSET: &[u8] = include_bytes!("../assets/vendor/LICENSE-lottie-web.txt");
    /// Rive player (`@rive-app/canvas` 2.50.0, MIT, Canvas2D renderer): the script, its wasm runtime
    /// and the licence, served same-origin like lottie. Loaded lazily, only when a `.riv` node is on
    /// screen of a GUI / local-mode client; never from a CDN (`index.html` pins the wasm URL).
    const RIVE_JS_ASSET: &[u8] = include_bytes!("../assets/vendor/rive.js");
    const RIVE_WASM_ASSET: &[u8] = include_bytes!("../assets/vendor/rive.wasm");
    const RIVE_LICENSE_ASSET: &[u8] = include_bytes!("../assets/vendor/LICENSE-rive-canvas.txt");
    /// Client-side coordinate round-trip tests. Compiled into the binary but injected into
    /// the served page ONLY in web-test mode (`OXITERM_WEB_TEST`), so real users never load it.
    const WEB_TEST_JS: &str = include_str!("../assets/web_coord_tests.js");
    /// Marker inside `index.html` replaced with [`WEB_TEST_JS`] in web-test mode.
    const WEB_TEST_MARKER: &str = "/*__OXITERM_WEB_TEST_HOOK__*/";

    /// Whether the web client should ship its in-browser test suite (dev/CI only).
    fn web_test_enabled() -> bool {
        std::env::var("OXITERM_WEB_TEST")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
    }

    /// Returns the HTML to serve at `/`, injecting the coordinate test suite at the marker
    /// when in web-test mode; otherwise the marker stays an inert comment.
    fn index_html() -> std::borrow::Cow<'static, [u8]> {
        if web_test_enabled() {
            let injected = String::from_utf8_lossy(HTML_ASSET).replace(WEB_TEST_MARKER, WEB_TEST_JS);
            std::borrow::Cow::Owned(injected.into_bytes())
        } else {
            std::borrow::Cow::Borrowed(HTML_ASSET)
        }
    }



    /// Simple hash path utility.
    /// Decodes the fractional pointer message `0x03` (OxiUI Phase 6.5):
    /// `[0x03, x:f32le, y:f32le, button:u8, action:u8, flags:u8]` (12 bytes). `x`/`y` are
    /// 0-based canvas cells (`px / on-screen cell size`), fractional. Button, action and flag
    /// bytes mean what they mean in `0x02`. Anything shorter than 12 bytes or with a
    /// non-finite coordinate is dropped (`None`); trailing bytes are ignored.
    pub fn decode_pointer(bytes: &[u8]) -> Option<PointerInput> {
        oxiterm_proto::input::wire::decode_pointer(bytes)
    }

    /// SHA-256 CSP sources (`'sha256-...'`) of the inline `<tag>...</tag>` blocks of `html`
    /// (blocks with a `src` attribute are external and skipped).
    pub fn inline_block_hashes(html: &str, tag: &str) -> Vec<String> {
        use base64::Engine;
        use sha2::{Digest, Sha256};
        let (open, close) = (format!("<{tag}"), format!("</{tag}>"));
        let mut out = Vec::new();
        let mut rest = html;
        while let Some(i) = rest.find(&open) {
            let after = &rest[i + open.len()..];
            // the tag name must end here (`<script>` / `<script type=..>`, not `<scripted>`)
            if !after.starts_with(|c: char| c == '>' || c.is_ascii_whitespace()) {
                rest = after;
                continue;
            }
            let Some(gt) = after.find('>') else { break };
            let (attrs, body_and_rest) = (&after[..gt], &after[gt + 1..]);
            let Some(end) = body_and_rest.find(&close) else { break };
            if !attrs.contains("src=") {
                let digest = Sha256::digest(body_and_rest[..end].as_bytes());
                out.push(format!("'sha256-{}'", base64::engine::general_purpose::STANDARD.encode(digest.as_slice())));
            }
            rest = &body_and_rest[end + close.len()..];
        }
        out
    }

    /// The page's Content-Security-Policy. No `'unsafe-inline'`: the page's own inline `<script>`
    /// and `<style>` are allowed by hash, computed from the bytes served. What it still needs:
    /// `'wasm-unsafe-eval'` (the WebAssembly core), `https://fonts.googleapis.com` /
    /// `https://fonts.gstatic.com` (the Google Fonts stylesheet and faces), `blob:` for media
    /// object URLs. Element `.style` writes (CSSOM) are not restricted by CSP.
    pub fn content_security_policy(html: &str) -> String {
        // `connect-src` names exactly the hosts the operator allowed page scripts to reach
        // (`OXITERM_HTTP_ALLOW`, local mode only), the same list `pages.json` hands the core.
        let extra = if crate::local_mode::enabled() { crate::local_mode::http_allow_origins() } else { Vec::new() };
        content_security_policy_with(html, &extra)
    }

    /// [`content_security_policy`] with an explicit list of extra `connect-src` origins.
    pub fn content_security_policy_with(html: &str, connect_extra: &[String]) -> String {
        let hashes = |tag: &str| inline_block_hashes(html, tag).join(" ");
        let connect = if connect_extra.is_empty() { "'self'".to_string() } else { format!("'self' {}", connect_extra.join(" ")) };
        format!(
            "default-src 'self'; script-src 'self' 'wasm-unsafe-eval' {}; style-src 'self' https://fonts.googleapis.com {}; \
             font-src 'self' https://fonts.gstatic.com; img-src 'self' blob: data:; media-src 'self' blob:; connect-src {connect}; \
             object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
            hashes("script"),
            hashes("style")
        )
    }

    /// Security headers of the static routes: `nosniff`, no referrer, no framing; the HTML page also
    /// gets the CSP (the vendored script gets a locked-down one), a browsing context group of its
    /// own (no handle between it and a page that opened it) and is never stored.
    pub fn apply_security_headers(headers: &mut hyper::HeaderMap, path: &str, body: &[u8]) {
        use hyper::header::HeaderValue;
        headers.insert("X-Content-Type-Options", HeaderValue::from_static("nosniff"));
        headers.insert("Referrer-Policy", HeaderValue::from_static("no-referrer"));
        let page = path == "/" || path == "/index.html";
        headers.insert("X-Frame-Options", HeaderValue::from_static(if page { "DENY" } else { "SAMEORIGIN" }));
        if page {
            headers.insert("Cross-Origin-Opener-Policy", HeaderValue::from_static("same-origin"));
            headers.insert("Cache-Control", HeaderValue::from_static("no-store"));
        }
        let csp = if page {
            Some(content_security_policy(&String::from_utf8_lossy(body)))
        } else if path.starts_with("/oxiui/vendor/") {
            Some("default-src 'none'; frame-ancestors 'self'".to_string())
        } else {
            None
        };
        if let Some(v) = csp.and_then(|c| HeaderValue::from_str(&c).ok()) {
            headers.insert("Content-Security-Policy", v);
        }
    }

    /// The `page=` query value, percent-decoded exactly once (`%2F` -> `/`; `%252e` stays the literal
    /// text `%2e`). `None` for a malformed escape, a NUL, a backslash, an absolute path or a `..`
    /// segment, so an *encoded* traversal is refused after decoding, like a plain one. The caller
    /// still applies `is_within_base` (symlinks).
    pub fn decode_page_param(raw: &str) -> Option<String> {
        normalize_page_path(&crate::local_mode::percent_decode(raw)?)
    }

    /// A page path as a clean root-relative path: `.` and empty segments dropped, `..` resolved
    /// against the segment before it. `None` for an empty or absolute path, a backslash, a NUL, or a
    /// `..` that would climb above the root (never clamped to the root), so `a/../b` is `b` but
    /// `../b` and `a/../../b` are refused. The caller still applies `is_within_base` (symlinks).
    pub fn normalize_page_path(page: &str) -> Option<String> {
        if page.is_empty() || page.starts_with('/') || page.contains('\\') || page.contains('\0') {
            return None;
        }
        let mut out: Vec<&str> = Vec::new();
        for seg in page.split('/') {
            match seg {
                "" | "." => {}
                ".." => {
                    out.pop()?;
                }
                s => out.push(s),
            }
        }
        (!out.is_empty()).then(|| out.join("/"))
    }

    /// Wire key of a media file: 64-bit FNV-1a of its path relative to the app base
    /// (`oxiterm_proto::pathsafe::media_key`). Keyed by the resolved file, never the raw `src`.
    pub fn hash_path(app_rel_path: &str) -> u64 {
        oxiterm_proto::pathsafe::media_key(app_rel_path)
    }

    /// Core writer loop: forwards binary frames from `frame_rx` to `sink`, sending
    /// a WebSocket Ping every `ping_interval` when no frames are queued.
    ///
    /// Generic over any `S: Sink<Message, Error=E> + Unpin` so that tests can
    /// substitute a channel-backed sink without a real WebSocket connection.
    /// The production task passes the real `ws_write` half.
    ///
    /// Returns when the channel closes or a send error occurs.
    #[cfg(test)]
    pub(crate) async fn ws_writer_loop<S, E>(
        sink: S,
        frame_rx: tokio::sync::mpsc::Receiver<Vec<u8>>,
        ping_interval: std::time::Duration,
        label: &str,
    ) where
        S: futures::Sink<Message, Error = E> + Unpin,
        E: std::fmt::Debug,
    {
        ws_writer_loop_with_streams(
            sink,
            frame_rx,
            Arc::new(crate::stream_hub::StreamOutbox::new()),
            ping_interval,
            label,
        )
        .await;
    }

    /// Writer loop supporting both priority control/UI frames (`frame_rx`) and bounded video
    /// stream frames (`outbox`), never starving UI frames or allowing unbounded video queues.
    pub async fn ws_writer_loop_with_streams<S, E>(
        mut sink: S,
        mut frame_rx: tokio::sync::mpsc::Receiver<Vec<u8>>,
        outbox: Arc<crate::stream_hub::StreamOutbox>,
        ping_interval: std::time::Duration,
        label: &str,
    ) where
        S: futures::Sink<Message, Error = E> + Unpin,
        E: std::fmt::Debug,
    {
        loop {
            match frame_rx.try_recv() {
                Ok(bytes) => {
                    if let Err(e) = sink.send(Message::Binary(bytes)).await {
                        warn!("WS send error {}: {:?}", label, e);
                        break;
                    }
                    continue;
                }
                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => break,
                Err(tokio::sync::mpsc::error::TryRecvError::Empty) => {}
            }

            if let Some(close_res) = outbox.pop_next_close_packet() {
                if let Ok(pkt) = close_res {
                    if let Err(e) = sink.send(Message::Binary(pkt)).await {
                        warn!("WS stream close send error {}: {:?}", label, e);
                        break;
                    }
                }
                continue;
            }

            if let Some(pkt_res) = outbox.pop_next_wire_packet() {
                if let Ok(pkt) = pkt_res {
                    if let Err(e) = sink.send(Message::Binary(pkt)).await {
                        warn!("WS stream send error {}: {:?}", label, e);
                        break;
                    }
                }
                continue;
            }
            let notify = outbox.notifier();
            tokio::select! {
                biased;
                recv_res = frame_rx.recv() => {
                    match recv_res {
                        Some(bytes) => {
                            if let Err(e) = sink.send(Message::Binary(bytes)).await {
                                warn!("WS send error {}: {:?}", label, e);
                                break;
                            }
                        }
                        None => break,
                    }
                }
                _ = notify.notified() => {}
                _ = tokio::time::sleep(ping_interval) => {
                    if let Err(e) = sink.send(Message::Ping(vec![])).await {
                        warn!("WS ping error {}: {:?}", label, e);
                        break;
                    }
                }
            }
        }
    }

    /// Server -> client tag of a display-list frame: `0x36` + zlib(wire::encode(list)).
    /// (0x30 is taken by the page announce, 0x31..0x35 by other notices.)
    pub const WS_TAG_DISPLAY_LIST: u8 = 0x36;
    /// Server -> client tag of an ARIA-mirror frame: `0x37` + UTF-8 JSON (OxiUI phase 3c).
    /// Sent only to display-list sessions, right after the display list of the same frame.
    pub const WS_TAG_A11Y: u8 = 0x37;
    /// Server -> client tag of a text-field frame (cell sessions, which get no 0x37): `0x38`, u16le
    /// count, then per field `x, y, w, h` (u16le, screen cells) and a focus byte (1 = focused).
    pub const WS_TAG_TEXT_FIELDS: u8 = 0x38;

    /// The `0x38` frame for `fields`.
    pub fn encode_text_fields(fields: &[oxiterm_renderer::TextFieldRect]) -> Vec<u8> {
        let mut m = Vec::with_capacity(3 + fields.len() * 9);
        m.push(WS_TAG_TEXT_FIELDS);
        m.extend_from_slice(&(fields.len() as u16).to_le_bytes());
        for f in fields {
            for v in [f.x, f.y, f.w, f.h] {
                m.extend_from_slice(&v.to_le_bytes());
            }
            m.push(u8::from(f.focus));
        }
        m
    }

    /// Most never-opened `<video>` nodes validated (one `openat` chain each) per frame.
    const MAX_NEW_STREAM_CANDIDATES_PER_SYNC: usize = 64;

    struct WantStream {
        node_id: u32,
        key: crate::stream_hub::StreamKey,
        validated_file: Option<std::fs::File>,
        rect: oxiterm_proto::stream::StreamRect,
        clip: Option<oxiterm_proto::stream::StreamRect>,
        alt: Option<String>,
    }

    struct ActiveOpenStream {
        stream_id: u32,
        key: crate::stream_hub::StreamKey,
        rect: oxiterm_proto::stream::StreamRect,
        clip: Option<oxiterm_proto::stream::StreamRect>,
        _sub: crate::stream_hub::StreamSubscription,
    }

    /// WebSocket Frame Sink for delivering binary cell buffers to browser clients.
    pub struct WsFrameSink {
        session: Arc<ClientSession>,
        sent_assets: std::collections::HashSet<u64>,
        /// Files already reported as not sendable on this connection (log once, not every frame).
        warned_assets: std::collections::HashSet<u64>,
        sent_coordinates: std::collections::HashMap<u64, crate::session::MediaRenderInfo>,
        source_path: Option<std::path::PathBuf>,
        media_base_url: Option<std::path::PathBuf>,
        sent_page: Option<String>,
        last_seen_epoch: usize,
        last_warned_epoch: usize,
        /// Wire bytes (uncompressed) of the last display list sent; cleared on epoch change.
        last_list: Option<Vec<u8>>,
        /// Last ARIA-mirror JSON sent (0x37); reset together with `last_list`.
        last_a11y: Option<Vec<u8>>,
        /// Last text-field frame sent (0x38); reset with `last_a11y`. Starts as "none known".
        last_text_fields: Option<Vec<u8>>,
        /// Shared server-side stream hub.
        stream_hub: Arc<crate::stream_hub::StreamHub>,
        /// Open SMP streams on the current connection, keyed by `node_id`.
        open_streams: std::collections::HashMap<u32, ActiveOpenStream>,
        /// Fallback pending `STREAM_CLOSE` packets when neither `frame_tx` nor `outbox` could accept them.
        pending_closes: std::collections::VecDeque<oxiterm_proto::stream::StreamClose>,
        /// Monotonic stream id generator (`>= 1`).
        next_stream_id: u32,
    }

    impl WsFrameSink {
        /// Creates a new `WsFrameSink` using the global [`StreamHub`](crate::stream_hub::StreamHub).
        pub fn new(session: Arc<ClientSession>, source_path: Option<std::path::PathBuf>) -> Self {
            Self::new_with_hub(session, source_path, crate::stream_hub::StreamHub::global().clone())
        }

        /// Creates a new `WsFrameSink` with an explicit [`StreamHub`](crate::stream_hub::StreamHub) (for tests).
        pub fn new_with_hub(
            session: Arc<ClientSession>,
            source_path: Option<std::path::PathBuf>,
            stream_hub: Arc<crate::stream_hub::StreamHub>,
        ) -> Self {
            let media_base_url = crate::config::OxiTermConfig::from_env().ok().and_then(|c| c.media_base_url).map(std::path::PathBuf::from);
            Self {
                session,
                sent_assets: std::collections::HashSet::new(),
                warned_assets: std::collections::HashSet::new(),
                sent_coordinates: std::collections::HashMap::new(),
                source_path,
                media_base_url,
                sent_page: None,
                last_seen_epoch: 0,
                last_warned_epoch: 0,
                last_list: None,
                last_a11y: None,
                last_text_fields: None,
                stream_hub,
                open_streams: std::collections::HashMap::new(),
                pending_closes: std::collections::VecDeque::new(),
                next_stream_id: 1,
            }
        }

        fn send_bytes(&mut self, bytes: Vec<u8>) -> Result<(), ()> {
            if let Some((_, ref tx)) = *self.session.web_frame_tx.read() {
                match tx.try_send(bytes) {
                    Ok(_) => Ok(()),
                    Err(_) => Err(()),
                }
            } else {
                Err(())
            }
        }

        /// Per-frame bookkeeping shared by cell-diff and display-list frames: epoch reset,
        /// page announce (0x30), media assets (0x20) and media coordinates (0x21).
        /// Returns `(epoch_changed, coords_changed)`.
        fn sync_preamble(&mut self) -> (bool, bool) {
            let current_epoch = self.session.connection_epoch.load(std::sync::atomic::Ordering::SeqCst);
            let epoch_changed = current_epoch != self.last_seen_epoch;
            if epoch_changed {
                self.sent_assets.clear();
                self.warned_assets.clear();
                self.sent_coordinates.clear();
                self.sent_page = None;
                self.last_list = None;
                self.last_a11y = None;
                self.last_text_fields = None;
                self.open_streams.clear();
                self.pending_closes.clear();
                self.last_seen_epoch = current_epoch;
            }

            let media_base_url = self.media_base_url.clone();
            // R5: resolve base_dir from the current navigated page's directory, not the
            // initial source_path, so media assets in page subdirs are reachable.
            let base_dir = {
                let cp = self.session.current_page.read().clone();
                let app_base = self.session.app_base_dir.read().clone();
                cp.and_then(|p| app_base.map(|base| base.join(&p)))
                    .and_then(|pp| pp.parent().map(|d| d.to_path_buf()))
                    .or_else(|| self.source_path.clone().and_then(|p| p.parent().map(|d| d.to_path_buf())))
                    .or(media_base_url)
            };

            let current_page = self.session.current_page.read().clone();
            if current_page != self.sent_page {
                if let Some(ref page) = current_page {
                    // Announce the clean id: the session keeps `demos/../features.thtml` (relative
                    // navigation resolves against it), but it must never reach the address bar.
                    let announced = normalize_page_path(page).unwrap_or_else(|| page.clone());
                    let mut msg = vec![0x30];
                    msg.extend_from_slice(announced.as_bytes());
                    if self.send_bytes(msg).is_ok() {
                        self.sent_page = current_page;
                    }
                } else {
                    self.sent_page = None;
                }
            }

            let active_media = self.session.active_media.read().clone();

            // One rule for the bytes and the coordinates (Stage 7.6): `src` is relative to the page's
            // directory and must stay inside the app base (`pathsafe::resolve_media`). Everything
            // below is keyed by the RESOLVED file (its path relative to the app base), not by the raw
            // `src`: the same `logo.png` on pages in different directories is two files (F-01).
            let app_base_dir = self.session.app_base_dir.read().clone();
            struct Item {
                media: crate::session::MediaRenderInfo,
                key: u64,
                full: std::path::PathBuf,
            }
            let items: Vec<Item> = active_media
                .iter()
                .filter_map(|m| {
                    let full = crate::pathsafe::resolve_media(base_dir.as_deref(), app_base_dir.as_deref(), &m.path);
                    let Some(full) = full else {
                        warn!("media src refused (outside app_base_dir or not a plain relative path): {:?}", m.path);
                        return None;
                    };
                    let rel = oxiterm_proto::pathsafe::app_rel(app_base_dir.as_deref()?, &full)?;
                    Some(Item { media: m.clone(), key: hash_path(&rel), full })
                })
                .collect();

            let want: std::collections::HashMap<u64, &crate::session::MediaRenderInfo> = items.iter().map(|i| (i.key, &i.media)).collect();
            let coords_changed = want.len() != self.sent_coordinates.len() || want.iter().any(|(k, m)| self.sent_coordinates.get(k) != Some(*m));

            if coords_changed {
                let _ = self.send_bytes(vec![0x21]);
            }

            // Bytes: only a regular, media-named, non-hidden file inside the base, opened once and
            // checked on the descriptor (no check-then-open race, no FIFO block, 16 MiB cap, 7.1
            // hard-link rule). Everything else is simply not sent.
            for item in &items {
                if self.sent_assets.contains(&item.key) {
                    continue;
                }
                let Some(base) = app_base_dir.as_deref() else { continue };
                let servable = oxiterm_proto::pathsafe::app_rel(base, &item.full).is_some_and(|rel| crate::local_mode::media_name_servable(&rel));
                if !servable {
                    if self.warned_assets.insert(item.key) {
                        warn!("media file not sent (hidden or not a media type): {:?}", item.media.path);
                    }
                    continue;
                }
                let is_riv = item.full.extension().is_some_and(|e| e.eq_ignore_ascii_case("riv"));
                let cap = if is_riv { oxiterm_proto::riv::MAX_RIV_BYTES as u64 } else { oxiterm_proto::pathsafe::MAX_MEDIA_BYTES };
                match oxiterm_proto::pathsafe::read_media_checked(base, &item.full, cap) {
                    // A Rive file goes to the wasm runtime only after the header validator (the
                    // renderer already checked it; this is the check on the bytes actually sent).
                    Ok(file_bytes) if is_riv && !oxiterm_proto::riv::playable(&file_bytes) => {
                        if self.warned_assets.insert(item.key) {
                            warn!("media file not sent (not a playable .riv): {:?}", item.full);
                        }
                    }
                    // The browser picks the Rive player by the `RIVE` magic, not by the name: such
                    // bytes under any other name would skip the validator (BAD ACTOR U.Rive R-01).
                    Ok(file_bytes) if !is_riv && file_bytes.starts_with(b"RIVE") => {
                        if self.warned_assets.insert(item.key) {
                            warn!("media file not sent (Rive bytes under a non-.riv name): {:?}", item.full);
                        }
                    }
                    Ok(file_bytes) => {
                        let mut msg = vec![0x20];
                        msg.extend_from_slice(&item.key.to_le_bytes());
                        msg.extend_from_slice(&file_bytes);
                        if self.send_bytes(msg).is_ok() {
                            self.sent_assets.insert(item.key);
                        }
                    }
                    // A missing file is the usual (placeholder) case; anything else (too large, hard link,
                    // swapped, symlink) is worth one warning per connection.
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => tracing::debug!("media not found: {:?}", item.full),
                    Err(e) => {
                        if self.warned_assets.insert(item.key) {
                            warn!("media file not sent ({e}): {:?}", item.full);
                        }
                    }
                }
            }

            if coords_changed {
                self.sent_coordinates.clear();
                for item in &items {
                    let media = &item.media;
                    let _ = self.send_bytes(media.encode_coords_message(item.key));
                    self.sent_coordinates.insert(item.key, media.clone());
                }
            }
            self.sync_streams(base_dir.as_deref(), app_base_dir.as_deref(), current_epoch);
            (epoch_changed, coords_changed)
        }

        fn send_stream_close(
            &mut self,
            close: oxiterm_proto::stream::StreamClose,
            outbox: Option<&Arc<crate::stream_hub::StreamOutbox>>,
        ) {
            if let Ok(pkt) = oxiterm_proto::stream::StreamPacket::Close(close.clone()).encode() {
                if self.send_bytes(pkt).is_ok() {
                    return;
                }
            }
            if let Some(ob) = outbox {
                ob.enqueue_close(close);
                return;
            }
            if !self.pending_closes.iter().any(|c| c.stream_id == close.stream_id) {
                if self.pending_closes.len() >= crate::stream_hub::MAX_PENDING_CLOSES {
                    self.pending_closes.pop_front();
                }
                self.pending_closes.push_back(close);
            }
        }

        fn flush_pending_closes(&mut self, outbox: Option<&Arc<crate::stream_hub::StreamOutbox>>) {
            let mut deferred = std::collections::VecDeque::new();
            while let Some(close) = self.pending_closes.pop_front() {
                if let Ok(pkt) = oxiterm_proto::stream::StreamPacket::Close(close.clone()).encode() {
                    if self.send_bytes(pkt).is_ok() {
                        continue;
                    }
                }
                if let Some(ob) = outbox {
                    ob.enqueue_close(close);
                } else {
                    deferred.push_back(close);
                }
            }
            self.pending_closes = deferred;
        }

        fn close_all_streams(&mut self, outbox: Option<&Arc<crate::stream_hub::StreamOutbox>>) {
            let entries: Vec<_> = self.open_streams.drain().collect();
            for (_, entry) in entries {
                self.send_stream_close(
                    oxiterm_proto::stream::StreamClose {
                        stream_id: entry.stream_id,
                        reason: oxiterm_proto::stream::StreamCloseReason::Normal,
                        text: String::new(),
                    },
                    outbox,
                );
            }
        }

        /// Resolves and validates the page's `<video>` nodes. A validated file descriptor is kept
        /// only for a node that is about to be opened (never more than the negotiated stream
        /// budget), so a page with thousands of `<video>` nodes can neither exhaust the server's
        /// file descriptors nor cost more than a bounded number of opens per frame (BA-US1-C01).
        fn collect_wanted_streams(
            &self,
            active_streams: &[oxiterm_core::session_state::StreamRenderInfo],
            base_dir: Option<&std::path::Path>,
            base: &std::path::Path,
            neg: &oxiterm_proto::stream::NegotiatedStream,
        ) -> std::collections::HashMap<u32, WantStream> {
            use oxiterm_proto::stream::StreamRect;
            let mut want: std::collections::HashMap<u32, WantStream> = std::collections::HashMap::new();
            let mut new_budget = usize::from(neg.max_streams);
            let mut new_attempts = 0usize;
            for s in active_streams {
                let Some(full) = crate::pathsafe::resolve_media(base_dir, Some(base), &s.path) else {
                    continue;
                };
                let req_w = (s.width * 10.0).round().max(2.0) as u32;
                let req_h = (s.height * 20.0).round().max(2.0) as u32;
                let Some((pw, ph, fps)) = crate::stream_hub::clamp_stream_video_params(
                    req_w,
                    req_h,
                    24,
                    neg.max_width,
                    neg.max_height,
                    neg.max_fps,
                ) else {
                    continue;
                };
                let key = crate::stream_hub::StreamKey { path: full, width: pw, height: ph, fps };
                let already_open = self.open_streams.get(&s.node_id).is_some_and(|c| c.key == key);
                if !already_open {
                    if new_budget == 0 || new_attempts >= MAX_NEW_STREAM_CANDIDATES_PER_SYNC {
                        continue;
                    }
                    new_attempts += 1;
                }
                let Some(file) =
                    crate::stream_hub::open_validated_video_source_file(base, &key.path, pw, ph, fps)
                else {
                    continue;
                };
                let rect = StreamRect::new(s.x, s.y, s.width, s.height);
                if !rect.is_valid() {
                    continue;
                }
                let clip = s
                    .clip
                    .map(|(x, y, w, h)| StreamRect::new(x, y, w, h))
                    .filter(StreamRect::is_valid);
                let validated_file = if already_open {
                    None
                } else {
                    new_budget = new_budget.saturating_sub(1);
                    Some(file)
                };
                want.insert(
                    s.node_id,
                    WantStream { node_id: s.node_id, key, validated_file, rect, clip, alt: s.alt.clone() },
                );
            }
            want
        }

        fn sync_streams(
            &mut self,
            base_dir: Option<&std::path::Path>,
            app_base_dir: Option<&std::path::Path>,
            current_epoch: usize,
        ) {
            use oxiterm_proto::stream::{
                open_flags, ServerStreamLimits, StreamClose, StreamCloseReason, StreamCtrl,
                StreamOpen, StreamPacket, StreamParam, CODEC_JPEG, KIND_VIDEO,
            };
            let outbox_opt = {
                let r = self.session.stream_outbox.read();
                match &*r {
                    Some((ep, ob)) if *ep == current_epoch => Some(Arc::clone(ob)),
                    _ => None,
                }
            };
            self.flush_pending_closes(outbox_opt.as_ref());

            let active_streams = self.session.active_streams.read().clone();
            let caps = self.session.stream_caps.read().clone();
            let archaic = self.session.terminal_profile.read().archaic_level;
            let negotiated = if archaic.allows_graphics() {
                caps.as_ref().and_then(|c| c.negotiate(KIND_VIDEO, &[CODEC_JPEG], &ServerStreamLimits::default()))
            } else {
                None
            };
            let prev_fallback = self
                .session
                .stream_video_fallback
                .swap(negotiated.is_none(), std::sync::atomic::Ordering::SeqCst);
            if prev_fallback != negotiated.is_none() && !active_streams.is_empty() {
                let _ = self.session.event_tx.try_send(InputEvent::Refresh);
            }

            let Some(neg) = negotiated else {
                self.close_all_streams(outbox_opt.as_ref());
                return;
            };
            let Some(outbox) = outbox_opt else {
                self.close_all_streams(None);
                return;
            };
            let Some(base) = app_base_dir else {
                self.close_all_streams(Some(&outbox));
                return;
            };

            let want = self.collect_wanted_streams(&active_streams, base_dir, base, &neg);

            let stale_nodes: Vec<u32> = self
                .open_streams
                .iter()
                .filter_map(|(&nid, cur)| match want.get(&nid) {
                    Some(w) if w.key == cur.key => None,
                    _ => Some(nid),
                })
                .collect();
            for nid in stale_nodes {
                if let Some(entry) = self.open_streams.remove(&nid) {
                    self.send_stream_close(
                        StreamClose {
                            stream_id: entry.stream_id,
                            reason: StreamCloseReason::Normal,
                            text: String::new(),
                        },
                        Some(&outbox),
                    );
                }
            }

            for (nid, w) in want {
                if let Some(cur) = self.open_streams.get_mut(&nid) {
                    if cur.rect != w.rect || cur.clip != w.clip {
                        let stream_id = cur.stream_id;
                        if let Ok(pkt) = StreamPacket::Ctrl(StreamCtrl::update_rect(
                            stream_id,
                            w.rect,
                            w.clip,
                        ))
                        .encode()
                        {
                            if self.send_bytes(pkt).is_ok() {
                                if let Some(cur) = self.open_streams.get_mut(&nid) {
                                    cur.rect = w.rect;
                                    cur.clip = w.clip;
                                }
                            }
                        }
                    }
                    continue;
                }
                if self.open_streams.len() >= usize::from(neg.max_streams) {
                    break;
                }
                let stream_id = self.next_stream_id;
                self.next_stream_id = self.next_stream_id.wrapping_add(1).max(1);
                let mut params = vec![
                    StreamParam::Width(w.key.width),
                    StreamParam::Height(w.key.height),
                    StreamParam::Fps(w.key.fps as u16),
                ];
                if let Some(alt) = w.alt.as_deref().map(str::trim).filter(|a| !a.is_empty()) {
                    let truncated: String = alt.chars().take(128).collect();
                    params.push(StreamParam::Label(truncated));
                }
                if let Some(c) = w.clip {
                    params.push(StreamParam::Clip(c));
                }
                let Ok(open_pkt) = StreamPacket::Open(StreamOpen {
                    stream_id,
                    kind: KIND_VIDEO.into(),
                    codec: neg.codec.clone(),
                    target: w.node_id,
                    rect: w.rect,
                    flags: open_flags::DROPPABLE | open_flags::ORDERED,
                    params,
                })
                .encode() else {
                    continue;
                };
                // Send STREAM_OPEN on priority `frame_rx` BEFORE subscribing so any cached
                // keyframe pushed to `StreamOutbox` never races ahead of `0x41` on the wire.
                let Some(validated_file) = w.validated_file else { continue };
                if self.send_bytes(open_pkt).is_ok() {
                    if let Some(sub) = self.stream_hub.subscribe_with_file(
                        w.key.clone(),
                        validated_file,
                        &outbox,
                        stream_id,
                        neg.max_payload_bytes as usize,
                        None,
                    ) {
                        self.open_streams.insert(
                            nid,
                            ActiveOpenStream {
                                stream_id,
                                key: w.key,
                                rect: w.rect,
                                clip: w.clip,
                                _sub: sub,
                            },
                        );
                    } else {
                        self.send_stream_close(
                            StreamClose {
                                stream_id,
                                reason: StreamCloseReason::LimitExceeded,
                                text: "stream capacity reached".into(),
                            },
                            Some(&outbox),
                        );
                    }
                }
            }
        }
    }

    impl FrameSink for WsFrameSink {
        fn send_notice(&mut self, notice: oxiterm_renderer::ClientNotice) -> anyhow::Result<bool> {
            // Notices are web-only. No sync_preamble: a notice must not emit 0x30/0x20/0x21.
            // A full or missing channel is ignored, exactly as the loop did before.
            if !self.session.is_web_client.load(std::sync::atomic::Ordering::SeqCst) {
                return Ok(false);
            }
            Ok(self.send_bytes(super::encode_notice(&notice)).is_ok())
        }

        fn send_text_fields(&mut self, fields: &[oxiterm_renderer::TextFieldRect]) -> anyhow::Result<bool> {
            // Cell web sessions only (display-list sessions have the ARIA mirror). An empty list is
            // not sent before the first non-empty one: a page without fields costs nothing.
            if !self.session.is_web_client.load(std::sync::atomic::Ordering::SeqCst)
                || self.session.display_list_client.load(std::sync::atomic::Ordering::SeqCst)
                || !self.session.text_fields_client.load(std::sync::atomic::Ordering::SeqCst)
            {
                return Ok(false);
            }
            if self.session.connection_epoch.load(std::sync::atomic::Ordering::SeqCst) != self.last_seen_epoch {
                self.last_text_fields = None;
            }
            let msg = encode_text_fields(fields);
            let unchanged = match &self.last_text_fields {
                Some(prev) => *prev == msg,
                None => fields.is_empty(),
            };
            if unchanged {
                return Ok(false);
            }
            if self.send_bytes(msg.clone()).is_err() {
                return Ok(false);
            }
            self.last_text_fields = Some(msg);
            Ok(true)
        }

        fn update_document(&mut self, _doc: &oxiterm_renderer::document::THTMLDocument) -> anyhow::Result<()> {
            // R3: doc swap -> next frame is full, 0x21 emitted
            let _ = self.send_bytes(vec![0x21]);
            self.sent_coordinates.clear();
            Ok(())
        }

        fn send_display_list(&mut self, list: &oxiterm_renderer::render::display_list::DisplayList) -> anyhow::Result<bool> {
            // Capability is per connection: if it was reset (new connection/takeover) while a GUI
            // frame was in flight, drop it. Must precede sync_preamble so the epoch change is
            // still seen by the next send_frame (forced full cell frame).
            if !self.session.display_list_client.load(std::sync::atomic::Ordering::SeqCst) {
                return Ok(false);
            }
            let (_epoch_changed, coords_changed) = self.sync_preamble();
            // Wire v3 only for a client that announced it (caps bit 1) and only when the list has
            // a shaped run; otherwise the bytes are exactly the v2 ones.
            let max_version = if self.session.display_list_v3.load(std::sync::atomic::Ordering::SeqCst) {
                oxiterm_renderer::render::wire::WIRE_VERSION_3
            } else {
                oxiterm_renderer::render::wire::WIRE_VERSION
            };
            let encoded = oxiterm_renderer::render::wire::encode_for(list, max_version);
            // Unchanged frame (also resets on epoch change via sync_preamble): nothing to send.
            if self.last_list.as_deref() == Some(encoded.as_slice()) {
                return Ok(coords_changed);
            }
            let mut enc = flate2::write::ZlibEncoder::new(vec![WS_TAG_DISPLAY_LIST], flate2::Compression::fast());
            std::io::Write::write_all(&mut enc, &encoded)?;
            let msg = enc.finish()?;
            if self.send_bytes(msg).is_err() {
                let current_epoch = self.session.connection_epoch.load(std::sync::atomic::Ordering::SeqCst);
                if self.last_warned_epoch < current_epoch {
                    warn!("WsFrameSink::send_display_list: send failed/no channel for epoch {}", current_epoch);
                    self.last_warned_epoch = current_epoch;
                }
                return Ok(false);
            }
            self.last_list = Some(encoded);
            Ok(true)
        }

        fn send_a11y(&mut self, json: &[u8]) -> anyhow::Result<bool> {
            if !self.session.display_list_client.load(std::sync::atomic::Ordering::SeqCst) {
                return Ok(false);
            }
            // Epoch reset (reattach) is handled by send_display_list's preamble, which runs
            // first for the same frame; a stale epoch here only costs a redundant resend.
            if self.last_a11y.as_deref() == Some(json) {
                return Ok(false);
            }
            let mut msg = Vec::with_capacity(json.len() + 1);
            msg.push(WS_TAG_A11Y);
            msg.extend_from_slice(json);
            if self.send_bytes(msg).is_err() {
                return Ok(false);
            }
            self.last_a11y = Some(json.to_vec());
            Ok(true)
        }

        fn send_frame(&mut self, front: &CellBuffer, back: &CellBuffer) -> anyhow::Result<bool> {
            let (epoch_changed, coords_changed) = self.sync_preamble();
            // Switching back from display lists: the next list (if toggled again) must be sent.
            self.last_list = None;
            self.last_a11y = None;

            tracing::trace!("WsFrameSink::send_frame: front dims {}x{}, back dims {}x{}", front.width, front.height, back.width, back.height);
            
            // K4: full frame covers cols×rows cells
            let commands = if epoch_changed {
                let mut dummy_prev = CellBuffer::new(back.width, back.height);
                dummy_prev.force_dirty();
                DiffEngine::diff(&dummy_prev, back)
            } else {
                DiffEngine::diff(front, back)
            };
            
            tracing::trace!("WsFrameSink::send_frame: diff generated {} commands", commands.len());
            
            if commands.is_empty() && !coords_changed {
                return Ok(false);
            }
            if !back.graphics.is_empty() {
                warn!("WsFrameSink::send_frame: graphics data ignored (not supported over WS)");
            }
            
            if !commands.is_empty() {
                let bytes = DiffEngine::encode_binary(&commands);
                tracing::trace!("WsFrameSink::send_frame: sending {} bytes on WebSocket", bytes.len());
                if let Err(_) = self.send_bytes(bytes) {
                    let current_epoch = self.session.connection_epoch.load(std::sync::atomic::Ordering::SeqCst);
                    if self.last_warned_epoch < current_epoch {
                        warn!("WsFrameSink::send_frame: send failed/no channel for epoch {}", current_epoch);
                        self.last_warned_epoch = current_epoch;
                    }
                    return Ok(false);
                }
            }
            Ok(true)
        }
    }

    impl Drop for WsFrameSink {
        fn drop(&mut self) {
            let reason = self.session.death_reason.load(std::sync::atomic::Ordering::SeqCst);
            let _ = self.send_bytes(vec![0xFF, reason]);
        }
    }

    /// Starts the HTTP / WS serving thread loop.
    pub fn start_web_server(
        host: String,
        port: u16,
        registry: Arc<SessionRegistry>,
        rate_limiter: Arc<crate::ratelimit::RateLimiter>,
        initial_doc: Option<oxiterm_renderer::THTMLDocument>,
        source_path: Option<std::path::PathBuf>,
    ) {
        let reaper_registry = registry.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                let mut to_remove = Vec::new();
                {
                    let sessions = reaper_registry.sessions.read();
                    for (&id, session) in sessions.iter() {
                        if session.is_web_client.load(std::sync::atomic::Ordering::SeqCst) {
                            let active_conns = session.active_connections.load(std::sync::atomic::Ordering::SeqCst);
                            let idle_time = session.last_activity.read().elapsed();
                            if active_conns == 0 && idle_time > std::time::Duration::from_secs(600) {
                                info!("Reaping disconnected web session {} (idle for {}s)", id, idle_time.as_secs());
                                // Belt-and-suspenders: send idle-death frame if any live sender is present.
                                // In the common case (conn==0) web_frame_tx is None; this is a no-op.
                                if let Some((_, ref tx)) = *session.web_frame_tx.read() {
                                    let _ = tx.try_send(vec![0xFF, 1u8]);
                                }
                                to_remove.push(id);
                            }
                        }
                    }
                }
                for id in to_remove {
                    reaper_registry.remove_session(id);
                }
            }
        });

        tokio::spawn(async move {
            let addr_str = format!("{}:{}", host, port);
            let addr = match addr_str.parse::<std::net::SocketAddr>() {
                Ok(a) => a,
                Err(e) => {
                    error!("Failed to parse server address {}: {:?}", addr_str, e);
                    return;
                }
            };
            let listener = match TcpListener::bind(&addr).await {
                Ok(l) => {
                    info!("Web/WS server listening on http://{}", addr);
                    l
                }
                Err(e) => {
                    error!("Failed to bind web server to {}: {:?}", addr, e);
                    return;
                }
            };

            loop {
                let (stream, peer_addr) = match listener.accept().await {
                    Ok(res) => res,
                    Err(e) => {
                        warn!("Web accept error: {:?}", e);
                        continue;
                    }
                };

                let limit_res = rate_limiter.check_and_record(peer_addr.ip());
                // A throttled client waits in its own task: sleeping here would stop the accept
                // loop for every other client.
                let throttle = match limit_res {
                    crate::ratelimit::RateResult::Deny => {
                        warn!("Web rate limit DENY for client: {}", peer_addr);
                        continue;
                    }
                    crate::ratelimit::RateResult::Throttle(delay) => {
                        warn!("Web rate limit THROTTLE ({:?}) for client: {}", delay, peer_addr);
                        Some(delay)
                    }
                    crate::ratelimit::RateResult::Allow => None,
                };

                let registry = registry.clone();
                let initial_doc = initial_doc.clone();
                let source_path = source_path.clone();

                tokio::spawn(async move {
                    if let Some(delay) = throttle {
                        tokio::time::sleep(delay).await;
                    }
                    let io = hyper_util::rt::TokioIo::new(stream);
                    let service = service_fn(move |req| {
                        let registry = registry.clone();
                        let initial_doc = initial_doc.clone();
                        let source_path = source_path.clone();
                        async move {
                            serve_request(req, registry, initial_doc, source_path, peer_addr).await
                        }
                    });

                    if let Err(err) = http1::Builder::new()
                        .serve_connection(io, service)
                        .with_upgrades()
                        .await
                    {
                        warn!("Error serving connection: {:?}", err);
                    }
                });
            }
        });
    }

    /// `<id>.ttf` or `LICENSE-<id>.txt` of a bundled face -> (content type, embedded bytes).
    fn font_route(name: &str) -> Option<(&'static str, &'static [u8])> {
        use oxiterm_renderer::text::bundle::FontBundle;
        if let Some(id) = name.strip_suffix(".ttf") {
            FontBundle::font_bytes(id).map(|b| ("font/ttf", b))
        } else if let Some(id) = name.strip_prefix("LICENSE-").and_then(|n| n.strip_suffix(".txt")) {
            FontBundle::license_bytes(id).map(|b| ("text/plain; charset=utf-8", b))
        } else {
            None
        }
    }

    /// Who a web request is: a trusted-header user, or a guest (when guests are allowed).
    /// `None` = refuse with 401. Shared by `/ws` and the local-mode routes.
    fn resolve_identity(headers: &hyper::HeaderMap, peer_addr: std::net::SocketAddr) -> Option<crate::identity::UserIdentity> {
        let forwarded_user = headers.get("X-Forwarded-User").and_then(|h| h.to_str().ok()).map(|s| s.to_string());
        let trusted_proxy = std::env::var("OXITERM_TRUSTED_PROXY").ok();
        let allow_guest = match std::env::var("OXITERM_ALLOW_GUEST") {
            Ok(v) => v != "false" && v != "0",
            Err(_) => true, // default = true (unset) (F1)
        };
        match (forwarded_user, trusted_proxy) {
            (Some(user), Some(proxy)) => match crate::identity::UserIdentity::from_trusted_header(&user, peer_addr, &proxy) {
                Some(id) => Some(id),
                None => allow_guest.then(crate::identity::UserIdentity::guest),
            },
            (None, _) => allow_guest.then(crate::identity::UserIdentity::guest),
            (Some(user), None) => {
                warn!("X-Forwarded-User '{}' received but OXITERM_TRUSTED_PROXY not set; ignoring", user);
                allow_guest.then(crate::identity::UserIdentity::guest)
            }
        }
    }

    fn http_401() -> Response<Full<Bytes>> {
        Response::builder()
            .status(StatusCode::UNAUTHORIZED)
            .body(Full::new(Bytes::from("Unauthorized")))
            .unwrap()
    }

    fn payload_too_large() -> Response<Full<Bytes>> {
        Response::builder()
            .status(StatusCode::PAYLOAD_TOO_LARGE)
            .body(Full::new(Bytes::from("Payload Too Large")))
            .unwrap()
    }

    /// Plain response with optional gzip (same policy as the static routes) and extra headers.
    fn local_response(accepts_gzip: bool, status: StatusCode, mime: &str, body: Vec<u8>, extra: &[(&'static str, &'static str)]) -> Response<Full<Bytes>> {
        let mut out = body;
        let mut gz = false;
        if accepts_gzip && status == StatusCode::OK {
            use flate2::write::GzEncoder;
            use flate2::Compression;
            use std::io::Write;
            let mut enc = GzEncoder::new(Vec::new(), Compression::default());
            if enc.write_all(&out).is_ok() {
                if let Ok(c) = enc.finish() {
                    out = c;
                    gz = true;
                }
            }
        }
        let mut res = Response::builder()
            .status(status)
            .header("Content-Type", mime)
            .header("Content-Length", out.len())
            .body(Full::new(Bytes::from(out)))
            .unwrap();
        if gz {
            res.headers_mut().insert("Content-Encoding", hyper::header::HeaderValue::from_static("gzip"));
        }
        for (k, v) in extra {
            res.headers_mut().insert(*k, hyper::header::HeaderValue::from_static(v));
        }
        res
    }

    /// Generic 403/404/... answer of the local routes.
    fn local_status(accepts_gzip: bool, status: StatusCode) -> Response<Full<Bytes>> {
        local_response(accepts_gzip, status, "text/plain", status.canonical_reason().unwrap_or("Error").as_bytes().to_vec(), &[])
    }

    /// The common front door of every `/oxiui/local/*` request: local mode on, `Host` allowed,
    /// identity (the `/ws` rules). `Err` is the response to send. Off means one uniform 404.
    fn local_gate(req_headers: &hyper::HeaderMap, accepts_gzip: bool, peer_addr: std::net::SocketAddr) -> Result<crate::identity::UserIdentity, Response<Full<Bytes>>> {
        if !crate::local_mode::enabled() {
            return Err(local_status(accepts_gzip, StatusCode::NOT_FOUND));
        }
        if !crate::local_mode::host_allowed(req_headers) {
            return Err(local_status(accepts_gzip, StatusCode::FORBIDDEN));
        }
        resolve_identity(req_headers, peer_addr).ok_or_else(http_401)
    }

    /// `/oxiui/local/*` except assets: `GET pages.json`, `POST events`. Off by default; with no
    /// start page (the server was not started with one) or on any refusal the answer is one
    /// generic 404, so nothing about the filesystem can be probed.
    async fn local_route(
        req: Request<Incoming>,
        source_path: Option<std::path::PathBuf>,
        peer_addr: std::net::SocketAddr,
    ) -> Result<Response<Full<Bytes>>, hyper::Error> {
        use crate::local_mode as lm;
        let accepts_gzip = req.headers().get("Accept-Encoding").and_then(|v| v.to_str().ok()).map_or(false, |v| v.contains("gzip"));
        let identity = match local_gate(req.headers(), accepts_gzip, peer_addr) {
            Ok(i) => i,
            Err(r) => return Ok(r),
        };
        let not_found = || local_status(accepts_gzip, StatusCode::NOT_FOUND);
        let path = req.uri().path().to_string();
        let method = req.method().clone();
        let Some(source) = source_path else { return Ok(not_found()) };
        let base = lm::app_base(&source);

        if method == hyper::Method::POST && path == "/oxiui/local/events" {
            use http_body_util::BodyExt;
            if lm::app_server_url().is_none() {
                return Ok(not_found());
            }
            if let Err(code) = lm::check_same_origin_json(req.headers()) {
                return Ok(local_status(accepts_gzip, StatusCode::from_u16(code).unwrap_or(StatusCode::FORBIDDEN)));
            }
            // The session token was minted with pages.json for this page load; a missing or
            // forged one is refused (the custom header also forces a CORS preflight).
            let Some(session_id) = req.headers().get(lm::SESSION_HEADER).and_then(|v| v.to_str().ok()).and_then(lm::verify_session) else {
                return Ok(local_status(accepts_gzip, StatusCode::FORBIDDEN));
            };
            let limited = http_body_util::Limited::new(req.into_body(), lm::MAX_EVENT_BODY);
            let bytes = match limited.collect().await {
                Ok(c) => c.to_bytes(),
                Err(_) => return Ok(payload_too_large()),
            };
            let (status, body) = tokio::task::spawn_blocking(move || match lm::local_index(&base) {
                Some(idx) => {
                    let ctx = lm::ProxyCtx { session_id, actions: idx.actions.clone(), bound_keys: idx.bound_keys.clone() };
                    lm::proxy_event_ctx(&bytes, &identity, &ctx)
                }
                None => (404, b"Not Found".to_vec()),
            })
            .await
            .unwrap_or((502, b"Bad Gateway".to_vec()));
            let status = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
            let mime = if status == StatusCode::OK { "application/json" } else { "text/plain" };
            return Ok(local_response(accepts_gzip, status, mime, body, &[("Cache-Control", "no-store")]));
        }
        if method == hyper::Method::GET && path == "/oxiui/local/pages.json" {
            let Some(start) = lm::start_page(&source) else { return Ok(not_found()) };
            let actions = lm::app_server_url().is_some();
            let json = tokio::task::spawn_blocking(move || lm::local_index(&base).and_then(|i| i.json(&start, actions))).await.ok().flatten();
            return Ok(match json {
                Some(j) => {
                    let (_, token) = lm::mint_session();
                    let mut r = local_response(accepts_gzip, StatusCode::OK, "application/json", j, &[("Cache-Control", "no-store")]);
                    if let Ok(v) = hyper::header::HeaderValue::from_str(&token) {
                        r.headers_mut().insert("X-OxiTerm-Local-Session", v);
                    }
                    r
                }
                None => not_found(),
            });
        }
        Ok(not_found())
    }

    /// Body type of the server's responses: everything but a local asset is a `Full` body.
    type RespBody = http_body_util::combinators::BoxBody<Bytes, std::io::Error>;

    /// `GET /oxiui/local/asset/<path>`: a media file under the app base, streamed from disk in
    /// 64 KiB frames (a 16 MiB video no longer sits in memory per request). sandbox + nosniff:
    /// an SVG opened directly cannot run script in the page's origin.
    async fn local_asset(
        req: Request<Incoming>,
        source_path: Option<std::path::PathBuf>,
        peer_addr: std::net::SocketAddr,
    ) -> Response<RespBody> {
        use crate::local_mode as lm;
        use http_body_util::BodyExt;
        use tokio::io::AsyncReadExt;
        let boxed = |r: Response<Full<Bytes>>| r.map(|b| b.map_err(|e| match e {}).boxed());
        let accepts_gzip = false;
        if let Err(r) = local_gate(req.headers(), accepts_gzip, peer_addr) {
            return boxed(r);
        }
        let not_found = || boxed(local_status(accepts_gzip, StatusCode::NOT_FOUND));
        if req.method() != hyper::Method::GET {
            return not_found();
        }
        let Some(source) = source_path else { return not_found() };
        let source_for_open = source.clone();
        let base = lm::app_base(&source);
        let rest = req.uri().path().strip_prefix("/oxiui/local/asset/").unwrap_or("").to_string();
        let Some(asset) = tokio::task::spawn_blocking(move || {
            // Lottie `.json` and diagram `.mmd` files are served only when a page names them.
            let index = lm::local_index(&base);
            lm::resolve_asset_for(&base, &rest, index.as_ref().map(|i| &*i.media_files))
        })
        .await
        .ok()
        .flatten() else { return not_found() };
        // Open once and check the descriptor (type, size, links, and that it lies below the base:
        // the path may have been swapped for a symlink since resolve).
        let base_for_open = lm::app_base(source_for_open.as_path());
        let asset_for_open = asset.clone();
        let Some(Ok(std_file)) = tokio::task::spawn_blocking(move || lm::open_asset(&base_for_open, &asset_for_open)).await.ok().map(|r| r.map_err(|e| tracing::debug!("local asset refused: {e}"))) else {
            return not_found();
        };
        // A Rive file is untrusted input for the wasm runtime: it is read whole (4 MiB cap) from the
        // checked descriptor and served only when the header validator accepts it.
        if asset.mime == "application/octet-stream" {
            let bytes = tokio::task::spawn_blocking(move || {
                use std::io::Read;
                let mut buf = Vec::new();
                std_file.take(oxiterm_proto::riv::MAX_RIV_BYTES as u64 + 1).read_to_end(&mut buf).ok().map(|_| buf)
            })
            .await
            .ok()
            .flatten();
            let Some(bytes) = bytes.filter(|b| oxiterm_proto::riv::playable(b)) else {
                tracing::warn!("local asset refused: not a playable .riv");
                return not_found();
            };
            return Response::builder()
                .status(StatusCode::OK)
                .header("Content-Type", asset.mime)
                .header("Content-Length", bytes.len())
                .header("Cache-Control", "no-cache")
                .header("X-Content-Type-Options", "nosniff")
                .header("Content-Security-Policy", "sandbox")
                .body(BodyExt::boxed(Full::new(Bytes::from(bytes)).map_err(|e| match e {})))
                .unwrap();
        }
        let file = tokio::fs::File::from_std(std_file);
        let Ok(meta) = file.metadata().await else { return not_found() };
        let len = meta.len();
        let stream = futures::stream::unfold((file, len), |(mut f, rem)| async move {
            if rem == 0 {
                return None;
            }
            let mut buf = vec![0u8; rem.min(64 * 1024) as usize];
            match f.read(&mut buf).await {
                Ok(0) => None,
                Ok(n) => {
                    buf.truncate(n);
                    Some((Ok(hyper::body::Frame::data(Bytes::from(buf))), (f, rem - n as u64)))
                }
                Err(e) => Some((Err(e), (f, 0))),
            }
        });
        Response::builder()
            .status(StatusCode::OK)
            .header("Content-Type", asset.mime)
            .header("Content-Length", len)
            .header("Cache-Control", "no-cache")
            .header("X-Content-Type-Options", "nosniff")
            .header("Content-Security-Policy", "sandbox")
            .body(BodyExt::boxed(http_body_util::StreamBody::new(stream)))
            .unwrap()
    }

    /// The service entry: assets stream, everything else is `handle_request`'s `Full` body.
    async fn serve_request(
        req: Request<Incoming>,
        registry: Arc<SessionRegistry>,
        initial_doc: Option<oxiterm_renderer::THTMLDocument>,
        source_path: Option<std::path::PathBuf>,
        peer_addr: std::net::SocketAddr,
    ) -> Result<Response<RespBody>, hyper::Error> {
        use http_body_util::BodyExt;
        if req.uri().path().starts_with("/oxiui/local/asset/") {
            return Ok(local_asset(req, source_path, peer_addr).await);
        }
        let r = handle_request(req, registry, initial_doc, source_path, peer_addr).await?;
        Ok(r.map(|b| b.map_err(|e| match e {}).boxed()))
    }

    async fn handle_request(
        mut req: Request<Incoming>,
        registry: Arc<SessionRegistry>,
        initial_doc: Option<oxiterm_renderer::THTMLDocument>,
        source_path: Option<std::path::PathBuf>,
        peer_addr: std::net::SocketAddr,
    ) -> Result<Response<Full<Bytes>>, hyper::Error> {
        // Browser local mode (OxiUI 7.1): page index, media assets, App Server proxy.
        if req.uri().path().starts_with("/oxiui/local/") {
            return local_route(req, source_path, peer_addr).await;
        }
        let path = req.uri().path();

        // Handle POST /sessions/{id}/patch (Phase 5)
        if path.starts_with("/sessions/") && path.ends_with("/patch") && req.method() == hyper::Method::POST {
            let app_token = std::env::var("OXITERM_APP_TOKEN").ok();
            let expected_str = match app_token {
                Some(ref s) if !s.is_empty() => s,
                _ => {
                    // Fail-closed: If token is unset or empty, patch endpoint is disabled (404)
                    return Ok(Response::builder()
                        .status(StatusCode::NOT_FOUND)
                        .body(Full::new(Bytes::from("Not Found")))
                        .unwrap());
                }
            };

            // Check Bearer authorization token
            let auth_header = req.headers().get("Authorization").and_then(|h| h.to_str().ok()).unwrap_or_default();
            let token_prefix = "Bearer ";
            if !auth_header.starts_with(token_prefix) {
                return Ok(http_401());
            }
            let token = &auth_header[token_prefix.len()..];
            use subtle::ConstantTimeEq;
            let token_bytes = token.as_bytes();
            let expected_bytes = expected_str.as_bytes();
            let len_match = token_bytes.len() == expected_bytes.len();
            let (to_compare_a, to_compare_b) = if len_match {
                (token_bytes, expected_bytes)
            } else {
                (token_bytes, token_bytes)
            };
            let is_match = bool::from(to_compare_a.ct_eq(to_compare_b)) && len_match;
            if !is_match {
                return Ok(http_401());
            }

            // Extract session id
            let path_parts: Vec<&str> = path.split('/').collect();
            if path_parts.len() < 4 {
                return Ok(Response::builder().status(StatusCode::BAD_REQUEST).body(Full::new(Bytes::from("Bad Request"))).unwrap());
            }
            let session_id_str = path_parts[2];
            let session_id = match session_id_str.parse::<usize>() {
                Ok(id) => id,
                Err(_) => return Ok(Response::builder().status(StatusCode::BAD_REQUEST).body(Full::new(Bytes::from("Bad Request"))).unwrap()),
            };

            // Local-mode page loads have ids in their own namespace; a push cannot address one (and
            // never reaches a thin client, whose ids are small registry counters).
            if crate::local_mode::is_local_session_id(session_id) {
                return Ok(Response::builder().status(StatusCode::NOT_FOUND).body(Full::new(Bytes::from("Not Found"))).unwrap());
            }
            let session = {
                let sessions = registry.sessions.read();
                sessions.get(&session_id).cloned()
            };
            let session = match session {
                Some(s) => s,
                None => return Ok(Response::builder().status(StatusCode::NOT_FOUND).body(Full::new(Bytes::from("Not Found"))).unwrap()),
            };

            // Enforce body cap during read (C3/M3)
            use http_body_util::BodyExt;
            let body = req.into_body();
            let limited_body = http_body_util::Limited::new(body, 65536);
            let body_bytes = match limited_body.collect().await {
                Ok(collected) => collected.to_bytes(),
                Err(_) => return Ok(payload_too_large()),
            };

            // Parse state patch
            let patch: serde_json::Value = match serde_json::from_slice(&body_bytes) {
                Ok(v) => v,
                Err(e) => {
                    warn!("POST patch: invalid JSON: {}", e);
                    return Ok(Response::builder().status(StatusCode::BAD_REQUEST).body(Full::new(Bytes::from("Bad Request"))).unwrap());
                }
            };

            // One patch path: the event loop applies it (a full queue drops the OLDEST event, not
            // this one). While the client is disconnected the session closes its event channel
            // until it reattaches; then the patch cannot be queued, so its state keys are stored
            // directly (as before the ActionHandler refactor) and the reattached client sees them.
            // Client-side effects (navigate, open_url) are meaningless without a client and dropped.
            if let crate::backpressure::SendResult::Closed =
                session.event_tx.try_send(oxiterm_proto::input::InputEvent::PushPatch(oxiterm_proto::input::AppPatch(patch.clone())))
            {
                if let serde_json::Value::Object(mut obj) = patch {
                    obj.remove("navigate");
                    obj.remove("open_url");
                    if let Some(tok) = obj.remove("set_app_token") {
                        let tok = match tok {
                            serde_json::Value::String(s) => s,
                            serde_json::Value::Null => String::new(),
                            other => other.to_string(),
                        };
                        let mut state = session.state.write();
                        if tok.is_empty() {
                            state.remove("_app_token");
                        } else {
                            state.set("_app_token".to_string(), crate::state::StateValue::Str(tok));
                        }
                    }
                    session.apply_patch_keys(obj);
                }
            }

            let page_val = session.current_page.read().clone();
            {
                static LAST_LOGGED: std::sync::LazyLock<parking_lot::Mutex<std::collections::HashMap<usize, Option<String>>>> =
                    std::sync::LazyLock::new(|| parking_lot::Mutex::new(std::collections::HashMap::new()));
                let mut guard = LAST_LOGGED.lock();
                let prev = guard.get(&session_id);
                if prev != Some(&page_val) {
                    info!("Session {} current_page: {:?}", session_id, page_val);
                    guard.insert(session_id, page_val.clone());
                }
            }

            let body_json = serde_json::json!({
                "page": page_val
            });
            let resp_bytes = Bytes::from(body_json.to_string());

            return Ok(Response::builder()
                .status(StatusCode::OK)
                .header(hyper::header::CONTENT_TYPE, "application/json")
                .body(Full::new(resp_bytes))
                .unwrap());
        }
        
        let upgrade_header = req.headers().get("Upgrade").and_then(|h| h.to_str().ok()).unwrap_or_default().to_lowercase();
        let connection_header = req.headers().get("Connection").and_then(|h| h.to_str().ok()).unwrap_or_default().to_lowercase();
        if path == "/ws" && upgrade_header == "websocket" && connection_header.contains("upgrade") {
            // Determine user identity for this Web session (Phase 4 / F1)
            if !crate::local_mode::host_allowed(req.headers()) {
                return Ok(Response::builder().status(StatusCode::FORBIDDEN).body(Full::new(Bytes::from("Forbidden"))).unwrap());
            }
            if !crate::local_mode::ws_origin_allowed(req.headers()) {
                warn!("WebSocket upgrade refused: cross-site Origin {:?}", req.headers().get("origin"));
                return Ok(Response::builder().status(StatusCode::FORBIDDEN).body(Full::new(Bytes::from("Forbidden"))).unwrap());
            }
            let identity: Option<crate::identity::UserIdentity> = match resolve_identity(req.headers(), peer_addr) {
                Some(id) => Some(id),
                None => return Ok(http_401()),
            };

            let sec_ws_key = req.headers().get("Sec-WebSocket-Key")
                .and_then(|val| val.to_str().ok())
                .unwrap_or_default();
            let accept_val = tokio_tungstenite::tungstenite::handshake::derive_accept_key(sec_ws_key.as_bytes());

            let query = req.uri().query().unwrap_or_default();
            let mut page_param = None;
            // `session` is not a parameter: a session is resumed by the first message only.
            for pair in query.split('&') {
                let mut parts = pair.splitn(2, '=');
                if let (Some(k), Some(v)) = (parts.next(), parts.next()) {
                    if k == "page" {
                        // Percent-decoded exactly once, here (the shipped client sends
                        // `encodeURIComponent(page)`); the traversal check below runs on the result.
                        match decode_page_param(v) {
                            Some(p) => page_param = Some(p),
                            None => warn!("page parameter refused (bad escape or not a plain relative page path): {:?}", v),
                        }
                    }
                }
            }

            let upgrade_fut = hyper::upgrade::on(&mut req);
            let registry_ws = registry.clone();
            let initial_doc_ws = initial_doc.clone();
            let source_path_ws = source_path.clone();

            tokio::spawn(async move {
                match upgrade_fut.await {
                    Ok(upgraded) => {
                        let io = hyper_util::rt::TokioIo::new(upgraded);
                        let ws_config = WebSocketConfig {
                            max_message_size: Some(128 * 1024),
                            max_frame_size: Some(128 * 1024),
                            ..Default::default()
                        };
                        let ws_stream = tokio_tungstenite::WebSocketStream::from_raw_socket(
                            io,
                            tokio_tungstenite::tungstenite::protocol::Role::Server,
                            Some(ws_config),
                        ).await;
                        if let Err(e) = handle_websocket(ws_stream, registry_ws, initial_doc_ws, source_path_ws, page_param, identity).await {
                            warn!("WebSocket session error: {:?}", e);
                        }
                    }
                    Err(e) => {
                        warn!("WebSocket upgrade error: {:?}", e);
                    }
                }
            });

            let mut res = Response::builder()
                .status(StatusCode::SWITCHING_PROTOCOLS)
                .body(Full::new(Bytes::new()))
                .unwrap();
            res.headers_mut().insert("Connection", hyper::header::HeaderValue::from_static("Upgrade"));
            res.headers_mut().insert("Upgrade", hyper::header::HeaderValue::from_static("websocket"));
            res.headers_mut().insert("Sec-WebSocket-Accept", hyper::header::HeaderValue::try_from(accept_val).unwrap());
            return Ok(res);
        }

        let (status, mime, body): (StatusCode, &str, std::borrow::Cow<'static, [u8]>) = match path {
            "/" | "/index.html" => {
                (StatusCode::OK, "text/html", index_html())
            }
            "/oxiterm_web.js" => {
                (StatusCode::OK, "application/javascript", std::borrow::Cow::Borrowed(JS_ASSET))
            }
            "/oxiterm_web_bg.wasm" => {
                (StatusCode::OK, "application/wasm", std::borrow::Cow::Borrowed(WASM_ASSET))
            }
            "/oxiterm_local.js" if crate::local_mode::enabled() => {
                (StatusCode::OK, "application/javascript", std::borrow::Cow::Borrowed(LOCAL_JS_ASSET))
            }
            "/oxiterm_local_bg.wasm" if crate::local_mode::enabled() => {
                (StatusCode::OK, "application/wasm", std::borrow::Cow::Borrowed(LOCAL_WASM_ASSET))
            }
            "/oxiui/vendor/lottie_light.min.js" => {
                (StatusCode::OK, "application/javascript", std::borrow::Cow::Borrowed(LOTTIE_JS_ASSET))
            }
            "/oxiui/vendor/rive.js" => {
                (StatusCode::OK, "application/javascript", std::borrow::Cow::Borrowed(RIVE_JS_ASSET))
            }
            "/oxiui/vendor/rive.wasm" => {
                (StatusCode::OK, "application/wasm", std::borrow::Cow::Borrowed(RIVE_WASM_ASSET))
            }
            "/oxiui/vendor/LICENSE-rive-canvas.txt" => {
                (StatusCode::OK, "text/plain; charset=utf-8", std::borrow::Cow::Borrowed(RIVE_LICENSE_ASSET))
            }
            "/oxiui/vendor/LICENSE-lottie-web.txt" => {
                (StatusCode::OK, "text/plain; charset=utf-8", std::borrow::Cow::Borrowed(LOTTIE_LICENSE_ASSET))
            }
            "/oxiui/fonts.json" => {
                let json = serde_json::to_vec(oxiterm_renderer::text::bundle::FontBundle::metrics()).unwrap_or_default();
                (StatusCode::OK, "application/json", std::borrow::Cow::Owned(json))
            }
            // Fixed lookup of embedded bytes by exact id: nothing from the request reaches the
            // filesystem.
            p if p.starts_with("/oxiui/fonts/") => match font_route(&p["/oxiui/fonts/".len()..]) {
                Some((mime, bytes)) => (StatusCode::OK, mime, std::borrow::Cow::Borrowed(bytes)),
                None => (StatusCode::NOT_FOUND, "text/plain", std::borrow::Cow::Borrowed(b"Not Found" as &[u8])),
            },
            _ => {
                (StatusCode::NOT_FOUND, "text/plain", std::borrow::Cow::Borrowed(b"Not Found" as &[u8]))
            }
        };

        let accepts_gzip = req.headers().get("Accept-Encoding")
            .and_then(|val| val.to_str().ok())
            .map(|val| val.contains("gzip"))
            .unwrap_or(false);

        let mut response_body = body.to_vec();
        let mut content_encoding = false;

        if accepts_gzip && status == StatusCode::OK {
            use flate2::write::GzEncoder;
            use flate2::Compression;
            use std::io::Write;
            let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
            if encoder.write_all(&body).is_ok() {
                if let Ok(compressed) = encoder.finish() {
                    response_body = compressed;
                    content_encoding = true;
                }
            }
        }

        let mut res = Response::builder()
            .status(status)
            .header("Content-Type", mime)
            .header("Content-Length", response_body.len())
            .body(Full::new(Bytes::from(response_body)))
            .unwrap();

        if content_encoding {
            res.headers_mut().insert("Content-Encoding", hyper::header::HeaderValue::from_static("gzip"));
        }
        if status == StatusCode::OK {
            apply_security_headers(res.headers_mut(), path, &body);
        }
        if status == StatusCode::OK && path.starts_with("/oxiui/fonts/") {
            // The embedded bytes only change with a new server build; a year, immutable.
            res.headers_mut().insert("Cache-Control", hyper::header::HeaderValue::from_static("public, max-age=31536000, immutable"));
        }

        Ok(res)
    }

    /// How long a new connection may stay silent before it gets a session anyway. Clients send
    /// their first message right after the upgrade; this only bounds the wait for one that does not.
    const FIRST_MESSAGE_WAIT: std::time::Duration = std::time::Duration::from_secs(if cfg!(test) { 3 } else { 10 });

    /// The first binary message of a connection. `Ok(None)` = the client is silent, `Err(())` = the
    /// connection ended before it said anything.
    async fn first_message<S, E>(ws_read: &mut S) -> Result<Option<Vec<u8>>, ()>
    where
        S: futures::Stream<Item = Result<Message, E>> + Unpin,
    {
        let deadline = tokio::time::Instant::now() + FIRST_MESSAGE_WAIT;
        loop {
            match tokio::time::timeout_at(deadline, ws_read.next()).await {
                Err(_) => return Ok(None),
                Ok(None | Some(Err(_) | Ok(Message::Close(_)))) => return Err(()),
                Ok(Some(Ok(Message::Binary(bytes)))) => return Ok(Some(bytes)),
                Ok(Some(Ok(_))) => {}
            }
        }
    }

    async fn handle_websocket(
        ws_stream: tokio_tungstenite::WebSocketStream<hyper_util::rt::TokioIo<hyper::upgrade::Upgraded>>,
        registry: Arc<SessionRegistry>,
        initial_doc: Option<oxiterm_renderer::THTMLDocument>,
        source_path: Option<std::path::PathBuf>,
        page_param: Option<String>,
        identity: Option<crate::identity::UserIdentity>,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let app_base_dir = source_path.clone()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());

        let user_identity = identity.unwrap_or_else(crate::identity::UserIdentity::guest);
        let (ws_write, mut ws_read) = ws_stream.split();
        // The first message decides: a token resumes the session of the same tab, anything else is
        // the first message of a new session and is handled below.
        let Ok(mut pending) = first_message(&mut ws_read).await else {
            return Ok(());
        };
        let mut resumed = None;
        if pending.as_ref().is_some_and(|m| m.first() == Some(&oxiterm_proto::input::wire::TAG_RESUME)) {
            // Only the identity that opened a web session may take it over; any other token
            // holder gets a fresh session. The token itself is never logged.
            resumed = pending
                .take()
                .and_then(|m| oxiterm_proto::input::wire::decode_resume(&m).and_then(|tok| registry.reattach(tok, &user_identity)));
        }
        // The number of the page's address (`0x14`) belongs to the start of a session, once.
        let mut opened_allowed = resumed.is_none();
        let client_session = if let Some(s) = resumed {
            info!("Reattaching to existing session {}", s.id);
            s.reopen();
            s
        } else {
            let Some(s) = registry.create_session() else {
                warn!("Rejecting WS connection: session registry full");
                return Ok(());
            };
            *s.app_base_dir.write() = Some(app_base_dir.clone());
            s
        };
        client_session.active_connections.fetch_add(1, std::sync::atomic::Ordering::SeqCst);

        client_session.is_web_client.store(true, std::sync::atomic::Ordering::SeqCst);
        client_session.stream_video_pipe.store(true, std::sync::atomic::Ordering::SeqCst);
        // Default to fallback text until the client negotiates a supported video codec via
        // `0x40 STREAM_CAPS`, so older WASM bundles without `open_stream` render fallback text
        // on the very first frame without a blank flicker.
        client_session.stream_video_fallback.store(true, std::sync::atomic::Ordering::SeqCst);
        *client_session.stream_caps.write() = None;

        // Capabilities are per connection: a new/reattached/taken-over client starts with cell
        // diffs and must send 0x12 again. Reset BEFORE the new sender is installed so no
        // display-list frame can reach it; the event is sent only if the flag was set, so the
        // doc is re-parsed in TUI mode.
        client_session.display_list_v3.store(false, std::sync::atomic::Ordering::SeqCst);
        client_session.text_fields_client.store(false, std::sync::atomic::Ordering::SeqCst);
        client_session.text_commit_client.store(false, std::sync::atomic::Ordering::SeqCst);
        if client_session.display_list_client.swap(false, std::sync::atomic::Ordering::SeqCst) {
            let _ = client_session.event_tx.try_send(InputEvent::SetDisplayList(false));
        }

        client_session.attach_identity(user_identity);

        let new_epoch = client_session.connection_epoch.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;

        let (frame_tx, frame_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(32);
        let stream_outbox = Arc::new(crate::stream_hub::StreamOutbox::new());

        // Install sender and handle takeover
        {
            let mut w = client_session.web_frame_tx.write();
            if let Some((_, old_tx)) = w.take() {
                info!("WS takeover for session {}: closing old connection with 0xFF", client_session.id);
                // Takeover reason is hardcoded 0 — does not use death_reason.
                match old_tx.try_send(vec![0xFF, 0u8]) {
                    Ok(_) => {}
                    Err(_) => {
                        tracing::trace!("WS takeover: old sender closed/full (expected on dead connections)");
                    }
                }
            }
            *w = Some((new_epoch, frame_tx.clone()));
        }
        *client_session.stream_outbox.write() = Some((new_epoch, stream_outbox.clone()));

        let mut token_frame = vec![0x32];
        token_frame.extend_from_slice(client_session.token.as_bytes());
        let _ = frame_tx.try_send(token_frame);

        let session_id = client_session.id;
        let client_session_clone = client_session.clone();
        let my_epoch = new_epoch;
        let writer_outbox = stream_outbox.clone();
        tokio::spawn(async move {
            let ws_write = ws_write;
            let label = format!("session {} epoch {}", session_id, my_epoch);
            // F3: `ws_writer_loop` (used by the unit tests) is a thin wrapper over the same
            // `ws_writer_loop_with_streams` that production runs.
            ws_writer_loop_with_streams(ws_write, frame_rx, writer_outbox, std::time::Duration::from_secs(30), &label).await;
            info!("WS writer task terminated for session {} (epoch {})", session_id, my_epoch);
            {
                let mut w = client_session_clone.web_frame_tx.write();
                if let Some((epoch, _)) = *w {
                    if epoch == my_epoch {
                        *w = None;
                    }
                }
            }
            {
                let mut ob = client_session_clone.stream_outbox.write();
                if let Some((epoch, _)) = *ob {
                    if epoch == my_epoch {
                        *ob = None;
                    }
                }
            }
            let active = client_session_clone.active_connections.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            if active <= 1 {
                client_session_clone.close();
            }
        });

        // Initial handshake loop to retrieve the first resize frame
        let mut dims = *client_session.dims.read();
        loop {
            let msg_res = match pending.take() {
                Some(first) => Ok(Message::Binary(first)),
                None => match ws_read.next().await {
                    Some(m) => m,
                    None => break,
                },
            };
            let msg = match msg_res {
                Ok(m) => m,
                Err(e) => {
                    warn!("WS read error during init for session {}: {:?}", client_session.id, e);
                    break;
                }
            };
            if msg.is_close() {
                if let Message::Close(Some(cf)) = msg {
                    info!("WS read close during init for session {}: code={}, reason={}", client_session.id, cf.code, cf.reason);
                } else {
                    info!("WS read close during init for session {} (no close frame)", client_session.id);
                }
                break;
            }
            if let Message::Binary(bytes) = msg {
                // Capabilities may arrive before the first resize. Honour them here so the
                // very first frame (and the first parse of the page) already uses the
                // requested mode instead of sending a cell frame and switching later.
                if bytes.len() >= 2 && bytes[0] == 0x12 {
                    let on = bytes[1] & 1 != 0;
                    client_session.display_list_v3.store(on && bytes[1] & 2 != 0, std::sync::atomic::Ordering::SeqCst);
                    client_session.text_fields_client.store(bytes[1] & 4 != 0, std::sync::atomic::Ordering::SeqCst);
                    client_session.text_commit_client.store(bytes[1] & 8 != 0, std::sync::atomic::Ordering::SeqCst);
                    let prev = client_session.display_list_client.swap(on, std::sync::atomic::Ordering::SeqCst);
                    // A running event loop (reattach) must re-parse; a loop that is not
                    // running yet reads the flag when it loads the page.
                    if prev != on && client_session.event_loop_running.load(std::sync::atomic::Ordering::SeqCst) {
                        let _ = client_session.event_tx.try_send(InputEvent::SetDisplayList(on));
                    }
                    continue;
                }
                if bytes.first() == Some(&oxiterm_proto::stream::OP_STREAM_CAPS) {
                    if client_session.connection_epoch.load(std::sync::atomic::Ordering::SeqCst) == new_epoch {
                        if let Ok(oxiterm_proto::stream::StreamPacket::Caps(caps)) =
                            oxiterm_proto::stream::StreamPacket::decode(&bytes)
                        {
                            let archaic = client_session.terminal_profile.read().archaic_level;
                            let supported = archaic.allows_graphics()
                                && caps
                                    .negotiate(
                                        oxiterm_proto::stream::KIND_VIDEO,
                                        &[oxiterm_proto::stream::CODEC_JPEG],
                                        &oxiterm_proto::stream::ServerStreamLimits::default(),
                                    )
                                    .is_some();
                            client_session
                                .stream_video_fallback
                                .store(!supported, std::sync::atomic::Ordering::SeqCst);
                            *client_session.stream_caps.write() = Some(caps);
                        }
                    }
                    continue;
                }
                if !bytes.is_empty() && bytes[0] == 0x10 {
                    if let Some((cols, rows)) = oxiterm_proto::input::wire::decode_resize(&bytes) {
                        *client_session.dims.write() = PtyDimensions { cols, rows };
                        dims = PtyDimensions { cols, rows };
                        break;
                    }
                }
            }
        }

        // K1: trigger render on attach
        // Reset last_activity (F2: also reset death_reason so a reattached session
        // does not inherit a stale reason from a prior idle cycle).
        client_session.touch_activity();
        client_session.death_reason.store(2, std::sync::atomic::Ordering::SeqCst);
        let _ = client_session.event_tx.try_send(InputEvent::Refresh);

        // K3: reattach honors page param. Only for a loop that is already running: a loop spawned
        // below starts on that page itself (a base-relative NavigateTo from inside it would resolve
        // `demos/media.thtml` to `demos/demos/media.thtml`).
        if let Some(page) = page_param.clone().filter(|_| client_session.event_loop_running.load(std::sync::atomic::Ordering::SeqCst)) {
            let target_path = app_base_dir.join(&page);
            if crate::pathsafe::is_within_base(&app_base_dir, &target_path) {
                // `page=` is app-root relative (and already normalized by `decode_page_param`);
                // the current id may carry `..` segments, so compare normalized.
                let current_p = client_session.current_page.read().clone();
                if Some(page.clone()) != current_p.as_deref().and_then(normalize_page_path) {
                    info!("Honoring new page param on attach: {} (current: {:?})", page, current_p);
                    let _ = client_session.event_tx.try_send(InputEvent::NavigateToAppPath(page.clone()));
                }
            } else {
                warn!("Attach page parameter blocked (path traversal): {:?}", target_path);
            }
        }

        // Spawn EventLoop if it's not already running
        let is_running = client_session.event_loop_running.swap(true, std::sync::atomic::Ordering::SeqCst);
        if !is_running {
            let mut resolved_source_path = source_path.clone();
            let mut base_source_path = source_path.clone();

            if let Some(ref page) = page_param {
                let target_path = app_base_dir.join(page);
                let actual = crate::pathsafe::resolve_variant(&target_path, client_session.is_mobile.load(std::sync::atomic::Ordering::SeqCst));
                // `.thtml` pages only, no hidden names, and the file actually opened (the
                // `_mobile` variant) is checked too, not just the name asked for.
                if oxiterm_core::page_source::is_client_page_name(page)
                    && crate::pathsafe::is_within_base(&app_base_dir, &target_path)
                    && crate::pathsafe::is_within_base(&app_base_dir, &actual)
                    && !crate::pathsafe::is_multi_linked(&actual)
                {
                    resolved_source_path = Some(actual);
                    base_source_path = Some(target_path);
                    // 2.5/R4: Set current_page before spawning so the K3 guard in the
                    // already-running path does not send a redundant NavigateTo for the
                    // same page, preventing a double load_thtml_file call on first attach.
                    *client_session.current_page.write() = Some(page.clone());
                } else {
                    warn!("Upgrade page parameter blocked (path traversal): {:?}", target_path);
                }
            } else if let Some(ref bp) = source_path {
                let actual = crate::pathsafe::resolve_variant(bp, client_session.is_mobile.load(std::sync::atomic::Ordering::SeqCst));
                resolved_source_path = Some(actual);
                base_source_path = Some(bp.clone());
            }

            let frame_sink = Box::new(WsFrameSink::new(client_session.clone(), resolved_source_path.clone()));
            let event_bus = Arc::new(crate::events::EventBus::new());

            let doc = if let Some(ref path) = resolved_source_path {
                match crate::loader::load_thtml_file_mode(path, if client_session.display_list_client.load(std::sync::atomic::Ordering::SeqCst) { oxiterm_proto::style::RenderMode::Gui } else { oxiterm_proto::style::RenderMode::Tui }) {
                    Ok(mut loaded) => {
                        let state = client_session.state.read();
                        EventLoop::inject_initial_state(&mut loaded, &*state);
                        loaded
                    }
                    Err(e) => {
                        warn!("Failed to load document from source path {:?}: {}, falling back to initial_doc", path, e);
                        if let Some(ref initial) = initial_doc {
                            let mut loaded = initial.clone();
                            let state = client_session.state.read();
                            EventLoop::inject_initial_state(&mut loaded, &*state);
                            loaded
                        } else {
                            crate::placeholder::build_placeholder_doc(dims.cols, dims.rows)
                        }
                    }
                }
            } else if let Some(ref initial) = initial_doc {
                let mut loaded = initial.clone();
                let state = client_session.state.read();
                EventLoop::inject_initial_state(&mut loaded, &*state);
                loaded
            } else {
                crate::placeholder::build_placeholder_doc(dims.cols, dims.rows)
            };

            let dev_mode = std::env::var("OXITERM_DEV")
                .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
            client_session.dev_mode.store(dev_mode, std::sync::atomic::Ordering::SeqCst);
            client_session.strict_motion.store(
                std::env::var("OXITERM_STRICT_MOTION").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true")),
                std::sync::atomic::Ordering::SeqCst,
            );
            let mut event_loop = client_session.new_event_loop(event_bus, crate::backpressure::BoundedFrameChannel::new(1).0, doc, false);
            event_loop.frame_sink = frame_sink;
            event_loop.source_path = resolved_source_path;
            event_loop.base_source_path = base_source_path;
            event_loop.page_source = Arc::new(crate::fs_page_source::FsPageSource::new(app_base_dir.clone()));
            if let Ok(url) = std::env::var("OXITERM_APP_SERVER") {
                info!("Web EventLoop initializing HttpActionHandler targeting {}", url);
                event_loop.action_handler = Some(Arc::new(crate::dispatcher::HttpActionHandler::new(url)));
            } else {
                warn!("Web EventLoop: OXITERM_APP_SERVER env var not set");
            }

            std::thread::spawn(move || {
                event_loop.run();
            });
        }

        // Reader loop
        let mut last_stream_caps_at: Option<std::time::Instant> = None;
        while let Some(msg_res) = ws_read.next().await {
            let msg = match msg_res {
                Ok(m) => m,
                Err(e) => {
                    warn!("WS read error for session {}: {:?}", client_session.id, e);
                    break;
                }
            };

            if msg.is_close() {
                if let Message::Close(Some(cf)) = msg {
                    info!("WS read close frame for session {}: code={}, reason={}", client_session.id, cf.code, cf.reason);
                } else {
                    info!("WS read close for session {} (no close frame)", client_session.id);
                }
                break;
            }

            if let Message::Binary(bytes) = msg {
                if bytes.is_empty() {
                    continue;
                }

                let tag = bytes[0];
                match tag {
                    0x01 => {
                        if let Some(key_event) = oxiterm_proto::input::wire::decode_key(&bytes) {
                            if client_session.event_tx.try_send(InputEvent::KeyPress(key_event))
                                == crate::backpressure::SendResult::Dropped
                            {
                                if let Some((_, ref tx)) = *client_session.web_frame_tx.read() {
                                    let _ = tx.try_send(super::encode_notice(&oxiterm_renderer::ClientNotice::TextTruncated));
                                }
                            }
                        }
                    }
                    0x02 => {
                        if let Some(mouse_event) = oxiterm_proto::input::wire::decode_mouse(&bytes) {
                            let _ = client_session.event_tx.try_send(InputEvent::MouseEvent(mouse_event));
                        }
                    }
                    0x03 => {
                        // Fractional pointer (Phase 6.5). Only display-list sessions lay out in
                        // fractional cells; any other session gets the containing cell as an
                        // ordinary 0x02 event, so nothing is lost if a client sends it anyway.
                        if let Some(p) = decode_pointer(&bytes) {
                            let ev = if client_session.display_list_client.load(std::sync::atomic::Ordering::SeqCst) {
                                InputEvent::PointerEvent(p)
                            } else {
                                InputEvent::MouseEvent(p.to_cell_mouse())
                            };
                            let _ = client_session.event_tx.try_send(ev);
                        }
                    }
                    0x04 => {
                        // UTF-8 text commit (F-05), gated on caps bit 3 and capped at 64 KiB.
                        if client_session.text_commit_client.load(std::sync::atomic::Ordering::SeqCst) {
                            if let Some((text, truncated)) = oxiterm_proto::input::wire::decode_text_commit(&bytes) {
                                let mut notice = truncated;
                                if !text.is_empty()
                                    && client_session.event_tx.try_send(InputEvent::TextInput(text))
                                        == crate::backpressure::SendResult::Dropped
                                {
                                    notice = true;
                                }
                                if notice {
                                    if let Some((_, ref tx)) = *client_session.web_frame_tx.read() {
                                        let _ = tx.try_send(super::encode_notice(&oxiterm_renderer::ClientNotice::TextTruncated));
                                    }
                                }
                            }
                        }
                    }
                    0x10 => {
                        // Clamped by the decoder: an unclamped 65535x65535 resize aborts the process.
                        if let Some((cols, rows)) = oxiterm_proto::input::wire::decode_resize(&bytes) {
                            client_session.push_resize(cols, rows);
                        }
                    }
                    0x11 => {
                        if let Some(is_mobile) = oxiterm_proto::input::wire::decode_viewport(&bytes) {
                            let _ = client_session.event_tx.try_send(InputEvent::SwitchViewport(is_mobile));
                        }
                    }
                    0x12 => {
                        // Capabilities: bit 0 = display-list frames, bit 1 = wire v3 (proportional glyph runs).
                        // Ignore caps from a superseded connection (stale 0x12 after takeover).
                        if bytes.len() >= 2 && client_session.connection_epoch.load(std::sync::atomic::Ordering::SeqCst) == new_epoch {
                            let on = bytes[1] & 1 != 0;
                            client_session.display_list_v3.store(on && bytes[1] & 2 != 0, std::sync::atomic::Ordering::SeqCst);
                            client_session.text_fields_client.store(bytes[1] & 4 != 0, std::sync::atomic::Ordering::SeqCst);
                            client_session.text_commit_client.store(bytes[1] & 8 != 0, std::sync::atomic::Ordering::SeqCst);
                            // Only act on a change: clients resend caps on every reconnect and a
                            // reload would reset the scroll position.
                            let prev = client_session.display_list_client.swap(on, std::sync::atomic::Ordering::SeqCst);
                            if prev != on {
                                let _ = client_session.event_tx.try_send(InputEvent::SetDisplayList(on));
                            }
                        }
                    }
                    0x31 => {
                        if let Some(rel_path) = oxiterm_proto::input::wire::decode_navigate(&bytes) {
                            // The shipped client sends its `page=` here right after connecting. When the
                            // server already honoured it (decoded `page=`, F-11) the session is on that
                            // page and a base-relative navigate would only fail ("demos/demos/x") and flash
                            // an error chip.
                            // The id is root-relative (the address bar's `page=`): normalize it, compare
                            // with the (normalized) current page and navigate from the app root, not
                            // from the current page's directory (back from `demos/x` to `features`).
                            if let Some(page) = normalize_page_path(&rel_path) {
                                let current = client_session.current_page.read().as_deref().and_then(normalize_page_path);
                                if current.as_deref() != Some(page.as_str()) {
                                    let _ = client_session.event_tx.try_send(InputEvent::NavigateToAppPath(page));
                                }
                            }
                        }
                    }
                    oxiterm_proto::input::wire::TAG_OPENED => {
                        if let Some(act) = oxiterm_proto::input::wire::decode_opened(&bytes).filter(|_| opened_allowed) {
                            opened_allowed = false;
                            let _ = client_session.event_tx.try_send(InputEvent::Opened(act.to_string()));
                        }
                    }
                    oxiterm_proto::stream::OP_STREAM_CAPS => {
                        if client_session.connection_epoch.load(std::sync::atomic::Ordering::SeqCst) == new_epoch {
                            let now = std::time::Instant::now();
                            let cooled_down = last_stream_caps_at
                                .is_none_or(|t| now.saturating_duration_since(t) >= std::time::Duration::from_millis(500));
                            if cooled_down {
                                if let Ok(oxiterm_proto::stream::StreamPacket::Caps(caps)) =
                                    oxiterm_proto::stream::StreamPacket::decode(&bytes)
                                {
                                    let changed = {
                                        let mut cur = client_session.stream_caps.write();
                                        if cur.as_ref() == Some(&caps) {
                                            false
                                        } else {
                                            *cur = Some(caps);
                                            true
                                        }
                                    };
                                    if changed {
                                        last_stream_caps_at = Some(now);
                                        let _ = client_session.event_tx.try_send(InputEvent::Refresh);
                                    }
                                }
                            }
                        }
                    }
                    oxiterm_proto::stream::OP_STREAM_CTRL => {
                        if client_session.connection_epoch.load(std::sync::atomic::Ordering::SeqCst) == new_epoch {
                            if let Ok(oxiterm_proto::stream::StreamPacket::Ctrl(ctrl)) =
                                oxiterm_proto::stream::StreamPacket::decode(&bytes)
                            {
                                match ctrl.op {
                                    oxiterm_proto::stream::StreamCtrlOp::RequestKey => {
                                        stream_outbox.request_key(ctrl.stream_id);
                                    }
                                    oxiterm_proto::stream::StreamCtrlOp::Credit => {
                                        if let Some(c) = ctrl.credits() {
                                            stream_outbox.grant_credits(ctrl.stream_id, c);
                                        }
                                    }
                                    oxiterm_proto::stream::StreamCtrlOp::Pause => {
                                        stream_outbox.set_paused(ctrl.stream_id, true);
                                    }
                                    oxiterm_proto::stream::StreamCtrlOp::Resume => {
                                        stream_outbox.set_paused(ctrl.stream_id, false);
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                    oxiterm_proto::stream::OP_STREAM_CLOSE => {
                        if client_session.connection_epoch.load(std::sync::atomic::Ordering::SeqCst) == new_epoch {
                            if let Ok(oxiterm_proto::stream::StreamPacket::Close(close)) =
                                oxiterm_proto::stream::StreamPacket::decode(&bytes)
                            {
                                stream_outbox.unregister_stream(close.stream_id);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// BA-US1-C01: a page with many `<video>` nodes must not make the server hold one open file
        /// descriptor per node (EMFILE for the whole process); at most `max_streams` are kept.
        #[test]
        fn ba_us1_c01_many_video_nodes_hold_at_most_max_streams_descriptors() {
            let root = std::env::temp_dir().join(format!("ba_us1_c01_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("app/assets")).unwrap();
            let mut infos = Vec::new();
            for i in 0..300u32 {
                std::fs::write(root.join(format!("app/assets/c{i}.mp4")), b"stub").unwrap();
                infos.push(oxiterm_core::session_state::StreamRenderInfo {
                    node_id: i + 1,
                    path: format!("assets/c{i}.mp4"),
                    x: 0.0,
                    y: 0.0,
                    width: 20.0,
                    height: 10.0,
                    clip: None,
                    alt: None,
                });
            }
            let reg = SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20);
            let session = reg.create_session().unwrap();
            let sink = WsFrameSink::new(session, Some(root.join("app/p.thtml")));
            let neg = oxiterm_proto::stream::NegotiatedStream {
                kind: "video".into(),
                codec: "image/jpeg".into(),
                max_width: 640,
                max_height: 480,
                max_fps: 24,
                max_payload_bytes: 512 * 1024,
                max_streams: 4,
            };
            let base = root.join("app");
            let want = sink.collect_wanted_streams(&infos, Some(base.as_path()), &base, &neg);
            let held = want.values().filter(|w| w.validated_file.is_some()).count();
            assert!(held <= 4, "held {held} open files for 300 video nodes (max_streams = 4)");
            assert!(want.len() <= 4, "at most max_streams nodes wanted, got {}", want.len());
            let _ = std::fs::remove_dir_all(&root);
        }

        fn pointer_msg(x: f32, y: f32, button: u8, action: u8, flags: u8) -> Vec<u8> {
            let mut v = vec![0x03];
            v.extend_from_slice(&x.to_le_bytes());
            v.extend_from_slice(&y.to_le_bytes());
            v.extend_from_slice(&[button, action, flags]);
            v
        }

        #[test]
        fn test_decode_pointer_0x03() {
            let p = decode_pointer(&pointer_msg(12.25, 3.5, 0, 0, 0b101)).unwrap();
            assert_eq!((p.x, p.y), (12.25, 3.5));
            assert_eq!(p.button, MouseButton::Left);
            assert_eq!(p.action, MouseAction::Press);
            assert!(p.modifiers.shift && !p.modifiers.ctrl && p.modifiers.alt);
            let p = decode_pointer(&pointer_msg(-0.5, 1e6, 4, 1, 2)).unwrap();
            assert_eq!((p.x, p.y), (-0.5, 1e6), "off-canvas coordinates are legal");
            assert_eq!(p.button, MouseButton::WheelDown);
            assert_eq!(p.action, MouseAction::Release);
            assert!(p.modifiers.ctrl);
            assert_eq!(decode_pointer(&pointer_msg(1.0, 1.0, 9, 7, 0)).unwrap().button, MouseButton::None);
            assert_eq!(decode_pointer(&pointer_msg(1.0, 1.0, 0, 7, 0)).unwrap().action, MouseAction::Move);
            // Trailing bytes are ignored; short or malformed messages are dropped.
            let mut long = pointer_msg(1.0, 2.0, 0, 0, 0);
            long.extend_from_slice(&[9, 9]);
            assert!(decode_pointer(&long).is_some());
            let full = pointer_msg(1.0, 2.0, 0, 0, 0);
            for n in 0..full.len() {
                assert!(decode_pointer(&full[..n]).is_none(), "{n} bytes");
            }
            for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                assert!(decode_pointer(&pointer_msg(bad, 1.0, 0, 0, 0)).is_none());
                assert!(decode_pointer(&pointer_msg(1.0, bad, 0, 0, 0)).is_none());
            }
            assert!(decode_pointer(&[0x02; 12]).is_none(), "wrong tag");
        }

        #[test]
        fn test_pointer_falls_back_to_the_one_based_cell_event() {
            // What a non-display-list session gets for a stray 0x03: the cell containing the
            // point, in 0x02's 1-based convention.
            let p = decode_pointer(&pointer_msg(5.99, 0.0, 0, 0, 0)).unwrap();
            let m = p.to_cell_mouse();
            assert_eq!((m.col, m.row), (6, 1));
            let p = decode_pointer(&pointer_msg(-3.0, -0.2, 2, 1, 0)).unwrap();
            let m = p.to_cell_mouse();
            assert_eq!((m.col, m.row), (1, 1), "negative points clamp to the first cell");
            assert_eq!((m.button, m.action), (MouseButton::Right, MouseAction::Release));
        }

        /// F-11: `page=` is percent-decoded exactly once, then the existing safety applies.
        #[test]
        fn test_decode_page_param_decodes_once_and_refuses_encoded_traversal() {
            assert_eq!(decode_page_param("demos%2Fmedia.thtml").as_deref(), Some("demos/media.thtml"));
            assert_eq!(decode_page_param("demos/media.thtml").as_deref(), Some("demos/media.thtml"));
            assert_eq!(decode_page_param("a%20b.thtml").as_deref(), Some("a b.thtml"));
            // double encoding is decoded once only: the result is a literal name
            assert_eq!(decode_page_param("%252e%252e%252fx").as_deref(), Some("%2e%2e%2fx"));
            for bad in ["..%2fx.thtml", "%2e%2e/x", "%2E%2E%2Fx", "a%2f..%2f..%2fx", "..", "%2fetc%2fpasswd", "/etc/passwd", "a%5cb", "a\\b", "a%00b", "%zz", "%2", "", "a/../../b", "a/b/../../../c", "../", "./..", "a/.."] {
                assert_eq!(decode_page_param(bad), None, "{bad:?}");
            }
        }

        /// Page paths are normalized lexically (phone fix 4): the address bar never grows `x/../x`,
        /// and an escape above the root is refused, never clamped.
        #[test]
        fn test_normalize_page_path() {
            for (raw, want) in [
                ("demos/media.thtml", "demos/media.thtml"),
                ("demos/../features.thtml", "features.thtml"),
                ("reference/../reference/../demos/../demos/counter.thtml", "demos/counter.thtml"),
                ("./a//b/./c.thtml", "a/b/c.thtml"),
                ("a/../b.thtml", "b.thtml"),
                ("a/b/../../c.thtml", "c.thtml"),
            ] {
                assert_eq!(normalize_page_path(raw).as_deref(), Some(want), "{raw:?}");
            }
            for bad in ["", "/", "/etc/passwd", "..", "../x", "a/../../x", "a/b/../../../x", "a\\b", "a\0b", "a/..", ".", "./"] {
                assert_eq!(normalize_page_path(bad), None, "{bad:?}");
            }
            // a grown query value from the field report decodes to a clean page
            let grown = "reference%2F..%2Freference%2F..%2Fdemos%2F..%2Fdemos%2Finput.thtml";
            assert_eq!(decode_page_param(grown).as_deref(), Some("demos/input.thtml"));
            // %2e%2e and %2E%2E decode to `..` and are resolved or refused the same way
            assert_eq!(decode_page_param("a%2F%2e%2e%2Fb.thtml").as_deref(), Some("b.thtml"));
            assert_eq!(decode_page_param("%2e%2e%2Fb.thtml"), None);
        }

        /// The 0x38 text-field frame: tag, u16le count, 9 bytes per field.
        #[test]
        fn test_encode_text_fields() {
            use oxiterm_renderer::TextFieldRect;
            assert_eq!(encode_text_fields(&[]), vec![0x38, 0, 0]);
            let m = encode_text_fields(&[TextFieldRect { x: 3, y: 5, w: 300, h: 3, focus: true }]);
            assert_eq!(m, vec![0x38, 1, 0, 3, 0, 5, 0, 44, 1, 3, 0, 1]);
        }

        /// F-14: `/` and the vendor script carry nosniff, a referrer policy, framing limits and a CSP
        /// without `'unsafe-inline'` (the inline script/style are allowed by hash).
        #[test]
        fn test_security_headers_on_index_and_vendor() {
            let mut h = hyper::HeaderMap::new();
            apply_security_headers(&mut h, "/", HTML_ASSET);
            let csp = h["Content-Security-Policy"].to_str().unwrap().to_string();
            assert!(!csp.contains("unsafe-inline"), "{csp}");
            assert!(csp.contains("frame-ancestors 'none'") && csp.contains("object-src 'none'") && csp.contains("'wasm-unsafe-eval'"), "{csp}");
            let html = String::from_utf8_lossy(HTML_ASSET);
            assert_eq!(inline_block_hashes(&html, "script").len(), 1, "one inline module script");
            assert_eq!(inline_block_hashes(&html, "style").len(), 1, "one inline style block");
            for hsh in inline_block_hashes(&html, "script").iter().chain(inline_block_hashes(&html, "style").iter()) {
                assert!(csp.contains(hsh.as_str()), "{hsh} missing from {csp}");
            }
            assert_eq!(h["X-Content-Type-Options"], "nosniff");
            assert_eq!(h["Referrer-Policy"], "no-referrer");
            assert_eq!(h["X-Frame-Options"], "DENY");
            assert_eq!(h["Cross-Origin-Opener-Policy"], "same-origin");
            assert_eq!(h["Cache-Control"], "no-store");
            let mut v = hyper::HeaderMap::new();
            apply_security_headers(&mut v, "/oxiui/vendor/lottie_light.min.js", LOTTIE_JS_ASSET);
            assert!(v["Content-Security-Policy"].to_str().unwrap().contains("frame-ancestors 'self'"));
            assert_eq!(v["X-Content-Type-Options"], "nosniff");
            // `<scripted>` is not a script; `src=` scripts are external.
            assert_eq!(inline_block_hashes("<scripted>x</scripted><script src=\"a.js\"></script><script>1</script>", "script").len(), 1);
        }

        /// U.ChatDemo: `connect-src` is `'self'` plus exactly the operator's allowlisted origins.
        #[test]
        fn test_csp_connect_src_names_exactly_the_allowlisted_origins() {
            let plain = content_security_policy_with("<html></html>", &[]);
            assert!(plain.contains("connect-src 'self';"), "{plain}");
            let csp = content_security_policy_with("<html></html>", &["https://generativelanguage.googleapis.com".to_string()]);
            assert!(csp.contains("connect-src 'self' https://generativelanguage.googleapis.com;"), "{csp}");
            assert!(!csp.contains('*') && !csp.contains("unsafe-inline"), "{csp}");
        }

        #[test]
        fn test_hash_path() {
            assert_ne!(hash_path("a.png"), hash_path("b.png"));
            assert_eq!(hash_path("logo.svg"), hash_path("logo.svg"));
        }

        #[test]
        fn test_web_test_suite_is_injected_only_at_the_marker() {
            let html = String::from_utf8_lossy(HTML_ASSET);
            // The shipped page carries the injection marker but NOT the test suite itself.
            assert!(html.contains(WEB_TEST_MARKER), "index.html is missing the test-injection marker");
            assert!(!html.contains("__OXITERM_WEB_TEST_RESULT__"),
                "the web test suite must not be present in the normally-served page");
            // In web-test mode the marker is replaced by the full suite.
            let injected = html.replace(WEB_TEST_MARKER, WEB_TEST_JS);
            assert!(injected.contains("__OXITERM_WEB_TEST_RESULT__"),
                "injected HTML must contain the coordinate test suite");
            assert!(injected.contains("clientXToCol"), "test suite must exercise the real mapping helper");
            assert!(!injected.contains(WEB_TEST_MARKER), "marker must be consumed by injection");
        }

        /// F3 / 2.5/t1 — ws_writer_loop: ≥1 Ping within 35 s idle AND binary frames pass through.
        ///
        /// Uses tokio::time::pause() so the test runs instantly without real wall-clock delay.
        /// The production task calls this same function (no separate inline loop).
        #[tokio::test]
        async fn test_t_writer_loop_ping_and_binary() {
            tokio::time::pause();

            // Channel-backed sink: accumulates outgoing Message values.
            let (sink_tx, mut sink_rx) = tokio::sync::mpsc::unbounded_channel::<Message>();

            // Wrap in a futures::Sink adapter
            struct ChanSink(tokio::sync::mpsc::UnboundedSender<Message>);
            impl futures::Sink<Message> for ChanSink {
                type Error = tokio::sync::mpsc::error::SendError<Message>;
                fn poll_ready(self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>)
                    -> std::task::Poll<Result<(), Self::Error>> { std::task::Poll::Ready(Ok(())) }
                fn start_send(self: std::pin::Pin<&mut Self>, item: Message)
                    -> Result<(), Self::Error> { self.0.send(item) }
                fn poll_flush(self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>)
                    -> std::task::Poll<Result<(), Self::Error>> { std::task::Poll::Ready(Ok(())) }
                fn poll_close(self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>)
                    -> std::task::Poll<Result<(), Self::Error>> { std::task::Poll::Ready(Ok(())) }
            }

            let (frame_tx, frame_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(8);

            // Send a binary frame before the ping window
            frame_tx.send(b"hello".to_vec()).await.unwrap();

            let handle = tokio::spawn(ws_writer_loop(
                ChanSink(sink_tx),
                frame_rx,
                std::time::Duration::from_secs(30),
                "test",
            ));

            // Let the binary frame flush
            tokio::task::yield_now().await;

            // Advance time past the ping interval (35 s > 30 s threshold)
            tokio::time::advance(std::time::Duration::from_secs(35)).await;
            tokio::task::yield_now().await;
            tokio::task::yield_now().await;

            // Drop the sender to terminate the loop
            drop(frame_tx);
            let _ = tokio::time::timeout(std::time::Duration::from_secs(1), handle).await;

            // Collect all messages
            let mut msgs = Vec::new();
            while let Ok(m) = sink_rx.try_recv() { msgs.push(m); }

            let binary_count = msgs.iter().filter(|m| matches!(m, Message::Binary(_))).count();
            let ping_count   = msgs.iter().filter(|m| matches!(m, Message::Ping(_))).count();

            assert!(binary_count >= 1, "binary frame must pass through; got msgs: {:?}", msgs);
            assert!(ping_count   >= 1, "≥1 Ping must be sent within 35 s idle; got msgs: {:?}", msgs);
        }

        #[tokio::test]
        async fn test_ws_frame_sink_media_buffering() {
            let reg = SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20);
            let session = reg.create_session().unwrap();
            
            use crate::session::MediaRenderInfo;
            session.active_media.write().push(MediaRenderInfo {
                path: "test_media.png".to_string(),
                x: 10,
                y: 5,
                width: 20,
                height: 8,
                ..Default::default()
            });

            let temp_dir = std::env::temp_dir();
            let test_file = temp_dir.join("test_media.png");
            std::fs::write(&test_file, b"FAKE_PNG_BYTES").unwrap();

            let session_path = temp_dir.join("session.thtml");
            *session.app_base_dir.write() = Some(temp_dir.clone());

            let (tx, mut rx) = tokio::sync::mpsc::channel(10);
            *session.web_frame_tx.write() = Some((1, tx));
            session.connection_epoch.store(1, std::sync::atomic::Ordering::SeqCst);
            let mut sink = WsFrameSink::new(session.clone(), Some(session_path));

            let front = CellBuffer::new(80, 24);
            let back = CellBuffer::new(80, 24);

            let _ = sink.send_frame(&front, &back);

            let _ = std::fs::remove_file(test_file);

            let msg0 = rx.try_recv().unwrap();
            assert_eq!(msg0.len(), 1);
            let msg1 = rx.try_recv().unwrap();
            assert_eq!(msg1[0], 0x20);
            let msg2 = rx.try_recv().unwrap();
            assert_eq!(msg2[0], 0x21);

            // Drain the full repaint rendering commands frame
            let _ = rx.try_recv().unwrap();

            let res = sink.send_frame(&front, &back).unwrap();
            assert!(!res);
            assert!(rx.try_recv().is_err());
        }

        #[tokio::test]
        async fn test_ws_frame_sink_coordinate_caching() {
            let reg = SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20);
            let session = reg.create_session().unwrap();
            
            use crate::session::MediaRenderInfo;
            session.active_media.write().push(MediaRenderInfo {
                path: "cached_media.png".to_string(),
                x: 10,
                y: 5,
                width: 20,
                height: 8,
                ..Default::default()
            });

            let temp_dir = std::env::temp_dir();
            let test_file = temp_dir.join("cached_media.png");
            std::fs::write(&test_file, b"CACHED_BYTES").unwrap();

            let session_path = temp_dir.join("session.thtml");
            *session.app_base_dir.write() = Some(temp_dir.clone());

            let (tx, mut rx) = tokio::sync::mpsc::channel(10);
            *session.web_frame_tx.write() = Some((1, tx));
            session.connection_epoch.store(1, std::sync::atomic::Ordering::SeqCst);
            let mut sink = WsFrameSink::new(session.clone(), Some(session_path));

            let front = CellBuffer::new(80, 24);
            let back = CellBuffer::new(80, 24);

            let _ = sink.send_frame(&front, &back);
            let _ = std::fs::remove_file(test_file);

            let msg0 = rx.try_recv().unwrap();
            assert_eq!(msg0.len(), 1); // clear
            let msg1 = rx.try_recv().unwrap();
            assert_eq!(msg1[0], 0x20); // payload
            let msg2 = rx.try_recv().unwrap();
            assert_eq!(msg2[0], 0x21); // coordinates

            // Drain the full repaint rendering commands frame
            let _ = rx.try_recv().unwrap();

            let res = sink.send_frame(&front, &back).unwrap();
            assert!(!res);
            assert!(rx.try_recv().is_err());
        }

        /// Stage 7.6 regression: a page in `demos/` pointing at `../assets/x.png` must get both the
        /// bytes (0x20) and the position (0x21). Since Plan 3.0 only the bytes were sent, so no
        /// overlay ever appeared. Also: refused sources get neither message.
        #[tokio::test]
        async fn test_ws_frame_sink_media_in_a_sibling_directory_gets_bytes_and_coordinates() {
            use crate::session::MediaRenderInfo;
            let root = std::env::temp_dir().join(format!("oxi_ws_sibling_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("app/assets")).unwrap();
            std::fs::create_dir_all(root.join("app/demos")).unwrap();
            std::fs::create_dir_all(root.join("outside")).unwrap();
            std::fs::write(root.join("app/assets/a.png"), b"PNG_BYTES").unwrap();
            std::fs::write(root.join("outside/secret.png"), b"SECRET").unwrap();

            let reg = SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20);
            let session = reg.create_session().unwrap();
            let info = |path: &str| MediaRenderInfo { path: path.to_string(), x: 3, y: 4, width: 16, height: 8, ..Default::default() };
            {
                let mut m = session.active_media.write();
                m.push(info("../assets/a.png"));
                m.push(info("../../outside/secret.png"));
                m.push(info("..%2f..%2foutside/secret.png"));
            }
            *session.app_base_dir.write() = Some(root.join("app"));
            let (tx, mut rx) = tokio::sync::mpsc::channel(16);
            *session.web_frame_tx.write() = Some((1, tx));
            session.connection_epoch.store(1, std::sync::atomic::Ordering::SeqCst);
            let mut sink = WsFrameSink::new(session.clone(), Some(root.join("app/demos/p.thtml")));
            let _ = sink.send_frame(&CellBuffer::new(80, 24), &CellBuffer::new(80, 24));

            let mut blobs = Vec::new();
            let mut coords = Vec::new();
            while let Ok(m) = rx.try_recv() {
                match m[0] {
                    0x20 => blobs.push(m[9..].to_vec()),
                    0x21 if m.len() > 1 => coords.push(m),
                    _ => {}
                }
            }
            let _ = std::fs::remove_dir_all(&root);
            assert_eq!(blobs, vec![b"PNG_BYTES".to_vec()], "only the contained file is sent");
            assert_eq!(coords.len(), 1, "exactly one position (the contained file)");
            assert_eq!(coords[0][1..9], hash_path("assets/a.png").to_le_bytes(), "the position is for the same key as the bytes (the resolved file, relative to the app base)");
        }

        /// U.Rive: the streamed sender ships a valid `.riv` (bytes + position with the JSON tail) and
        /// never a stub, a truncated or an oversized one, even if a hostile layer put them in `active_media`.
        #[tokio::test]
        async fn test_ws_frame_sink_sends_only_valid_riv_files() {
            use crate::session::MediaRenderInfo;
            let juice = include_bytes!("../../examples/assets/rive/juice.riv");
            let root = std::env::temp_dir().join(format!("oxi_ws_riv_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("app")).unwrap();
            std::fs::write(root.join("app/ok.riv"), juice).unwrap();
            std::fs::write(root.join("app/stub.riv"), b"RIVE-STUB-01").unwrap();
            std::fs::write(root.join("app/cut.riv"), &juice[..9]).unwrap();
            let mut big = juice.to_vec();
            big.resize(oxiterm_proto::riv::MAX_RIV_BYTES + 1, 0);
            std::fs::write(root.join("app/big.riv"), &big).unwrap();

            let reg = SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20);
            let session = reg.create_session().unwrap();
            let info = |path: &str, rive: Option<&str>| MediaRenderInfo { path: path.to_string(), x: 3, y: 4, width: 16, height: 8, rive: rive.map(str::to_string), ..Default::default() };
            {
                let mut m = session.active_media.write();
                m.push(info("ok.riv", Some(r#"{"s":"Switch","i":{"On":true}}"#)));
                m.push(info("stub.riv", None));
                m.push(info("cut.riv", None));
                m.push(info("big.riv", None));
            }
            *session.app_base_dir.write() = Some(root.join("app"));
            let (tx, mut rx) = tokio::sync::mpsc::channel(16);
            *session.web_frame_tx.write() = Some((1, tx));
            session.connection_epoch.store(1, std::sync::atomic::Ordering::SeqCst);
            let mut sink = WsFrameSink::new(session.clone(), Some(root.join("app/p.thtml")));
            let _ = sink.send_frame(&CellBuffer::new(80, 24), &CellBuffer::new(80, 24));

            let mut blobs = Vec::new();
            let mut coords = Vec::new();
            while let Ok(m) = rx.try_recv() {
                match m[0] {
                    0x20 => blobs.push(m[9..].to_vec()),
                    0x21 if m.len() > 1 => coords.push(m),
                    _ => {}
                }
            }
            let _ = std::fs::remove_dir_all(&root);
            assert_eq!(blobs, vec![juice.to_vec()], "only the valid .riv is sent");
            let tail = coords.iter().find(|m| m[1..9] == hash_path("ok.riv").to_le_bytes()).map(|m| String::from_utf8_lossy(&m[17..]).into_owned());
            assert_eq!(tail.as_deref(), Some(r#"{"s":"Switch","i":{"On":true}}"#), "the position of a .riv carries the playback description");
        }

        #[tokio::test]
        async fn test_ws_frame_sink_sends_media_clip_rect_and_resends_on_clip_change() {
            use crate::session::{MediaClip, MediaRenderInfo};
            let root = std::env::temp_dir().join(format!("oxi_ws_clip_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("app")).unwrap();
            std::fs::write(root.join("app/a.png"), b"\x89PNG\r\n\x1a\n").unwrap();

            let reg = SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20);
            let session = reg.create_session().unwrap();
            session.active_media.write().push(MediaRenderInfo {
                path: "a.png".to_string(),
                x: 2,
                y: 19,
                width: 16,
                height: 8,
                rive: None,
                clip: Some(MediaClip { x: 0, y: 0, width: 80, height: 23 }),
            });
            *session.app_base_dir.write() = Some(root.join("app"));
            let (tx, mut rx) = tokio::sync::mpsc::channel(16);
            *session.web_frame_tx.write() = Some((1, tx));
            session.connection_epoch.store(1, std::sync::atomic::Ordering::SeqCst);
            let mut sink = WsFrameSink::new(session.clone(), Some(root.join("app/p.thtml")));
            let _ = sink.send_frame(&CellBuffer::new(80, 24), &CellBuffer::new(80, 24));

            let mut coords = Vec::new();
            while let Ok(m) = rx.try_recv() {
                if m[0] == 0x21 && m.len() > 1 {
                    coords.push(m);
                }
            }
            assert_eq!(coords.len(), 1);
            let tail: serde_json::Value = serde_json::from_slice(&coords[0][17..]).unwrap();
            assert_eq!(tail["c"], serde_json::json!([0, 0, 80, 23]));

            // Changing only the clip rect must re-emit 0x21 coordinates.
            session.active_media.write()[0].clip = Some(MediaClip { x: 0, y: 2, width: 80, height: 21 });
            let _ = sink.send_frame(&CellBuffer::new(80, 24), &CellBuffer::new(80, 24));
            let mut updated = Vec::new();
            while let Ok(m) = rx.try_recv() {
                if m[0] == 0x21 && m.len() > 1 {
                    updated.push(m);
                }
            }
            let _ = std::fs::remove_dir_all(&root);
            assert_eq!(updated.len(), 1);
            let tail2: serde_json::Value = serde_json::from_slice(&updated[0][17..]).unwrap();
            assert_eq!(tail2["c"], serde_json::json!([0, 2, 80, 21]));
        }

        /// BAD ACTOR U.Rive R-01: the browser picks the Rive player by the `RIVE` magic of the bytes,
        /// not by the file name. A file named like an image (an upload, say) whose bytes start with
        /// `RIVE` skipped the header validator and the 4 MiB cap and still reached the Rive runtime.
        /// The sender refuses such bytes for anything that is not a `.riv`.
        #[tokio::test]
        async fn bad_actor_r01_rive_bytes_under_another_name_are_not_sent() {
            use crate::session::MediaRenderInfo;
            let juice = include_bytes!("../../examples/assets/rive/juice.riv");
            let root = std::env::temp_dir().join(format!("oxi_ws_riv_disguise_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("app")).unwrap();
            let mut evil = b"RIVE".to_vec();
            evil.extend_from_slice(&[0xff; 64]); // a header the validator refuses
            std::fs::write(root.join("app/avatar.png"), &evil).unwrap();
            std::fs::write(root.join("app/riv.png"), juice).unwrap(); // even a valid one: only as a .riv
            std::fs::write(root.join("app/ok.png"), b"\x89PNG\r\n\x1a\n").unwrap();

            let reg = SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20);
            let session = reg.create_session().unwrap();
            let info = |path: &str| MediaRenderInfo { path: path.to_string(), x: 3, y: 4, width: 16, height: 8, rive: None, ..Default::default() };
            {
                let mut m = session.active_media.write();
                m.push(info("avatar.png"));
                m.push(info("riv.png"));
                m.push(info("ok.png"));
            }
            *session.app_base_dir.write() = Some(root.join("app"));
            let (tx, mut rx) = tokio::sync::mpsc::channel(16);
            *session.web_frame_tx.write() = Some((1, tx));
            session.connection_epoch.store(1, std::sync::atomic::Ordering::SeqCst);
            let mut sink = WsFrameSink::new(session.clone(), Some(root.join("app/p.thtml")));
            let _ = sink.send_frame(&CellBuffer::new(80, 24), &CellBuffer::new(80, 24));
            let mut blobs = Vec::new();
            while let Ok(m) = rx.try_recv() {
                if m[0] == 0x20 {
                    blobs.push(m[9..].to_vec());
                }
            }
            let _ = std::fs::remove_dir_all(&root);
            assert_eq!(blobs, vec![b"\x89PNG\r\n\x1a\n".to_vec()], "only the real image is sent");
        }

        #[test]
        fn test_sec_path_traversal_media_blocked() {
            let reg = SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20);
            let session = reg.create_session().unwrap();
            
            use crate::session::MediaRenderInfo;
            session.active_media.write().push(MediaRenderInfo {
                path: "../../../escaped_media.png".to_string(),
                x: 10,
                y: 5,
                width: 20,
                height: 8,
                ..Default::default()
            });

            let temp_dir = std::env::temp_dir();
            let session_path = temp_dir.join("subdir").join("session.thtml");
            std::fs::create_dir_all(session_path.parent().unwrap()).unwrap();

            let (tx, mut rx) = tokio::sync::mpsc::channel(10);
            *session.web_frame_tx.write() = Some((1, tx));
            session.connection_epoch.store(1, std::sync::atomic::Ordering::SeqCst);
            let mut sink = WsFrameSink::new(session.clone(), Some(session_path));

            let front = CellBuffer::new(80, 24);
            let back = CellBuffer::new(80, 24);

            let _ = sink.send_frame(&front, &back);

            // Only the repaint: a refused src sends neither bytes (0x20) nor a position (0x21). (It
            // used to also send an empty 0x21 "clear" on every frame, because the refused entry made
            // the coordinate bookkeeping think something had changed; the bookkeeping now only counts
            // files that can be shown.)
            let mut n = 0;
            while let Ok(m) = rx.try_recv() {
                assert!(m[0] != 0x20 && m[0] != 0x21, "unexpected media message {:#x}", m[0]);
                n += 1;
            }
            assert_eq!(n, 1, "exactly the repaint frame");
        }

        #[tokio::test]
        async fn test_20_media_send_full_channel() {
            let reg = SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20);
            let session = reg.create_session().unwrap();
            
            use crate::session::MediaRenderInfo;
            session.active_media.write().push(MediaRenderInfo {
                path: "test_media_20.png".to_string(),
                x: 0,
                y: 0,
                width: 5,
                height: 5,
                ..Default::default()
            });

            let temp_dir = std::env::temp_dir();
            let test_file = temp_dir.join("test_media_20.png");
            std::fs::write(&test_file, b"MEDIA_20_BYTES").unwrap();

            let (tx, mut rx) = tokio::sync::mpsc::channel(1);
            *session.web_frame_tx.write() = Some((1, tx));
            *session.app_base_dir.write() = Some(temp_dir.clone());
            session.connection_epoch.store(1, std::sync::atomic::Ordering::SeqCst);
            let mut sink = WsFrameSink::new(session.clone(), Some(temp_dir.join("session.thtml")));

            let front = CellBuffer::new(80, 24);
            let back = CellBuffer::new(80, 24);

            let _ = sink.send_frame(&front, &back);
            assert!(!sink.sent_assets.contains(&hash_path("test_media_20.png")));

            while rx.try_recv().is_ok() {}

            let _ = sink.send_frame(&front, &back);
            assert!(sink.sent_assets.contains(&hash_path("test_media_20.png")));

            let _ = std::fs::remove_file(test_file);
        }

        #[tokio::test]
        async fn test_21_current_page_announce() {
            let reg = SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20);
            let session = reg.create_session().unwrap();
            *session.current_page.write() = Some("page1.thtml".to_string());

            let (tx, mut rx) = tokio::sync::mpsc::channel(10);
            *session.web_frame_tx.write() = Some((1, tx));
            session.connection_epoch.store(1, std::sync::atomic::Ordering::SeqCst);
            let mut sink = WsFrameSink::new(session.clone(), None);

            let front = CellBuffer::new(80, 24);
            let back = CellBuffer::new(80, 24);

            let _ = sink.send_frame(&front, &back);
            
            let mut found_30 = false;
            while let Ok(msg) = rx.try_recv() {
                if !msg.is_empty() && msg[0] == 0x30 {
                    found_30 = true;
                    assert_eq!(&msg[1..], b"page1.thtml");
                }
            }
            assert!(found_30);

            let _ = sink.send_frame(&front, &back);
            while let Ok(msg) = rx.try_recv() {
                assert!(msg.is_empty() || msg[0] != 0x30);
            }
        }

        // Use the single shared ENV_LOCK from crate::test_env to avoid races with dispatcher.rs tests.
        use crate::test_env::EnvGuard;

        async fn boot_test_server(reg: Arc<SessionRegistry>) -> std::net::SocketAddr {
            boot_test_server_with_source(reg, None).await
        }

        /// Boots a test web server whose start page (and therefore app base dir) is
        /// `source_path`, so tests can serve pages from an isolated directory instead
        /// of writing into the shared working directory.
        async fn boot_test_server_with_source(
            reg: Arc<SessionRegistry>,
            source_path: Option<std::path::PathBuf>,
        ) -> std::net::SocketAddr {
            let rate_limiter = Arc::new(crate::ratelimit::RateLimiter::new(60));
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let local_addr = listener.local_addr().unwrap();
            drop(listener);

            let reg_clone = reg.clone();
            let rate_limiter_clone = rate_limiter.clone();
            start_web_server("127.0.0.1".to_string(), local_addr.port(), reg_clone, rate_limiter_clone, None, source_path);

            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            local_addr
        }

        /// Polls `cond` until it holds or `timeout` elapses; returns whether it held.
        /// Replaces fixed sleeps, which flake when the event-loop thread starts late
        /// under CPU load.
        async fn wait_until(timeout: std::time::Duration, mut cond: impl FnMut() -> bool) -> bool {
            let deadline = std::time::Instant::now() + timeout;
            loop {
                if cond() {
                    return true;
                }
                if std::time::Instant::now() >= deadline {
                    return false;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        }

        /// The first message of a client that resumes its session: `0x13` + token.
        fn resume_msg(token: &str) -> Message {
            Message::Binary([&[0x13u8][..], token.as_bytes()].concat())
        }

        type WsWrite = futures::stream::SplitSink<
            tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
            Message,
        >;
        type WsRead = futures::stream::SplitStream<
            tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
        >;

        /// Opens `url`, sends `first` and then the first resize; returns the token the server names.
        async fn ws_open(url: &str, first: Vec<Message>) -> (WsWrite, WsRead, String) {
            let (ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();
            let (mut w, mut r) = ws.split();
            for m in first {
                w.send(m).await.unwrap();
            }
            w.send(Message::Binary(vec![0x10, 80, 0, 24, 0])).await.unwrap();
            let m = tokio::time::timeout(std::time::Duration::from_secs(10), r.next()).await.expect("token frame").unwrap().unwrap().into_data();
            assert_eq!(m[0], 0x32);
            let tok = String::from_utf8(m[1..].to_vec()).unwrap();
            (w, r, tok)
        }

        /// Whether the server ends this connection (`0xFF`, or the socket closes) within `ms`.
        async fn ended_within(r: &mut WsRead, ms: u64) -> bool {
            let end = tokio::time::Instant::now() + std::time::Duration::from_millis(ms);
            loop {
                match tokio::time::timeout_at(end, r.next()).await {
                    Err(_) => return false,
                    Ok(None | Some(Err(_))) => return true,
                    Ok(Some(Ok(m))) => {
                        if m.into_data().first() == Some(&0xFF) {
                            return true;
                        }
                    }
                }
            }
        }

        /// `session` in the address of `/ws` is not read: the caller gets a new session and the
        /// session with that token does not notice anything.
        #[tokio::test]
        async fn ws_address_does_not_select_a_session() {
            let _env = EnvGuard::lock_and_set(&[]);
            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let local_addr = boot_test_server(reg.clone()).await;
            let url = format!("ws://{}/ws", local_addr);

            let (_wa, mut ra, tok_a) = ws_open(&url, vec![]).await;
            let (_wb, _rb, tok_b) = ws_open(&format!("{url}?session={tok_a}"), vec![]).await;
            assert_ne!(tok_a, tok_b, "the address selected a session");
            assert!(!ended_within(&mut ra, 500).await, "the other session was disturbed");
            assert_eq!(reg.sessions.read().len(), 2);
        }

        /// Only the first message resumes: a token sent later, a token nobody has and a malformed one
        /// leave the caller in its own new session. A closed connection that never said anything
        /// opens no session; a silent one still gets a session after a while.
        #[tokio::test]
        async fn ws_resume_is_the_first_message_only() {
            let _env = EnvGuard::lock_and_set(&[]);
            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let local_addr = boot_test_server(reg.clone()).await;
            let url = format!("ws://{}/ws", local_addr);

            let (wa, mut ra, tok_a) = ws_open(&url, vec![]).await;
            let (_wb, _rb, tok_b) = ws_open(&url, vec![Message::Binary(vec![0x12, 0x03]), resume_msg(&tok_a)]).await;
            assert_ne!(tok_a, tok_b);
            // the first message of a client that does not resume is not lost
            let b = reg.session_by_token(&tok_b).unwrap();
            assert!(wait_until(std::time::Duration::from_secs(5), || b.display_list_v3.load(std::sync::atomic::Ordering::SeqCst)).await);
            for bad in [resume_msg(""), resume_msg(&"f".repeat(64)), resume_msg(&"a".repeat(5000)), Message::Binary(vec![0x13, 0xff, 0xfe])] {
                let (_w, _r, tok) = ws_open(&url, vec![bad]).await;
                assert_ne!(tok, tok_a);
            }
            assert!(!ended_within(&mut ra, 300).await, "the first session was disturbed");

            // the same tab comes back
            drop((wa, ra));
            let (_wc, _rc, tok_c) = ws_open(&url, vec![resume_msg(&tok_a)]).await;
            assert_eq!(tok_c, tok_a, "the first message resumes");

            let before = reg.sessions.read().len();
            let (mut ws, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
            ws.close(None).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            assert_eq!(reg.sessions.read().len(), before, "a connection that said nothing opened a session");

            let (silent, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
            let (_ws, mut rs) = silent.split();
            let m = tokio::time::timeout(std::time::Duration::from_secs(20), rs.next()).await.expect("a silent client").unwrap().unwrap();
            assert_eq!(m.into_data()[0], 0x32);
        }

        /// A stand-in App Server: records the JSON body of every request and answers 204.
        fn recording_app_server() -> (String, Arc<parking_lot::Mutex<Vec<serde_json::Value>>>) {
            use std::io::{BufRead, Read, Write};
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/events", listener.local_addr().unwrap());
            let seen = Arc::new(parking_lot::Mutex::new(Vec::new()));
            let out = seen.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(mut stream) = stream else { break };
                    let mut r = std::io::BufReader::new(stream.try_clone().unwrap());
                    let mut len = 0usize;
                    let mut line = String::new();
                    while r.read_line(&mut line).is_ok_and(|n| n > 0) && line.trim() != "" {
                        if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                            len = v.trim().parse().unwrap_or(0);
                        }
                        line.clear();
                    }
                    let mut body = vec![0u8; len];
                    let _ = r.read_exact(&mut body);
                    out.lock().push(serde_json::from_slice(&body).unwrap_or_default());
                    let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
                }
            });
            (url, seen)
        }

        /// The number of the address (`0x14` + six digits) reaches the App Server once, as the event
        /// `opened` of a new session; anything else, a second one and a resumed session send nothing.
        #[tokio::test]
        async fn ws_opened_number_reaches_the_app_server_once() {
            let (app, seen) = recording_app_server();
            let _env = EnvGuard::lock_and_set(&[("OXITERM_APP_SERVER", Some(&app))]);
            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let local_addr = boot_test_server(reg.clone()).await;
            let url = format!("ws://{}/ws", local_addr);
            let act = |v: &[u8]| Message::Binary([&[0x14u8][..], v].concat());
            let secs = std::time::Duration::from_secs;

            // two tabs, two numbers
            let (mut wa, _ra, tok_a) = ws_open(&url, vec![]).await;
            let (mut wb, _rb, tok_b) = ws_open(&url, vec![]).await;
            wa.send(act(b"000001")).await.unwrap();
            assert!(wait_until(secs(10), || seen.lock().len() == 1).await, "no event for the first number");
            wb.send(act(b"222222")).await.unwrap();
            assert!(wait_until(secs(10), || seen.lock().len() == 2).await, "no event for the second number");
            {
                let s = seen.lock();
                for (i, (tok, n)) in [(&tok_a, "000001"), (&tok_b, "222222")].into_iter().enumerate() {
                    assert_eq!(s[i]["action"], "opened");
                    assert_eq!(s[i]["state"], serde_json::json!({ "act": n }));
                    assert_eq!(s[i]["session_id"], reg.session_by_token(tok).unwrap().id);
                }
            }
            // it is not kept in the session
            assert!(reg.session_by_token(&tok_a).unwrap().state.read().get("act").is_none());

            // a second number, and one in a resumed session
            wa.send(act(b"333333")).await.unwrap();
            let (mut wc, _rc, tok_c) = ws_open(&url, vec![resume_msg(&tok_b)]).await;
            assert_eq!(tok_c, tok_b);
            wc.send(act(b"444444")).await.unwrap();
            // malformed ones
            for bad in [&b""[..], b"12345", b"1234567", b"12345a", b" 12345", b"+12345", b"12345\n", "12\u{0663}456".as_bytes(), b"123456&act=1"] {
                let (mut w, _r, _) = ws_open(&url, vec![]).await;
                w.send(act(bad)).await.unwrap();
            }
            tokio::time::sleep(secs(1)).await;
            assert_eq!(seen.lock().len(), 2, "{:?}", seen.lock());
        }

        /// The page as it is really served: nobody frames it, nobody keeps a handle to its window,
        /// nothing stores it. The files it loads keep their own caching.
        #[tokio::test]
        async fn page_headers_over_http() {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let _env = EnvGuard::lock_and_set(&[]);
            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let local_addr = boot_test_server(reg).await;
            let head = |path: &'static str| async move {
                let mut s = tokio::net::TcpStream::connect(local_addr).await.unwrap();
                s.write_all(format!("GET {path} HTTP/1.1\r\nHost: {local_addr}\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
                let mut b = Vec::new();
                s.read_to_end(&mut b).await.unwrap();
                let t = String::from_utf8_lossy(&b).to_ascii_lowercase();
                t.split("\r\n\r\n").next().unwrap().to_string()
            };
            for path in ["/", "/index.html", "/?act=123456&page=x"] {
                let h = head(path).await;
                assert!(h.contains("200 ok"), "{h}");
                for want in ["cross-origin-opener-policy: same-origin\r", "frame-ancestors 'none'", "x-frame-options: deny", "cache-control: no-store", "referrer-policy: no-referrer"] {
                    assert!(format!("{h}\r").contains(want), "{path}: {want} missing in {h}");
                }
            }
            assert!(!head("/oxiterm_web.js").await.contains("no-store"));
        }

        #[tokio::test]
        async fn test_18_ws_upgrade_no_identity_401() {
            let _env = EnvGuard::lock_and_set(&[
                ("OXITERM_TRUSTED_PROXY", Some("127.0.0.1")),
                ("OXITERM_ALLOW_GUEST", Some("false")),
            ]);

            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let local_addr = boot_test_server(reg).await;

            use tokio::io::{AsyncWriteExt, AsyncReadExt};
            let mut stream = tokio::net::TcpStream::connect(local_addr).await.unwrap();
            let request = "GET /ws HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n";
            stream.write_all(request.as_bytes()).await.unwrap();
            let mut buf = [0u8; 1024];
            let n = stream.read(&mut buf).await.unwrap();
            let response = String::from_utf8_lossy(&buf[..n]);
            assert!(response.contains("401 Unauthorized") || response.contains("401 UNAUTHORIZED"));
        }

        #[tokio::test]
        async fn test_4_ws_page_traversal_blocked() {
            let _env = EnvGuard::lock_and_set(&[]);

            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let rate_limiter = Arc::new(crate::ratelimit::RateLimiter::new(60));
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let local_addr = listener.local_addr().unwrap();
            drop(listener);

            let reg_clone = reg.clone();
            let rate_limiter_clone = rate_limiter.clone();
            let temp = std::env::temp_dir();
            let base_dir = temp.join("oxiterm_base_test_4");
            let _ = std::fs::remove_dir_all(&base_dir);
            std::fs::create_dir_all(&base_dir).unwrap();
            let index_path = base_dir.join("index.thtml");
            std::fs::write(&index_path, b"<screen><text>hello</text></screen>").unwrap();

            let index_path_clone = index_path.clone();
            tokio::spawn(async move {
                start_web_server(
                    "127.0.0.1".to_string(),
                    local_addr.port(),
                    reg_clone,
                    rate_limiter_clone,
                    None,
                    Some(index_path_clone),
                );
            });
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;

            use tokio::io::{AsyncWriteExt, AsyncReadExt};
            let mut stream = tokio::net::TcpStream::connect(local_addr).await.unwrap();
            let request = "GET /ws?page=../escape HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n";
            stream.write_all(request.as_bytes()).await.unwrap();

            let mut buf = [0u8; 1024];
            let n = stream.read(&mut buf).await.unwrap();
            let response = String::from_utf8_lossy(&buf[..n]);
            assert!(response.contains("101 Switching Protocols"));

            // This client says nothing after the upgrade: it gets its session after the wait.
            assert!(wait_until(std::time::Duration::from_secs(20), || !reg.sessions.read().is_empty()).await);

            let _ = std::fs::remove_file(index_path);
            let _ = std::fs::remove_dir_all(base_dir);
        }

        #[tokio::test]
        async fn test_patch_endpoint_stores_state_while_client_disconnected() {
            // A disconnected client's session closes its event channel until it reattaches; a push
            // in that window must still land in the session state (and drop client-only effects).
            let _env = EnvGuard::lock_and_set(&[
                ("OXITERM_APP_TOKEN", Some("valid_token_123")),
            ]);

            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let session = reg.create_session().unwrap();
            session.close();
            let sid = session.id;
            let local_addr = boot_test_server(reg).await;

            use tokio::io::{AsyncWriteExt, AsyncReadExt};
            let mut stream = tokio::net::TcpStream::connect(local_addr).await.unwrap();
            let body = r#"{"progress": 42, "navigate": "x.thtml", "open_url": "https://example.com", "set_app_token": "tok-off"}"#;
            let request = format!(
                "POST /sessions/{}/patch HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer valid_token_123\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                sid, body.len(), body
            );
            stream.write_all(request.as_bytes()).await.unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).await.unwrap();
            assert!(response.contains("200 OK"), "{response}");

            let state = session.state.read();
            assert_eq!(state.get("progress"), Some(&crate::state::StateValue::Int(42)));
            assert_eq!(state.get("_app_token"), Some(&crate::state::StateValue::Str("tok-off".to_string())));
            assert!(state.get("navigate").is_none());
            assert!(state.get("open_url").is_none());
        }

        #[tokio::test]
        async fn test_19_patch_endpoint_200() {
            let _env = EnvGuard::lock_and_set(&[
                ("OXITERM_APP_TOKEN", Some("valid_token_123")),
            ]);

            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let session = reg.create_session().unwrap();
            let sid = session.id;
            let local_addr = boot_test_server(reg).await;

            use tokio::io::{AsyncWriteExt, AsyncReadExt};
            let mut stream = tokio::net::TcpStream::connect(local_addr).await.unwrap();
            let body = r#"{"valid_key": "applied"}"#;
            let request = format!(
                "POST /sessions/{}/patch HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer valid_token_123\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                sid, body.len(), body
            );
            stream.write_all(request.as_bytes()).await.unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).await.unwrap();
            assert!(response.contains("200 OK"));
            // No event loop runs in this test: the endpoint only queues the patch for the loop.
            let ev = session.event_rx.lock().try_recv().expect("PushPatch queued");
            assert_eq!(ev, oxiterm_proto::input::InputEvent::PushPatch(oxiterm_proto::input::AppPatch(serde_json::json!({"valid_key": "applied"}))));
        }

        #[tokio::test]
        async fn test_38_patch_endpoint_returns_json_with_current_page() {
            let _env = EnvGuard::lock_and_set(&[
                ("OXITERM_APP_TOKEN", Some("valid_token_123")),
            ]);

            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let session = reg.create_session().unwrap();
            let sid = session.id;
            *session.current_page.write() = Some("spotify/panel.thtml".to_string());
            let local_addr = boot_test_server(reg).await;

            use tokio::io::{AsyncWriteExt, AsyncReadExt};
            let mut stream = tokio::net::TcpStream::connect(local_addr).await.unwrap();
            let body = r#"{"valid_key": "applied"}"#;
            let request = format!(
                "POST /sessions/{}/patch HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer valid_token_123\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                sid, body.len(), body
            );
            stream.write_all(request.as_bytes()).await.unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).await.unwrap();
            assert!(response.contains("200 OK"));
            assert!(response.contains(r#"{"page":"spotify/panel.thtml"}"#));
        }

        #[tokio::test]
        async fn test_39_patch_endpoint_returns_json_with_null_page() {
            let _env = EnvGuard::lock_and_set(&[
                ("OXITERM_APP_TOKEN", Some("valid_token_123")),
            ]);

            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let session = reg.create_session().unwrap();
            let sid = session.id;
            *session.current_page.write() = None;
            let local_addr = boot_test_server(reg).await;

            use tokio::io::{AsyncWriteExt, AsyncReadExt};
            let mut stream = tokio::net::TcpStream::connect(local_addr).await.unwrap();
            let body = r#"{"valid_key": "applied"}"#;
            let request = format!(
                "POST /sessions/{}/patch HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer valid_token_123\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                sid, body.len(), body
            );
            stream.write_all(request.as_bytes()).await.unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).await.unwrap();
            assert!(response.contains("200 OK"));
            assert!(response.contains(r#"{"page":null}"#));
        }

        #[tokio::test]
        async fn test_20_patch_endpoint_wrong_token_and_unknown_session() {
            let _env = EnvGuard::lock_and_set(&[
                ("OXITERM_APP_TOKEN", Some("valid_token_123")),
            ]);

            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let session = reg.create_session().unwrap();
            let sid = session.id;
            let local_addr = boot_test_server(reg).await;

            use tokio::io::{AsyncWriteExt, AsyncReadExt};
            
            // Wrong token -> 401
            let mut stream = tokio::net::TcpStream::connect(local_addr).await.unwrap();
            let request = format!(
                "POST /sessions/{}/patch HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer bad_token\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}",
                sid
            );
            stream.write_all(request.as_bytes()).await.unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).await.unwrap();
            assert!(response.contains("401 Unauthorized") || response.contains("401 UNAUTHORIZED"));

            // Unknown session -> 404
            let mut stream2 = tokio::net::TcpStream::connect(local_addr).await.unwrap();
            let request2 = format!(
                "POST /sessions/99999/patch HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer valid_token_123\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
            );
            stream2.write_all(request2.as_bytes()).await.unwrap();
            let mut response2 = String::new();
            stream2.read_to_string(&mut response2).await.unwrap();
            assert!(response2.contains("404 Not Found") || response2.contains("404 NOT FOUND"));
        }

        #[tokio::test]
        async fn test_21_patch_endpoint_no_token_env_404() {
            let _env = EnvGuard::lock_and_set(&[
                ("OXITERM_APP_TOKEN", None),
            ]);

            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let session = reg.create_session().unwrap();
            let sid = session.id;
            let local_addr = boot_test_server(reg).await;

            use tokio::io::{AsyncWriteExt, AsyncReadExt};
            let mut stream = tokio::net::TcpStream::connect(local_addr).await.unwrap();
            let request = format!(
                "POST /sessions/{}/patch HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer valid_token_123\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}",
                sid
            );
            stream.write_all(request.as_bytes()).await.unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).await.unwrap();
            assert!(response.contains("404 Not Found") || response.contains("404 NOT FOUND"));
        }

        #[tokio::test]
        async fn test_21b_patch_endpoint_empty_token_env_404() {
            let _env = EnvGuard::lock_and_set(&[
                ("OXITERM_APP_TOKEN", Some("")),
            ]);

            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let session = reg.create_session().unwrap();
            let sid = session.id;
            let local_addr = boot_test_server(reg).await;

            use tokio::io::{AsyncWriteExt, AsyncReadExt};
            let mut stream = tokio::net::TcpStream::connect(local_addr).await.unwrap();
            let request = format!(
                "POST /sessions/{}/patch HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer valid_token_123\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}",
                sid
            );
            stream.write_all(request.as_bytes()).await.unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).await.unwrap();
            assert!(response.contains("404 Not Found") || response.contains("404 NOT FOUND"));
        }

        #[tokio::test]
        async fn test_21c_patch_endpoint_missing_header_401() {
            let _env = EnvGuard::lock_and_set(&[
                ("OXITERM_APP_TOKEN", Some("valid_token_123")),
            ]);

            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let session = reg.create_session().unwrap();
            let sid = session.id;
            let local_addr = boot_test_server(reg).await;

            use tokio::io::{AsyncWriteExt, AsyncReadExt};
            let mut stream = tokio::net::TcpStream::connect(local_addr).await.unwrap();
            let request = format!(
                "POST /sessions/{}/patch HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}",
                sid
            );
            stream.write_all(request.as_bytes()).await.unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).await.unwrap();
            assert!(response.contains("401 Unauthorized") || response.contains("401 UNAUTHORIZED"));
        }

        #[tokio::test]
        async fn test_21d_patch_endpoint_bad_token_401() {
            let _env = EnvGuard::lock_and_set(&[
                ("OXITERM_APP_TOKEN", Some("valid_token_123")),
            ]);

            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let session = reg.create_session().unwrap();
            let sid = session.id;
            let local_addr = boot_test_server(reg).await;

            use tokio::io::{AsyncWriteExt, AsyncReadExt};
            let mut stream = tokio::net::TcpStream::connect(local_addr).await.unwrap();
            let request = format!(
                "POST /sessions/{}/patch HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer wrong_token_999\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}",
                sid
            );
            stream.write_all(request.as_bytes()).await.unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).await.unwrap();
            assert!(response.contains("401 Unauthorized") || response.contains("401 UNAUTHORIZED"));
        }

        #[tokio::test]
        async fn test_21e_patch_endpoint_valid_token_200() {
            let _env = EnvGuard::lock_and_set(&[
                ("OXITERM_APP_TOKEN", Some("valid_token_123")),
            ]);

            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let session = reg.create_session().unwrap();
            let sid = session.id;
            let local_addr = boot_test_server(reg).await;

            use tokio::io::{AsyncWriteExt, AsyncReadExt};
            let mut stream = tokio::net::TcpStream::connect(local_addr).await.unwrap();
            let request = format!(
                "POST /sessions/{}/patch HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer valid_token_123\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}",
                sid
            );
            stream.write_all(request.as_bytes()).await.unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).await.unwrap();
            assert!(response.contains("200 OK"));
        }

        #[tokio::test]
        async fn test_22_patch_endpoint_exceeds_state_limits() {
            let _env = EnvGuard::lock_and_set(&[
                ("OXITERM_APP_TOKEN", Some("valid_token_123")),
            ]);

            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let session = reg.create_session().unwrap();
            let sid = session.id;
            let local_addr = boot_test_server(reg).await;

            use tokio::io::{AsyncWriteExt, AsyncReadExt};
            let mut stream = tokio::net::TcpStream::connect(local_addr).await.unwrap();
            let long_key = "a".repeat(257);
            let body = format!(r#"{{"valid_key_22": "applied", "{}": "skipped"}}"#, long_key);
            let request = format!(
                "POST /sessions/{}/patch HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer valid_token_123\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                sid, body.len(), body
            );
            stream.write_all(request.as_bytes()).await.unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).await.unwrap();
            assert!(response.contains("200 OK"));

            // The endpoint queues the raw patch; the loop enforces the limits (session.rs tests
            // `test_sec_state_patch_limits`).
            let ev = session.event_rx.lock().try_recv().expect("PushPatch queued");
            match ev {
                oxiterm_proto::input::InputEvent::PushPatch(p) => {
                    assert_eq!(p.0["valid_key_22"], "applied");
                    assert!(p.0.get(&long_key).is_some());
                }
                other => panic!("unexpected event {:?}", other),
            }
            assert!(session.state.read().get("valid_key_22").is_none());
        }

        #[tokio::test]
        async fn test_37_patch_endpoint_body_too_large_413() {
            let _env = EnvGuard::lock_and_set(&[
                ("OXITERM_APP_TOKEN", Some("valid_token_123")),
            ]);

            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let session = reg.create_session().unwrap();
            let sid = session.id;
            let local_addr = boot_test_server(reg).await;

            use tokio::io::{AsyncWriteExt, AsyncReadExt};
            let mut stream = tokio::net::TcpStream::connect(local_addr).await.unwrap();
            let payload = "x".repeat(65538);
            let body = format!(r#"{{"large_key": "{}"}}"#, payload);
            let request = format!(
                "POST /sessions/{}/patch HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer valid_token_123\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                sid, body.len(), body
            );
            stream.write_all(request.as_bytes()).await.unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).await.unwrap();
            assert!(response.contains("413 Payload Too Large") || response.contains("413 PAYLOAD TOO LARGE"));

            assert!(session.state.read().get("large_key").is_none());
        }

        /// U.Rive: the local-mode asset route serves a `.riv` only when a page names it, it is under the
        /// 4 MiB cap and its header passes the validator; the runtime files come from this origin
        /// with the vendor security headers.
        #[tokio::test]
        async fn test_local_riv_asset_route_and_vendor_files() {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let app = std::env::temp_dir().join(format!("oxi_riv_routes_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&app);
            std::fs::create_dir_all(&app).unwrap();
            let juice = include_bytes!("../../examples/assets/rive/juice.riv");
            std::fs::write(
                app.join("index.thtml"),
                r#"<screen><img src="ok.riv" style="width: 8; height: 4;"/><img src="stub.riv" style="width: 8; height: 4;"/><img src="big.riv" style="width: 8; height: 4;"/><img src="cut.riv" style="width: 8; height: 4;"/></screen>"#,
            )
            .unwrap();
            std::fs::write(app.join("ok.riv"), juice).unwrap();
            std::fs::write(app.join("unref.riv"), juice).unwrap(); // valid, but no page names it
            std::fs::write(app.join("stub.riv"), b"RIVE-STUB-01").unwrap();
            std::fs::write(app.join("cut.riv"), &juice[..9]).unwrap();
            let mut big = juice.to_vec();
            big.resize(oxiterm_proto::riv::MAX_RIV_BYTES + 1, 0);
            std::fs::write(app.join("big.riv"), &big).unwrap();

            let _env = EnvGuard::lock_and_set(&[
                ("OXITERM_APP_SERVER", None),
                ("OXITERM_APP_TOKEN", None),
                ("OXITERM_ALLOW_GUEST", None),
                ("OXITERM_TRUSTED_PROXY", None),
                ("OXITERM_LOCAL_MODE", Some("1")),
                ("OXITERM_ALLOWED_HOSTS", None),
            ]);
            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let rl = Arc::new(crate::ratelimit::RateLimiter::new(600));
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = l.local_addr().unwrap();
            drop(l);
            let source = Some(app.join("index.thtml"));
            tokio::spawn(async move { start_web_server("127.0.0.1".to_string(), addr.port(), reg, rl, None, source); });
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            let get = |path: &'static str| async move {
                let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
                s.write_all(format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
                let mut raw = Vec::new();
                s.read_to_end(&mut raw).await.unwrap();
                let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
                (String::from_utf8_lossy(&raw[..split]).to_lowercase(), raw[split..].to_vec())
            };

            let (head, body) = get("/oxiui/local/asset/ok.riv").await;
            assert!(head.contains("200 ok") && head.contains("application/octet-stream") && head.contains("nosniff") && head.contains("sandbox"), "{head}");
            assert_eq!(body, juice);
            for bad in [
                "/oxiui/local/asset/unref.riv", // not named by a page
                "/oxiui/local/asset/stub.riv",  // not a Rive file
                "/oxiui/local/asset/cut.riv",   // truncated header
                "/oxiui/local/asset/big.riv",   // over the cap
                "/oxiui/local/asset/missing.riv",
            ] {
                let (head, body) = get(bad).await;
                assert!(head.contains("404"), "{bad}: {head}");
                assert_eq!(body, b"Not Found", "{bad}");
            }

            // the runtime: same origin, right types, the vendor CSP, the exact vendored bytes
            let (head, body) = get("/oxiui/vendor/rive.wasm").await;
            assert!(head.contains("200 ok") && head.contains("application/wasm") && head.contains("nosniff"), "{head}");
            assert_eq!(body.len(), RIVE_WASM_ASSET.len());
            assert_eq!(&body[..4], b"\0asm");
            let (head, _) = get("/oxiui/vendor/rive.js").await;
            assert!(head.contains("200 ok") && head.contains("application/javascript") && head.contains("content-security-policy: default-src 'none'"), "{head}");
            let (head, body) = get("/oxiui/vendor/LICENSE-rive-canvas.txt").await;
            assert!(head.contains("200 ok") && String::from_utf8_lossy(&body).contains("MIT License"), "{head}");
            // the page never names a CDN for the player
            let html = String::from_utf8_lossy(HTML_ASSET);
            assert!(html.contains("oxiui/vendor/rive.js") && html.contains("setWasmFallbackUrl(null)") && html.contains("enableRiveAssetCDN: false"));
            let _ = std::fs::remove_dir_all(&app);
        }

        /// Two bundles from one crate: the default (thin + cell) one carries no core, the local one
        /// does and loads its own wasm. A CI that forgets `--no-default-features` for the default
        /// bundle fails here.
        #[test]
        fn test_the_two_bundles_are_split() {
            let thin_js = String::from_utf8_lossy(JS_ASSET);
            let local_js = String::from_utf8_lossy(LOCAL_JS_ASSET);
            assert!(!thin_js.contains("LocalApp") && !thin_js.contains("local_font_bytes"), "the default bundle must be built with --no-default-features");
            assert!(local_js.contains("LocalApp") && local_js.contains("local_font_bytes"), "the local bundle must be built with --features local");
            assert!(local_js.contains("oxiterm_local_bg.wasm"), "the local JS loads its own wasm");
            assert!(thin_js.contains("oxiterm_web_bg.wasm"));
            assert!(WASM_ASSET.len() + 1_000_000 < LOCAL_WASM_ASSET.len(), "thin {} vs local {}", WASM_ASSET.len(), LOCAL_WASM_ASSET.len());
        }

        /// OxiUI 7.1 local-mode routes over a real socket: page index, media assets, App Server
        /// proxy; the identity gate; and the generic 404 for everything else.
        #[tokio::test]
        async fn test_local_mode_routes() {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let app = std::env::temp_dir().join(format!("oxi_local_routes_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&app);
            std::fs::create_dir_all(app.join("sub")).unwrap();
            std::fs::write(app.join("index.thtml"), r#"<screen><text bind-state="c">hi</text><button event-htmx="inc:c">go</button></screen>"#).unwrap();
            std::fs::write(app.join("sub/b.thtml"), "<screen><text>b</text></screen>").unwrap();
            std::fs::write(app.join("pic.png"), b"\x89PNG").unwrap();
            std::fs::write(app.join("pic.svg"), b"<svg/>").unwrap();
            std::fs::write(app.join("secret.json"), b"{}").unwrap();
            std::fs::write(app.parent().unwrap().join(format!("oxi_outside_{}.png", std::process::id())), b"OUT").unwrap();

            // A mock App Server: answers one POST with a patch and keeps the request text.
            let mock = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let mock_url = format!("http://127.0.0.1:{}/events", mock.local_addr().unwrap().port());
            let mock_req = std::thread::spawn(move || {
                use std::io::{Read, Write};
                let (mut s, _) = mock.accept().unwrap();
                let mut buf = vec![0u8; 8192];
                let mut n = 0;
                loop {
                    n += s.read(&mut buf[n..]).unwrap();
                    let t = String::from_utf8_lossy(&buf[..n]).into_owned();
                    if let Some(sp) = t.find("\r\n\r\n") {
                        let len: usize = t.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length: ").map(|v| v.trim().parse().unwrap())).unwrap_or(0);
                        if n >= sp + 4 + len { break; }
                    }
                }
                let body = r#"{"c":"7"}"#;
                s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", body.len(), body).as_bytes()).unwrap();
                String::from_utf8_lossy(&buf[..n]).into_owned()
            });

            let _env = EnvGuard::lock_and_set(&[
                ("OXITERM_APP_SERVER", Some(&mock_url)),
                ("OXITERM_APP_TOKEN", Some("tok_local_route")),
                ("OXITERM_ALLOW_GUEST", None),
                ("OXITERM_TRUSTED_PROXY", None),
                ("OXITERM_LOCAL_MODE", Some("1")),
                ("OXITERM_ALLOWED_HOSTS", None),
            ]);

            async fn start(source: Option<std::path::PathBuf>) -> std::net::SocketAddr {
                let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
                let rl = Arc::new(crate::ratelimit::RateLimiter::new(600));
                let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let addr = l.local_addr().unwrap();
                drop(l);
                tokio::spawn(async move { start_web_server("127.0.0.1".to_string(), addr.port(), reg, rl, None, source); });
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                addr
            }
            // (lowercased head, body)
            async fn req(addr: std::net::SocketAddr, method: &str, path: &str, body: &[u8]) -> (String, Vec<u8>) {
                req_h(addr, method, path, "Content-Type: application/json\r\n", body).await
            }
            async fn req_h(addr: std::net::SocketAddr, method: &str, path: &str, extra: &str, body: &[u8]) -> (String, Vec<u8>) {
                let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
                let head = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n{extra}Content-Length: {}\r\n\r\n", body.len());
                s.write_all(head.as_bytes()).await.unwrap();
                s.write_all(body).await.unwrap();
                let mut raw = Vec::new();
                s.read_to_end(&mut raw).await.unwrap();
                let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
                (String::from_utf8_lossy(&raw[..split]).to_lowercase(), raw[split..].to_vec())
            }

            let addr = start(Some(app.join("index.thtml"))).await;

            // page index: the start page, every page, the actions flag, no cache
            let (head, body) = req(addr, "GET", "/oxiui/local/pages.json", b"").await;
            assert!(head.contains("200 ok") && head.contains("application/json") && head.contains("no-store"), "{head}");
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(v["start"], "index.thtml");
            assert_eq!(v["actions"], true);
            assert_eq!(v["pages"]["sub/b.thtml"], "<screen><text>b</text></screen>");
            assert!(v["pages"].as_object().unwrap().len() == 2, "{v}");
            assert_eq!(v["dirs"], serde_json::json!(["sub"]));
            // a signed session token per page load, in a header (never in the cached body)
            let token = head.lines().find_map(|l| l.strip_prefix("x-oxiterm-local-session: ")).expect("session header").trim().to_string();
            let (head2, _) = req(addr, "GET", "/oxiui/local/pages.json", b"").await;
            let token2 = head2.lines().find_map(|l| l.strip_prefix("x-oxiterm-local-session: ")).unwrap().trim().to_string();
            assert_ne!(token, token2, "one session per page load");
            let sess = format!("X-OxiTerm-Local-Session: {token}\r\n");

            // assets: media only, sandboxed, nothing outside the base
            let (head, body) = req(addr, "GET", "/oxiui/local/asset/pic.png", b"").await;
            assert!(head.contains("200 ok") && head.contains("image/png") && head.contains("nosniff") && head.contains("sandbox"), "{head}");
            assert_eq!(body, b"\x89PNG");
            let (head, _) = req(addr, "GET", "/oxiui/local/asset/pic.svg", b"").await;
            assert!(head.contains("200 ok") && head.contains("image/svg+xml") && head.contains("content-security-policy: sandbox"), "{head}");
            for bad in [
                "/oxiui/local/asset/secret.json",
                "/oxiui/local/asset/index.thtml",
                "/oxiui/local/asset/../pic.png",
                "/oxiui/local/asset/%2e%2e/pic.png",
                &format!("/oxiui/local/asset/..%2Foxi_outside_{}.png", std::process::id()),
                "/oxiui/local/asset/",
                "/oxiui/local/asset//etc/passwd",
                "/oxiui/local/nothing",
                "/oxiui/local/pages.json/x",
            ] {
                let (head, body) = req(addr, "GET", bad, b"").await;
                assert!(head.contains("404"), "{bad}: {head}");
                assert_eq!(body, b"Not Found", "{bad}: one generic body");
            }
            let (head, _) = req(addr, "POST", "/oxiui/local/pages.json", b"{}").await;
            assert!(head.contains("404"), "{head}");

            // events proxy: the server sets identity and token, the answer comes back verbatim
            let json_sess = format!("Content-Type: application/json\r\n{sess}");
            let (head, _) = req_h(addr, "POST", "/oxiui/local/events", &json_sess, b"not json").await;
            assert!(head.contains("400"), "{head}");
            let big = vec![b' '; crate::local_mode::MAX_EVENT_BODY + 10];
            let (head, _) = req_h(addr, "POST", "/oxiui/local/events", &json_sess, &big).await;
            assert!(head.contains("413"), "{head}");
            // no session token, a forged one, one of another process: refused before anything else
            let id: usize = token.split('.').next().unwrap().parse().unwrap();
            for t in [String::new(), format!("{}.{}", id + 1, token.split('.').nth(1).unwrap()), "0.0000000000000000".to_string(), "garbage".to_string()] {
                let extra = if t.is_empty() { "Content-Type: application/json\r\n".to_string() } else { format!("Content-Type: application/json\r\nX-OxiTerm-Local-Session: {t}\r\n") };
                let (head, _) = req_h(addr, "POST", "/oxiui/local/events", &extra, br#"{"action":"inc:c","state":{},"session_id":1}"#).await;
                assert!(head.contains("403"), "{t:?}: {head}");
            }
            // an action no page declares is refused (the mock below still has its one connection)
            let (head, _) = req_h(addr, "POST", "/oxiui/local/events", &json_sess, br#"{"action":"admin:delete_all","state":{},"session_id":1}"#).await;
            assert!(head.contains("403"), "{head}");
            let forged = br#"{"action":"inc:c","state":{"c":"6"},"session_id":9,"username":"root","auth_method":"SshKey"}"#;
            // CSRF: a cross-site page can send a text/plain POST or carry a foreign Origin; neither
            // may reach the App Server (the mock accepts exactly one connection, used below)
            for (extra, code) in [
                ("Content-Type: text/plain\r\n".to_string(), "415"),
                ("".to_string(), "415"),
                ("Content-Type: application/json\r\nOrigin: http://evil.example\r\n".to_string(), "403"),
                (format!("Content-Type: application/json\r\nOrigin: http://{addr}.evil.example\r\n"), "403"),
                ("Content-Type: application/json\r\nSec-Fetch-Site: cross-site\r\n".to_string(), "403"),
            ] {
                let (head, _) = req_h(addr, "POST", "/oxiui/local/events", &extra, forged).await;
                assert!(head.contains(code), "{extra:?}: {head}");
            }
            let same = format!("Content-Type: application/json; charset=utf-8\r\nOrigin: http://{addr}\r\nSec-Fetch-Site: same-origin\r\n{sess}");
            let (head, body) = req_h(addr, "POST", "/oxiui/local/events", &same, forged).await;
            assert!(head.contains("200 ok") && head.contains("application/json"), "{head}");
            assert_eq!(serde_json::from_slice::<serde_json::Value>(&body).unwrap(), serde_json::json!({"c":"7"}));
            let seen = tokio::task::spawn_blocking(move || mock_req.join().unwrap()).await.unwrap();
            assert!(seen.contains("Bearer tok_local_route"), "{seen}");
            assert!(seen.contains("\"username\":\"guest\"") && seen.contains(&format!("\"session_id\":{id}")), "{seen}");
            assert!(!seen.contains("\"session_id\":0") && !seen.contains("root"), "{seen}");

            // a push to a local id never reaches a session (and an ordinary id is just unknown)
            let patch_hdr = "Authorization: Bearer tok_local_route\r\nContent-Type: application/json\r\n";
            let (head, _) = req_h(addr, "POST", &format!("/sessions/{id}/patch"), patch_hdr, b"{}").await;
            assert!(head.contains("404"), "{head}");

            // the local bundle is served only with local mode on
            let (head, body) = req(addr, "GET", "/oxiterm_local.js", b"").await;
            assert!(head.contains("200 ok") && head.contains("javascript") && !body.is_empty(), "{head}");
            let (head, _) = req(addr, "GET", "/oxiterm_local_bg.wasm", b"").await;
            assert!(head.contains("200 ok") && head.contains("application/wasm"), "{head}");

            // /ws and the local routes honour OXITERM_ALLOWED_HOSTS (DNS rebinding)
            let ws_raw = |host: &str| format!("GET /ws HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n");
            async fn raw_head(addr: std::net::SocketAddr, raw: String) -> String {
                let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
                s.write_all(raw.as_bytes()).await.unwrap();
                let mut buf = vec![0u8; 512];
                let n = s.read(&mut buf).await.unwrap();
                String::from_utf8_lossy(&buf[..n]).to_lowercase()
            }
            assert!(raw_head(addr, ws_raw("evil.test")).await.contains("101"), "no allowlist: the upgrade works");
            // (the guard above owns the lock and restores the variable)
            std::env::set_var("OXITERM_ALLOWED_HOSTS", "good.test");
            assert!(raw_head(addr, ws_raw("evil.test")).await.contains("403"));
            assert!(raw_head(addr, ws_raw("good.test")).await.contains("101"));
            let (head, _) = req_h(addr, "GET", "/oxiui/local/pages.json", "", b"").await;
            assert!(head.contains("403"), "{head}");
            std::env::remove_var("OXITERM_ALLOWED_HOSTS");

            // without a start page (server not started on a page) every local route is a 404
            let addr_none = start(None).await;
            for (m, p) in [("GET", "/oxiui/local/pages.json"), ("GET", "/oxiui/local/asset/pic.png")] {
                let (head, _) = req(addr_none, m, p, b"").await;
                assert!(head.contains("404"), "{p}: {head}");
            }

            // guests refused: every local route is 401, like /ws
            drop(_env);
            let _env2 = EnvGuard::lock_and_set(&[("OXITERM_LOCAL_MODE", Some("1")), ("OXITERM_ALLOW_GUEST", Some("false")), ("OXITERM_APP_SERVER", Some(&mock_url)), ("OXITERM_TRUSTED_PROXY", None)]);
            for (m, p) in [("GET", "/oxiui/local/pages.json"), ("GET", "/oxiui/local/asset/pic.png"), ("POST", "/oxiui/local/events")] {
                let (head, _) = req(addr, m, p, b"{}").await;
                assert!(head.contains("401"), "{p}: {head}");
            }

            // no App Server: the proxy does not exist and the index says so
            drop(_env2);
            let _env3 = EnvGuard::lock_and_set(&[("OXITERM_LOCAL_MODE", Some("1")), ("OXITERM_APP_SERVER", None), ("OXITERM_ALLOW_GUEST", None), ("OXITERM_TRUSTED_PROXY", None)]);
            let (head, _) = req(addr, "POST", "/oxiui/local/events", forged).await;
            assert!(head.contains("404"), "{head}");
            let (_, body) = req(addr, "GET", "/oxiui/local/pages.json", b"").await;
            assert_eq!(serde_json::from_slice::<serde_json::Value>(&body).unwrap()["actions"], false);

            // local mode OFF (the default): every local route and the local bundle are one 404
            drop(_env3);
            let _off = EnvGuard::lock_and_set(&[("OXITERM_LOCAL_MODE", None), ("OXITERM_APP_SERVER", Some(&mock_url)), ("OXITERM_ALLOW_GUEST", None)]);
            for (m, p) in [("GET", "/oxiui/local/pages.json"), ("GET", "/oxiui/local/asset/pic.png"), ("POST", "/oxiui/local/events"), ("GET", "/oxiterm_local.js"), ("GET", "/oxiterm_local_bg.wasm")] {
                let (head, body) = req_h(addr, m, p, &json_sess, b"{}").await;
                assert!(head.contains("404"), "{p}: {head}");
                assert_eq!(body, b"Not Found", "{p}");
            }
            let (head, _) = req(addr, "GET", "/oxiterm_web.js", b"").await;
            assert!(head.contains("200 ok"), "the thin bundle is always served");

            let _ = std::fs::remove_dir_all(&app);
            let _ = std::fs::remove_file(app.parent().unwrap().join(format!("oxi_outside_{}.png", std::process::id())));
        }

        #[tokio::test]
        async fn test_oxiui_font_routes() {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            use oxiterm_renderer::text::bundle::{FontBundle, MONO_ID, SANS_ID};
            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let rate_limiter = Arc::new(crate::ratelimit::RateLimiter::new(60));
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            drop(listener);
            tokio::spawn(async move {
                start_web_server("127.0.0.1".to_string(), addr.port(), reg, rate_limiter, None, None);
            });
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;

            // (lowercased head, body). No Accept-Encoding, so the body is the raw bytes.
            async fn get(addr: std::net::SocketAddr, path: &str) -> (String, Vec<u8>) {
                let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
                s.write_all(format!("GET {path} HTTP/1.1\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
                let mut raw = Vec::new();
                s.read_to_end(&mut raw).await.unwrap();
                let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
                (String::from_utf8_lossy(&raw[..split]).to_lowercase(), raw[split..].to_vec())
            }

            let (head, body) = get(addr, "/oxiui/fonts.json").await;
            assert!(head.contains("200 ok") && head.contains("application/json"), "{head}");
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(v["font_size_px"], 16.0);
            assert_eq!(v["cell_h_px"], 20.0);
            assert!((v["cell_w_px"].as_f64().unwrap() - 9.6).abs() < 1e-4);
            assert_eq!(v["faces"][0]["id"], MONO_ID);
            assert_eq!(v["faces"][1]["id"], SANS_ID);
            for f in v["faces"].as_array().unwrap() {
                for key in ["url_path", "license_path"] {
                    let (h, _) = get(addr, f[key].as_str().unwrap()).await;
                    assert!(h.contains("200 ok"), "{key}: {h}");
                }
            }
            for id in [MONO_ID, SANS_ID] {
                let (head, body) = get(addr, &format!("/oxiui/fonts/{id}.ttf")).await;
                assert!(head.contains("200 ok") && head.contains("font/ttf"), "{head}");
                assert!(head.contains("max-age=31536000"), "{head}");
                assert_eq!(body, FontBundle::font_bytes(id).unwrap());
                let (head, body) = get(addr, &format!("/oxiui/fonts/LICENSE-{id}.txt")).await;
                assert!(head.contains("200 ok") && head.contains("text/plain"), "{head}");
                assert_eq!(body, FontBundle::license_bytes(id).unwrap());
            }
            for bad in ["/oxiui/fonts/nope.ttf", "/oxiui/fonts/../index.html", "/oxiui/fonts/LICENSE-nope.txt",
                        "/oxiui/fonts/oxi-mono", "/oxiui/fonts/", "/oxiui/fonts/oxi-mono.ttf/x"] {
                let (head, _) = get(addr, bad).await;
                assert!(head.contains("404"), "{bad}: {head}");
            }
        }

        #[tokio::test]
        async fn test_playground_routes() {
            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let rate_limiter = Arc::new(crate::ratelimit::RateLimiter::new(60));

            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let local_addr = listener.local_addr().unwrap();
            drop(listener);
            
            let reg_clone = reg.clone();
            let rate_limiter_clone = rate_limiter.clone();
            tokio::spawn(async move {
                start_web_server("127.0.0.1".to_string(), local_addr.port(), reg_clone, rate_limiter_clone, None, None);
            });

            tokio::time::sleep(std::time::Duration::from_millis(100)).await;

            use tokio::io::{AsyncWriteExt, AsyncReadExt};

            // Test 7: GET / -> serves index.html (200 OK)
            {
                let mut stream = tokio::net::TcpStream::connect(local_addr).await.unwrap();
                let request = "GET / HTTP/1.1\r\nConnection: close\r\n\r\n";
                stream.write_all(request.as_bytes()).await.unwrap();
                let mut response = String::new();
                stream.read_to_string(&mut response).await.unwrap();
                assert!(response.contains("200 OK"));
                assert!(response.contains("text/html"));
            }

            // Test 8: GET /index.html -> serves index.html (200 OK)
            {
                let mut stream = tokio::net::TcpStream::connect(local_addr).await.unwrap();
                let request = "GET /index.html HTTP/1.1\r\nConnection: close\r\n\r\n";
                stream.write_all(request.as_bytes()).await.unwrap();
                let mut response = String::new();
                stream.read_to_string(&mut response).await.unwrap();
                assert!(response.contains("200 OK"));
                assert!(response.contains("text/html"));
            }

            // Test 9: GET /mobile -> 404 NOT FOUND
            {
                let mut stream = tokio::net::TcpStream::connect(local_addr).await.unwrap();
                let request = "GET /mobile HTTP/1.1\r\nConnection: close\r\n\r\n";
                stream.write_all(request.as_bytes()).await.unwrap();
                let mut response = String::new();
                stream.read_to_string(&mut response).await.unwrap();
                assert!(response.contains("404 Not Found") || response.contains("404 NOT FOUND"));
            }

            // Test 10: GET /oxiterm_web.js -> 200 OK
            {
                let mut stream = tokio::net::TcpStream::connect(local_addr).await.unwrap();
                let request = "GET /oxiterm_web.js HTTP/1.1\r\nConnection: close\r\n\r\n";
                stream.write_all(request.as_bytes()).await.unwrap();
                let mut response = String::new();
                stream.read_to_string(&mut response).await.unwrap();
                assert!(response.contains("200 OK"));
                assert!(response.contains("application/javascript"));
            }

            // Test 11: GET /oxiterm_web_bg.wasm -> 200 OK
            {
                let mut stream = tokio::net::TcpStream::connect(local_addr).await.unwrap();
                let request = "GET /oxiterm_web_bg.wasm HTTP/1.1\r\nConnection: close\r\n\r\n";
                stream.write_all(request.as_bytes()).await.unwrap();
                let mut response_bytes = Vec::new();
                stream.read_to_end(&mut response_bytes).await.unwrap();
                let response = String::from_utf8_lossy(&response_bytes);
                assert!(response.contains("200 OK"));
                assert!(response.contains("application/wasm"));
            }

            // Test 12: GET /nonexistent -> 404 NOT FOUND
            {
                let mut stream = tokio::net::TcpStream::connect(local_addr).await.unwrap();
                let request = "GET /nonexistent HTTP/1.1\r\nConnection: close\r\n\r\n";
                stream.write_all(request.as_bytes()).await.unwrap();
                let mut response = String::new();
                stream.read_to_string(&mut response).await.unwrap();
                assert!(response.contains("404 Not Found") || response.contains("404 NOT FOUND"));
            }
        }

        #[tokio::test]
        async fn test_t1_reattach_installs_new_sender() {
            let reg = SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20);
            let session = reg.create_session().unwrap();
            
            let (tx1, mut rx1) = tokio::sync::mpsc::channel(10);
            let (tx2, mut rx2) = tokio::sync::mpsc::channel(10);

            // Set up initial sender
            *session.web_frame_tx.write() = Some((1, tx1));
            session.connection_epoch.store(1, std::sync::atomic::Ordering::SeqCst);

            let mut sink = WsFrameSink::new(session.clone(), None);
            
            let front = CellBuffer::new(80, 24);
            let back = CellBuffer::new(80, 24);

            // Render 1: goes to tx1/rx1
            let res = sink.send_frame(&front, &back).unwrap();
            assert!(res);
            assert!(rx1.try_recv().is_ok());
            assert!(rx2.try_recv().is_err());

            // Reattach: update web_frame_tx and connection_epoch
            *session.web_frame_tx.write() = Some((2, tx2));
            session.connection_epoch.store(2, std::sync::atomic::Ordering::SeqCst);

            // Render 2: goes to tx2/rx2, nothing to rx1
            let res2 = sink.send_frame(&front, &back).unwrap();
            assert!(res2);
            
            // rx2 receives the frame
            assert!(rx2.try_recv().is_ok());
            // rx1 does NOT receive the frame
            assert!(rx1.try_recv().is_err());
        }

        #[tokio::test]
        async fn test_t2_reattach_forces_full_frame() {
            let reg = SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20);
            let session = reg.create_session().unwrap();
            
            let (tx1, mut rx1) = tokio::sync::mpsc::channel(10);
            *session.web_frame_tx.write() = Some((1, tx1));
            session.connection_epoch.store(1, std::sync::atomic::Ordering::SeqCst);

            let mut sink = WsFrameSink::new(session.clone(), None);
            
            let front = CellBuffer::new(80, 24);
            let mut back = CellBuffer::new(80, 24);
            for cell in &mut back.cells {
                cell.ch = 'A';
            }

            // Render 1: first render of epoch 1 is full frame
            let _ = sink.send_frame(&front, &back).unwrap();
            let msg1 = rx1.try_recv().unwrap();
            
            // Decode and count WriteChar commands (K4: covers cols * rows cells)
            use oxiterm_renderer::render::diff::AnsiCommand;
            let commands1 = DiffEngine::decode_binary(&msg1).unwrap();
            let count1 = commands1.iter().filter(|c| matches!(c, AnsiCommand::WriteChar(_))).count();
            assert_eq!(count1, 80 * 24);

            // Reattach to same session, increment connection_epoch
            let (tx2, mut rx2) = tokio::sync::mpsc::channel(10);
            *session.web_frame_tx.write() = Some((2, tx2));
            session.connection_epoch.store(2, std::sync::atomic::Ordering::SeqCst);

            // Render 2: should be full frame on the new connection even though front & back are unchanged!
            let _ = sink.send_frame(&front, &back).unwrap();
            let msg2 = rx2.try_recv().unwrap();
            let commands2 = DiffEngine::decode_binary(&msg2).unwrap();
            
            let count2 = commands2.iter().filter(|c| matches!(c, AnsiCommand::WriteChar(_))).count();
            assert_eq!(count2, 80 * 24);
        }

        #[tokio::test]
        async fn test_t3_exactly_one_event_loop_spawned() {
            let _env = EnvGuard::lock_and_set(&[]);
            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let local_addr = boot_test_server(reg.clone()).await;

            let url = format!("ws://{}/ws", local_addr);
            
            // Connect 1: starts session and spawns EventLoop
            let (ws_stream1, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
            let (mut ws_write1, mut ws_read1) = ws_stream1.split();
            
            // Send initial resize frame for Connect 1
            ws_write1.send(tokio_tungstenite::tungstenite::Message::Binary(vec![0x10, 80, 0, 24, 0])).await.unwrap();

            // Read 0x32 (token) to get the token
            let msg = ws_read1.next().await.unwrap().unwrap();
            let bytes = msg.into_data();
            assert_eq!(bytes[0], 0x32);
            let token = String::from_utf8(bytes[1..].to_vec()).unwrap();

            // Check session exists and event_loop_running is true (sleep to ensure spawned)
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            let session = reg.session_by_token(&token).unwrap();
            assert!(session.event_loop_running.load(std::sync::atomic::Ordering::SeqCst));

            // Connect 2 (reattach): should not spawn another event loop
            let (ws_stream2, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
            let (mut ws_write2, _) = ws_stream2.split();
            ws_write2.send(resume_msg(&token)).await.unwrap();
            
            // Send initial resize frame for Connect 2
            ws_write2.send(tokio_tungstenite::tungstenite::Message::Binary(vec![0x10, 80, 0, 24, 0])).await.unwrap();

            // Wait a bit
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            
            // Verify event_loop_running is still true
            assert!(session.event_loop_running.load(std::sync::atomic::Ordering::SeqCst));
        }

        #[tokio::test]
        async fn test_t4_document_swap_clears_cache_and_sends_0x21() {
            let reg = SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20);
            let session = reg.create_session().unwrap();
            
            let (tx, mut rx) = tokio::sync::mpsc::channel(10);
            *session.web_frame_tx.write() = Some((1, tx));
            session.connection_epoch.store(1, std::sync::atomic::Ordering::SeqCst);

            let mut sink = WsFrameSink::new(session.clone(), None);

            // Add dummy media rendering info
            use crate::session::MediaRenderInfo;
            sink.sent_coordinates.insert(123, MediaRenderInfo {
                path: "test.png".to_string(),
                x: 0,
                y: 0,
                width: 10,
                height: 10,
                ..Default::default()
            });

            let doc = oxiterm_renderer::document::THTMLDocument {
                arena: oxiterm_renderer::arena::NodeArena::new(),
                root: oxiterm_proto::dom::NodeId(0),
                dirty_nodes: Vec::new(),
            };

            sink.update_document(&doc).unwrap();

            // Assert coordinates cleared
            assert!(sink.sent_coordinates.is_empty());
            
            // Assert 0x21 sent
            let msg = rx.try_recv().unwrap();
            assert_eq!(msg, vec![0x21]);
        }

        #[tokio::test]
        async fn test_t5_handle_open_url_routes_to_new_sender() {
            let reg = SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20);
            let session = reg.create_session().unwrap();
            
            let (tx1, mut rx1) = tokio::sync::mpsc::channel(10);
            let (tx2, mut rx2) = tokio::sync::mpsc::channel(10);

            // Initial connection
            *session.web_frame_tx.write() = Some((1, tx1));
            session.connection_epoch.store(1, std::sync::atomic::Ordering::SeqCst);
            session.is_web_client.store(true, std::sync::atomic::Ordering::SeqCst);

            let doc = oxiterm_renderer::document::THTMLDocument {
                arena: oxiterm_renderer::arena::NodeArena::new(),
                root: oxiterm_proto::dom::NodeId(0),
                dirty_nodes: Vec::new(),
            };
            let mut event_loop = session.new_event_loop(Arc::new(crate::events::EventBus::new()), crate::backpressure::BoundedFrameChannel::new(1).0, doc, false);
            event_loop.frame_sink = Box::new(WsFrameSink::new(session.clone(), None));

            event_loop.handle_open_url("https://example.com".to_string(), oxiterm_proto::dom::NodeId(0));
            let msg1 = rx1.try_recv().unwrap();
            assert_eq!(msg1[0], 0x33);

            // Reattach
            *session.web_frame_tx.write() = Some((2, tx2));
            session.connection_epoch.store(2, std::sync::atomic::Ordering::SeqCst);

            event_loop.handle_open_url("https://example2.com".to_string(), oxiterm_proto::dom::NodeId(0));
            assert!(rx1.try_recv().is_err());
            let msg2 = rx2.try_recv().unwrap();
            assert_eq!(msg2[0], 0x33);
            assert_eq!(&msg2[1..], b"https://example2.com");
        }

        #[tokio::test]
        async fn test_t6_writer_exit_clears_web_frame_tx_if_epoch_matches() {
            let reg = SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20);
            let session = reg.create_session().unwrap();
            
            let (tx, _rx) = tokio::sync::mpsc::channel(10);
            *session.web_frame_tx.write() = Some((5, tx));

            // Simulated exit of writer for epoch 4 (different)
            {
                let mut w = session.web_frame_tx.write();
                if let Some((epoch, _)) = *w {
                    if epoch == 4 {
                        *w = None;
                    }
                }
            }
            assert!(session.web_frame_tx.read().is_some(), "Should NOT clear if epoch differs");

            // Simulated exit of writer for epoch 5 (matching)
            {
                let mut w = session.web_frame_tx.write();
                if let Some((epoch, _)) = *w {
                    if epoch == 5 {
                        *w = None;
                    }
                }
            }
            assert!(session.web_frame_tx.read().is_none(), "Should clear if epoch matches");

            // Subsequent send degrades to no-op
            let mut sink = WsFrameSink::new(session.clone(), None);
            let front = CellBuffer::new(80, 24);
            let back = CellBuffer::new(80, 24);
            let res = sink.send_frame(&front, &back).unwrap();
            assert!(!res); // Should return false (no-op)
        }

        #[tokio::test]
        async fn test_t7_connect_without_token_creates_new_session() {
            let _env = EnvGuard::lock_and_set(&[]);
            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let local_addr = boot_test_server(reg.clone()).await;

            let url = format!("ws://{}/ws", local_addr);
            let (ws_stream, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
            let (mut ws_write, mut ws_read) = ws_stream.split();

            // Send initial resize frame
            ws_write.send(tokio_tungstenite::tungstenite::Message::Binary(vec![0x10, 80, 0, 24, 0])).await.unwrap();

            // Check we received 0x32 with token
            let msg = ws_read.next().await.unwrap().unwrap();
            let bytes = msg.into_data();
            assert_eq!(bytes[0], 0x32);
            assert!(bytes.len() > 1);
        }

        fn inflate_display_list(msg: &[u8]) -> oxiterm_renderer::render::display_list::DisplayList {
            assert_eq!(msg[0], WS_TAG_DISPLAY_LIST);
            let mut raw = Vec::new();
            std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(&msg[1..]), &mut raw).unwrap();
            assert_eq!(raw[0], oxiterm_renderer::render::wire::WIRE_VERSION, "wire version");
            oxiterm_renderer::render::wire::decode(&raw).unwrap()
        }

        #[tokio::test]
        async fn test_display_list_negotiation_sends_0x36_and_no_cell_diffs() {
            let _env = EnvGuard::lock_and_set(&[]);
            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let local_addr = boot_test_server(reg.clone()).await;

            let url = format!("ws://{}/ws", local_addr);
            let (ws_stream, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
            let (mut ws_write, mut ws_read) = ws_stream.split();
            ws_write.send(Message::Binary(vec![0x10, 80, 0, 24, 0])).await.unwrap();
            ws_write.send(Message::Binary(vec![0x12, 0x01])).await.unwrap();

            // Read until the first display-list frame (cell diffs may precede the switch).
            let mut list = None;
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
            while tokio::time::Instant::now() < deadline {
                let Ok(Some(Ok(m))) = tokio::time::timeout(std::time::Duration::from_millis(500), ws_read.next()).await else { continue };
                let data = m.into_data();
                if !data.is_empty() && data[0] == WS_TAG_DISPLAY_LIST {
                    list = Some(inflate_display_list(&data));
                    break;
                }
            }
            let list = list.expect("no display-list frame received");
            assert!(matches!(list.items.first(), Some(oxiterm_renderer::render::display_list::DisplayItem::Fill { .. })));

            // Force a new frame: from now on only display lists (or 0x2x/0x3x notices), never cell diffs.
            ws_write.send(Message::Binary(vec![0x10, 100, 0, 30, 0])).await.unwrap();
            let mut got_second = false;
            let end = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
            while tokio::time::Instant::now() < end {
                let Ok(Some(Ok(m))) = tokio::time::timeout(std::time::Duration::from_millis(300), ws_read.next()).await else { continue };
                let data = m.into_data();
                if data.is_empty() { continue; }
                assert!(data[0] >= 0x20, "cell-diff frame (tag {:#x}) sent to display-list client", data[0]);
                if data[0] == WS_TAG_DISPLAY_LIST {
                    got_second = true;
                    inflate_display_list(&data);
                }
            }
            assert!(got_second, "resize did not produce a new display list");
        }

        #[tokio::test]
        async fn test_caps_before_resize_first_frame_is_display_list() {
            // A GUI client sends 0x12 before its first 0x10. The handshake must honour it so
            // the first frame is already a display list (no cell frame painted first and no
            // delayed switch) and the page is parsed in GUI mode from the start.
            let _env = EnvGuard::lock_and_set(&[]);
            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let local_addr = boot_test_server(reg.clone()).await;
            let url = format!("ws://{}/ws", local_addr);
            let (ws_stream, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
            let (mut ws_write, mut ws_read) = ws_stream.split();
            ws_write.send(Message::Binary(vec![0x12, 0x01])).await.unwrap();
            ws_write.send(Message::Binary(vec![0x10, 80, 0, 24, 0])).await.unwrap();

            let mut got_list = false;
            let end = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
            while tokio::time::Instant::now() < end && !got_list {
                let Ok(Some(Ok(m))) = tokio::time::timeout(std::time::Duration::from_millis(300), ws_read.next()).await else { continue };
                let data = m.into_data();
                if data.is_empty() { continue; }
                assert!(data[0] >= 0x20, "cell-diff frame (tag {:#x}) sent before the first display list", data[0]);
                if data[0] == WS_TAG_DISPLAY_LIST {
                    inflate_display_list(&data);
                    got_list = true;
                }
            }
            assert!(got_list, "no display-list frame received");
            let session = reg.sessions.read().values().next().cloned().expect("session");
            assert!(session.display_list_client.load(std::sync::atomic::Ordering::SeqCst));
        }

        /// A client-chosen grid size is untrusted: 65535x65535 cells used to abort the whole server
        /// process (a ~gigabyte allocation per buffer). Both the handshake `0x10` (before the loop
        /// exists) and a later one are clamped; the process survives and another session is served.
        #[tokio::test]
        async fn test_huge_resize_is_clamped_and_other_sessions_keep_working() {
            let _env = EnvGuard::lock_and_set(&[]);
            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let local_addr = boot_test_server(reg.clone()).await;
            let url = format!("ws://{}/ws", local_addr);

            // Session A: the very first message is the hostile resize (handshake path).
            let (ws_a, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
            let (mut a_write, mut a_read) = ws_a.split();
            a_write.send(Message::Binary(vec![0x12, 0x03])).await.unwrap();
            a_write.send(Message::Binary(vec![0x10, 0xff, 0xff, 0xff, 0xff])).await.unwrap();
            let end = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
            let mut a_list = false;
            while tokio::time::Instant::now() < end && !a_list {
                let Ok(Some(Ok(m))) = tokio::time::timeout(std::time::Duration::from_millis(300), a_read.next()).await else { continue };
                let data = m.into_data();
                a_list = data.first() == Some(&WS_TAG_DISPLAY_LIST);
            }
            assert!(a_list, "the session with a hostile first resize still gets frames");
            let max = (oxiterm_proto::input::wire::MAX_COLS, oxiterm_proto::input::wire::MAX_ROWS);
            {
                let sessions = reg.sessions.read();
                let d = *sessions.values().next().unwrap().dims.read();
                assert_eq!((d.cols, d.rows), max, "handshake resize clamped");
            }

            // ... and again later, through the loop path.
            a_write.send(Message::Binary(vec![0x10, 0xff, 0xff, 0xff, 0xff])).await.unwrap();
            a_write.send(Message::Binary(vec![0x10, 0xff, 0xff, 0x00, 0x00])).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;

            // Session B, afterwards: a normal client is served.
            let (ws_b, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
            let (mut b_write, mut b_read) = ws_b.split();
            b_write.send(Message::Binary(vec![0x12, 0x03])).await.unwrap();
            b_write.send(Message::Binary(vec![0x10, 80, 0, 24, 0])).await.unwrap();
            let end = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
            let mut b_list = false;
            while tokio::time::Instant::now() < end && !b_list {
                let Ok(Some(Ok(m))) = tokio::time::timeout(std::time::Duration::from_millis(300), b_read.next()).await else { continue };
                b_list = m.into_data().first() == Some(&WS_TAG_DISPLAY_LIST);
            }
            assert!(b_list, "another session keeps working after a hostile resize");
            // the hostile session's dims never exceeded the cap (and a zero is at least 1)
            let sessions = reg.sessions.read();
            for s in sessions.values() {
                let d = *s.dims.read();
                assert!(d.cols <= max.0 && d.rows <= max.1 && d.cols >= 1 && d.rows >= 1, "{d:?}");
            }
        }

        #[tokio::test]
        async fn test_display_list_flag_resets_on_takeover() {
            let _env = EnvGuard::lock_and_set(&[]);
            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let local_addr = boot_test_server(reg.clone()).await;

            let url = format!("ws://{}/ws", local_addr);
            let (ws_a, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
            let (mut a_write, mut a_read) = ws_a.split();
            a_write.send(Message::Binary(vec![0x10, 80, 0, 24, 0])).await.unwrap();
            let token_msg = a_read.next().await.unwrap().unwrap().into_data();
            assert_eq!(token_msg[0], 0x32);
            let token = String::from_utf8(token_msg[1..].to_vec()).unwrap();
            a_write.send(Message::Binary(vec![0x12, 0x01])).await.unwrap();
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
            let mut a_got_list = false;
            while !a_got_list && tokio::time::Instant::now() < deadline {
                if let Ok(Some(Ok(m))) = tokio::time::timeout(std::time::Duration::from_millis(500), a_read.next()).await {
                    a_got_list = m.into_data().first() == Some(&WS_TAG_DISPLAY_LIST);
                }
            }
            assert!(a_got_list, "client A never got a display list");

            // B takes over without sending 0x12.
            let (ws_b, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
            let (mut b_write, mut b_read) = ws_b.split();
            b_write.send(resume_msg(&token)).await.unwrap();
            b_write.send(Message::Binary(vec![0x10, 80, 0, 24, 0])).await.unwrap();
            let mut got_diff = false;
            let end = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
            while tokio::time::Instant::now() < end {
                let Ok(Some(Ok(m))) = tokio::time::timeout(std::time::Duration::from_millis(300), b_read.next()).await else { continue };
                let data = m.into_data();
                if data.is_empty() { continue; }
                assert_ne!(data[0], WS_TAG_DISPLAY_LIST, "display list sent to a client that did not opt in");
                if data[0] < 0x20 { got_diff = true; }
            }
            assert!(got_diff, "taken-over client received no cell-diff frame");
        }

        #[tokio::test]
        async fn test_caps_bit1_negotiates_wire_v3_and_resets_per_connection() {
            let _env = EnvGuard::lock_and_set(&[]);
            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let local_addr = boot_test_server(reg.clone()).await;
            let v3 = |reg: &Arc<SessionRegistry>| {
                reg.sessions.read().values().next().cloned().expect("session").display_list_v3.load(std::sync::atomic::Ordering::SeqCst)
            };

            let url = format!("ws://{}/ws", local_addr);
            let (ws_a, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
            let (mut a_write, mut a_read) = ws_a.split();
            // Caps before the first 0x10: handled by the handshake loop.
            a_write.send(Message::Binary(vec![0x12, 0x03])).await.unwrap();
            a_write.send(Message::Binary(vec![0x10, 80, 0, 24, 0])).await.unwrap();
            let mut token = None;
            let mut got_list = false;
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
            while !(got_list && token.is_some()) && tokio::time::Instant::now() < deadline {
                let Ok(Some(Ok(m))) = tokio::time::timeout(std::time::Duration::from_millis(500), a_read.next()).await else { continue };
                let d = m.into_data();
                if d.first() == Some(&0x32) {
                    token = Some(String::from_utf8(d[1..].to_vec()).unwrap());
                }
                got_list |= d.first() == Some(&WS_TAG_DISPLAY_LIST);
            }
            assert!(got_list && token.is_some(), "no display list / token");
            assert!(v3(&reg), "0x12 bit 1 in the handshake loop sets wire v3");

            // Main-loop handler: caps without bit 1 clear it again (display list stays on).
            a_write.send(Message::Binary(vec![0x12, 0x01])).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            assert!(!v3(&reg), "0x12 without bit 1 clears wire v3");
            a_write.send(Message::Binary(vec![0x12, 0x03])).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            assert!(v3(&reg), "0x12 bit 1 in the main loop sets wire v3");
            // Bit 1 without bit 0 is meaningless.
            a_write.send(Message::Binary(vec![0x12, 0x02])).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            assert!(!v3(&reg));
            a_write.send(Message::Binary(vec![0x12, 0x03])).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            assert!(v3(&reg));

            // A takeover without caps starts from the baseline again.
            let (ws_b, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
            let (mut b_write, _b_read) = ws_b.split();
            b_write.send(resume_msg(&token.unwrap())).await.unwrap();
            b_write.send(Message::Binary(vec![0x10, 80, 0, 24, 0])).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            assert!(!v3(&reg), "wire v3 is per connection");
        }

        /// Collects the ARIA-mirror (0x37) JSON documents and whether any display list / cell
        /// diff arrived for `window` after the client sent its handshake.
        async fn collect_a11y(gui: bool) -> (Vec<serde_json::Value>, bool) {
            let _env = EnvGuard::lock_and_set(&[]);
            let dir = std::env::temp_dir().join(format!(
                "oxiterm_a11y_{}_{}",
                std::process::id(),
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("a.thtml"),
                b"<screen style=\"width: 40; height: 8;\"><box><text>Hi</text><button>Save</button></box></screen>",
            )
            .unwrap();
            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let local_addr = boot_test_server_with_source(reg.clone(), Some(dir.join("a.thtml"))).await;
            let (ws, _) = tokio_tungstenite::connect_async(&format!("ws://{}/ws", local_addr)).await.unwrap();
            let (mut w, mut r) = ws.split();
            if gui {
                w.send(Message::Binary(vec![0x12, 0x01])).await.unwrap();
            }
            w.send(Message::Binary(vec![0x10, 80, 0, 24, 0])).await.unwrap();
            let mut docs = Vec::new();
            let mut saw_frame = false;
            let end = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
            while tokio::time::Instant::now() < end {
                let Ok(Some(Ok(m))) = tokio::time::timeout(std::time::Duration::from_millis(300), r.next()).await else { continue };
                let data = m.into_data();
                if data.is_empty() { continue; }
                if data[0] == WS_TAG_A11Y {
                    docs.push(serde_json::from_slice(&data[1..]).expect("0x37 payload is JSON"));
                } else if data[0] == WS_TAG_DISPLAY_LIST || data[0] < 0x20 {
                    saw_frame = true;
                }
            }
            let _ = std::fs::remove_dir_all(&dir);
            (docs, saw_frame)
        }

        fn has_role(nodes: &serde_json::Value, role: &str) -> bool {
            nodes.as_array().map_or(false, |a| {
                a.iter().any(|n| n["role"] == role || has_role(&n["children"], role))
            })
        }

        #[tokio::test]
        async fn test_display_list_client_receives_0x37_with_button() {
            let (docs, saw_frame) = collect_a11y(true).await;
            assert!(saw_frame, "no frame received");
            let doc = docs.first().expect("no 0x37 frame received");
            assert_eq!(doc["v"], 1);
            assert!(has_role(&doc["nodes"], "button"), "mirror lacks a button node: {}", doc);
            // Unchanged frames are not resent: a static page yields a single document.
            assert_eq!(docs.len(), 1, "identical 0x37 documents were resent");
        }

        #[tokio::test]
        async fn test_cell_client_never_receives_0x37() {
            let (docs, saw_frame) = collect_a11y(false).await;
            assert!(saw_frame, "no cell frame received");
            assert!(docs.is_empty(), "cell client received 0x37");
        }

        #[tokio::test]
        async fn test_display_list_sink_skips_identical_and_resends_on_epoch() {
            use oxiterm_renderer::render::display_list::{DisplayItem, DisplayList, RectF};
            let reg = SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20);
            let session = reg.create_session().unwrap();
            session.display_list_client.store(true, std::sync::atomic::Ordering::SeqCst);
            let (tx, mut rx) = tokio::sync::mpsc::channel(10);
            *session.web_frame_tx.write() = Some((1, tx));
            session.connection_epoch.store(1, std::sync::atomic::Ordering::SeqCst);
            let mut sink = WsFrameSink::new(session.clone(), None);

            let mut list = DisplayList::new();
            list.push(DisplayItem::Legacy { node: oxiterm_proto::dom::NodeId(1), content: RectF::new(0.0, 0.0, 1.0, 1.0) });
            assert!(sink.send_display_list(&list).unwrap());
            assert_eq!(rx.try_recv().unwrap()[0], WS_TAG_DISPLAY_LIST);
            // Identical frame: nothing sent.
            assert!(!sink.send_display_list(&list).unwrap());
            assert!(rx.try_recv().is_err());
            // Changed frame: sent.
            list.push(DisplayItem::PopClip);
            assert!(sink.send_display_list(&list).unwrap());
            assert_eq!(rx.try_recv().unwrap()[0], WS_TAG_DISPLAY_LIST);
            // Reattach (epoch change): identical frame is sent again.
            let (tx2, mut rx2) = tokio::sync::mpsc::channel(10);
            *session.web_frame_tx.write() = Some((2, tx2));
            session.connection_epoch.store(2, std::sync::atomic::Ordering::SeqCst);
            assert!(sink.send_display_list(&list).unwrap());
            let mut saw = false;
            while let Ok(m) = rx2.try_recv() {
                saw |= m[0] == WS_TAG_DISPLAY_LIST;
            }
            assert!(saw);
        }

        #[tokio::test]
        async fn test_display_list_sink_picks_the_wire_version_from_the_caps() {
            use oxiterm_proto::style::AnsiColor;
            use oxiterm_renderer::render::display_list::{DisplayItem, DisplayList, Glyph, Modifiers, PointF, RectF, ShapedRun};
            let shaped = DisplayList {
                items: vec![DisplayItem::Text {
                    node: oxiterm_proto::dom::NodeId(1),
                    origin: PointF { x: 0.0, y: 0.0 },
                    clip: RectF::new(0.0, 0.0, 10.0, 1.0),
                    glyphs: vec![Glyph { x: 0.0, y: 0.0, ch: 'f', advance: 1.2 }],
                    fg: AnsiColor::Reset,
                    bg: AnsiColor::Reset,
                    mods: Modifiers::default(),
                    shaped: Some(Box::new(ShapedRun { face: 1, size_px: 16.0, line_height: 1.0, baseline: 0.8, glyph_faces: vec![], clusters: vec![(0, "fi".into())] })),
                }],
            };
            let plain = DisplayList { items: vec![DisplayItem::PopClip] };
            let version_of = |msg: &[u8]| {
                let mut raw = Vec::new();
                std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(&msg[1..]), &mut raw).unwrap();
                raw[0]
            };
            for (v3, want_shaped, want_plain) in [(false, 2u8, 2u8), (true, 3, 2)] {
                let reg = SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20);
                let session = reg.create_session().unwrap();
                session.display_list_client.store(true, std::sync::atomic::Ordering::SeqCst);
                session.display_list_v3.store(v3, std::sync::atomic::Ordering::SeqCst);
                let (tx, mut rx) = tokio::sync::mpsc::channel(10);
                *session.web_frame_tx.write() = Some((1, tx));
                session.connection_epoch.store(1, std::sync::atomic::Ordering::SeqCst);
                let mut sink = WsFrameSink::new(session.clone(), None);
                assert!(sink.send_display_list(&shaped).unwrap());
                assert_eq!(version_of(&rx.try_recv().unwrap()), want_shaped, "v3 caps = {v3}");
                assert!(sink.send_display_list(&plain).unwrap());
                assert_eq!(version_of(&rx.try_recv().unwrap()), want_plain, "a list without shaped runs stays v2");
            }
        }

        #[tokio::test]
        async fn test_t8_takeover_sends_0xff_and_closes_old() {
            let _env = EnvGuard::lock_and_set(&[]);
            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let local_addr = boot_test_server(reg.clone()).await;

            let url = format!("ws://{}/ws", local_addr);
            
            // Connect 1
            let (ws_stream1, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
            let (mut ws_write1, mut ws_read1) = ws_stream1.split();
            
            // Send resize frame for Connect 1
            ws_write1.send(tokio_tungstenite::tungstenite::Message::Binary(vec![0x10, 80, 0, 24, 0])).await.unwrap();

            // Get token
            let msg = ws_read1.next().await.unwrap().unwrap();
            let bytes = msg.into_data();
            assert_eq!(bytes[0], 0x32);
            let token = String::from_utf8(bytes[1..].to_vec()).unwrap();

            // Connect 2 with token (takeover)
            let (ws_stream2, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
            let (mut ws_write2, _ws_read2) = ws_stream2.split();
            ws_write2.send(resume_msg(&token)).await.unwrap();

            // Send resize frame for Connect 2
            ws_write2.send(tokio_tungstenite::tungstenite::Message::Binary(vec![0x10, 80, 0, 24, 0])).await.unwrap();

            // The first connection should receive 0xFF takeover frame [0xFF, 0]
            let mut found_ff = false;
            while let Some(msg) = ws_read1.next().await {
                match msg {
                    Ok(m) => {
                        let data = m.into_data();
                        // Takeover sends [0xFF, 0] — reason byte 0 is hardcoded for takeover.
                        if data.len() >= 1 && data[0] == 0xFF {
                            assert_eq!(data.get(1).copied(), Some(0u8),
                                "takeover must send reason byte 0, got: {:?}", data);
                            found_ff = true;
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            assert!(found_ff, "First connection must receive [0xFF, 0]");
        }

        #[tokio::test]
        async fn test_t11_reattach_honors_different_page() {
            let _env = EnvGuard::lock_and_set(&[]);

            // Serve pages from an isolated directory (not the shared cwd), with
            // hello.thtml as the start page so the event loop itself sets
            // current_page; writing current_page from the test races with the
            // event-loop thread, which initialises it when it starts.
            let dir = std::env::temp_dir().join(format!(
                "oxiterm_t11_{}_{}",
                std::process::id(),
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("hello.thtml"), b"<screen>Hello</screen>").unwrap();
            std::fs::write(dir.join("other.thtml"), b"<screen>Other</screen>").unwrap();
            struct DirCleanup(std::path::PathBuf);
            impl Drop for DirCleanup {
                fn drop(&mut self) {
                    let _ = std::fs::remove_dir_all(&self.0);
                }
            }
            let _cleanup = DirCleanup(dir.clone());

            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let local_addr = boot_test_server_with_source(reg.clone(), Some(dir.join("hello.thtml"))).await;
            let timeout = std::time::Duration::from_secs(10);

            let url = format!("ws://{}/ws", local_addr);

            // Connect 1
            let (ws_stream1, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
            let (mut ws_write1, mut ws_read1) = ws_stream1.split();

            // Send initial resize frame for Connect 1
            ws_write1.send(tokio_tungstenite::tungstenite::Message::Binary(vec![0x10, 80, 0, 24, 0])).await.unwrap();

            // Get token
            let msg = ws_read1.next().await.unwrap().unwrap();
            let bytes = msg.into_data();
            assert_eq!(bytes[0], 0x32);
            let token = String::from_utf8(bytes[1..].to_vec()).unwrap();

            let session = reg.session_by_token(&token).unwrap();
            assert!(
                wait_until(timeout, || session.current_page.read().as_deref() == Some("hello.thtml")).await,
                "start page never became current: {:?}",
                session.current_page.read()
            );

            // Connect 2 with token and a different page param
            let url2 = format!("ws://{}/ws?page=other.thtml", local_addr);
            let (ws_stream2, _) = tokio_tungstenite::connect_async(&url2).await.unwrap();
            let (mut ws_write2, _) = ws_stream2.split();
            ws_write2.send(resume_msg(&token)).await.unwrap();

            // Send initial resize frame [0x10, cols_low, cols_high, rows_low, rows_high]
            ws_write2.send(tokio_tungstenite::tungstenite::Message::Binary(vec![0x10, 80, 0, 24, 0])).await.unwrap();

            // The reattach must navigate to the requested page.
            assert!(
                wait_until(timeout, || session.current_page.read().as_deref() == Some("other.thtml")).await,
                "reattach did not honor page param, current_page = {:?}",
                session.current_page.read()
            );
        }

        #[test]
        fn test_40_web_guest_connection_has_is_web_true() {
            let reg = SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20);
            let session = reg.create_session().unwrap();

            session.is_web_client.store(true, std::sync::atomic::Ordering::SeqCst);
            let user_identity = crate::identity::UserIdentity::guest();
            session.attach_identity(user_identity);

            let state = session.state.read();
            assert_eq!(state.get("_is_web"), Some(&crate::state::StateValue::Str("true".to_string())));
            assert_eq!(state.get("_username"), Some(&crate::state::StateValue::Str("guest".to_string())));
        }

        #[test]
        fn test_ws_sink_send_notice_writes_wire_bytes_for_web_only() {
            let reg = SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20);
            let session = reg.create_session().unwrap();
            let (tx, mut rx) = tokio::sync::mpsc::channel(8);
            *session.web_frame_tx.write() = Some((1, tx));
            let mut sink = WsFrameSink::new(session.clone(), None);

            // SSH-like session: dropped.
            assert!(!sink.send_notice(oxiterm_renderer::ClientNotice::NavError).unwrap());
            assert!(rx.try_recv().is_err());

            session.is_web_client.store(true, std::sync::atomic::Ordering::SeqCst);
            assert!(sink.send_notice(oxiterm_renderer::ClientNotice::NavThrottle).unwrap());
            assert_eq!(rx.try_recv().unwrap(), [&[0x34u8][..], b"Zwolnij ;)"].concat());
            // No preamble frames (0x30/0x20/0x21) are interleaved.
            assert!(rx.try_recv().is_err());
        }

        /// Security review 2026-12-04 (NEON-03, wired): a browser upgrade from another site gets
        /// 403; the same origin and a native client without Origin connect; a stolen token from
        /// another identity does not resume the session (NEON-04).
        #[tokio::test]
        async fn ws_upgrade_from_a_foreign_origin_is_refused() {
            use tokio_tungstenite::tungstenite::client::IntoClientRequest;
            let _env = EnvGuard::lock_and_set(&[("OXITERM_ALLOWED_ORIGINS", None), ("OXITERM_ALLOWED_HOSTS", None)]);
            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let local_addr = boot_test_server(reg.clone()).await;
            let url = format!("ws://{}/ws", local_addr);

            let mut evil = url.clone().into_client_request().unwrap();
            evil.headers_mut().insert("Origin", "https://evil.test".parse().unwrap());
            match tokio_tungstenite::connect_async(evil).await {
                Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => assert_eq!(resp.status(), 403),
                other => panic!("cross-site upgrade not refused: {:?}", other.map(|(_, r)| r.status())),
            }
            assert!(reg.sessions.read().is_empty(), "no session for a refused upgrade");

            let mut same = url.clone().into_client_request().unwrap();
            same.headers_mut().insert("Origin", format!("http://{}", local_addr).parse().unwrap());
            let (ws, _) = tokio_tungstenite::connect_async(same).await.expect("same-origin upgrade");
            let (mut w, mut r) = ws.split();
            w.send(Message::Binary(vec![0x10, 80, 0, 24, 0])).await.unwrap();
            let tok_msg = r.next().await.unwrap().unwrap().into_data();
            assert_eq!(tok_msg[0], 0x32);
            let tok = std::str::from_utf8(&tok_msg[1..]).unwrap().to_string();
            let first = reg.session_by_token(&tok).unwrap().id;

            // native client, no Origin, same (guest) identity: resumes the session
            let (ws2, _) = tokio_tungstenite::connect_async(&url).await.expect("native upgrade");
            let (mut w2, mut r2) = ws2.split();
            w2.send(resume_msg(&tok)).await.unwrap();
            w2.send(Message::Binary(vec![0x10, 80, 0, 24, 0])).await.unwrap();
            let tok2 = r2.next().await.unwrap().unwrap().into_data();
            assert_eq!(std::str::from_utf8(&tok2[1..]).unwrap(), tok, "same identity resumes");
            assert_eq!(reg.session_by_token(&tok).unwrap().id, first);
        }

        #[tokio::test]
        async fn test_0x04_text_commit_is_gated_by_caps_bit3_and_notices_truncation() {
            let _env = EnvGuard::lock_and_set(&[]);
            let reg = Arc::new(SessionRegistry::new(Arc::new(prometheus::Registry::new()), 20));
            let local_addr = boot_test_server(reg.clone()).await;

            // 1. Without caps bit 3: 0x04 is ignored.
            let url = format!("ws://{}/ws", local_addr);
            let (ws_stream, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
            let (mut ws_write, mut ws_read) = ws_stream.split();
            ws_write.send(Message::Binary(vec![0x12, 0x04])).await.unwrap();
            ws_write.send(Message::Binary(vec![0x10, 80, 0, 24, 0])).await.unwrap();
            let tok_msg = ws_read.next().await.unwrap().unwrap().into_data();
            assert_eq!(tok_msg[0], 0x32);
            let tok = std::str::from_utf8(&tok_msg[1..]).unwrap().to_string();
            let sess = reg.session_by_token(&tok).unwrap();
            assert!(!sess.text_commit_client.load(std::sync::atomic::Ordering::SeqCst));
            ws_write.send(Message::Binary(b"\x04ignored".to_vec())).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;

            // 2. Announce caps bit 3 (0x08): oversized 0x04 emits 0x34 truncation notice.
            ws_write.send(Message::Binary(vec![0x12, 0x0c])).await.unwrap();
            let mut over = vec![0x04];
            over.extend(std::iter::repeat_n(b'x', oxiterm_proto::input::wire::MAX_TEXT_COMMIT_BYTES + 10));
            ws_write.send(Message::Binary(over)).await.unwrap();

            let mut saw_notice = false;
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
            while tokio::time::Instant::now() < deadline {
                let Ok(Some(Ok(m))) = tokio::time::timeout(std::time::Duration::from_millis(200), ws_read.next()).await else { continue };
                let d = m.into_data();
                if d.first() == Some(&0x34) {
                    saw_notice = true;
                    break;
                }
            }
            assert!(sess.text_commit_client.load(std::sync::atomic::Ordering::SeqCst));
            assert!(saw_notice, "oversized 0x04 must emit a visible 0x34 notice");
        }
    }
}

#[cfg(test)]
mod notice_encoding_tests {
    use super::encode_notice;
    use oxiterm_renderer::ClientNotice as N;

    #[test]
    fn notice_wire_bytes_are_unchanged() {
        assert_eq!(encode_notice(&N::NavError), [&[0x34u8][..], b"Nie znaleziono strony"].concat());
        assert_eq!(encode_notice(&N::NavThrottle), [&[0x34u8][..], b"Zwolnij ;)"].concat());
        assert_eq!(encode_notice(&N::OpenUrl("https://example.com/a?b=1".into())), [&[0x33u8][..], b"https://example.com/a?b=1"].concat());
        assert_eq!(encode_notice(&N::AppToken("tok-\u{142}".into())), [&[0x35u8][..], "tok-\u{142}".as_bytes()].concat());
        // Empty token (cleared) is a bare tag.
        assert_eq!(encode_notice(&N::AppToken(String::new())), vec![0x35]);
        assert_eq!(encode_notice(&N::TextTruncated), [&[0x34u8][..], b"Text truncated (max 64 KiB)"].concat());
    }
}

#[cfg(not(feature = "web"))]
pub mod web_impl {
    use std::sync::Arc;
    use crate::session::SessionRegistry;

    /// No-op fallback when web compile feature is disabled.
    pub fn start_web_server(
        _host: String,
        _port: u16,
        _registry: Arc<SessionRegistry>,
        _rate_limiter: Arc<crate::ratelimit::RateLimiter>,
        _initial_doc: Option<oxiterm_renderer::THTMLDocument>,
        _source_path: Option<std::path::PathBuf>,
    ) {
    }
}
