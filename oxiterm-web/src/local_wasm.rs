//! wasm-bindgen face of the local mode (OxiUI 7.1): a thin wrapper over
//! [`crate::local::LocalSession`]. The page's JS owns timers, `fetch` and the DOM; this owns the
//! core, the painter call and the embedded fonts.

use wasm_bindgen::prelude::*;

use std::sync::Arc;

use oxiterm_core::script::PageScriptEnv;
use oxiterm_core::script_net::{HttpIn, HttpOut, MemoryStorage, StorageBackend, StorageError};

use crate::local::{LocalConfig, LocalSession};
use crate::WebTerminal;

/// `host:storage@1` in the browser: `window.localStorage`, every call wrapped (it throws in
/// private windows, with blocked site data, or when the quota is full). When it cannot be used
/// at all the session falls back to memory: it works until the tab closes and reports
/// `persistent() == false`.
#[derive(Debug)]
struct BrowserStorage {
    mem: MemoryStorage,
    use_browser: bool,
}

impl BrowserStorage {
    fn new() -> Self {
        let use_browser = Self::local().is_some_and(|s| {
            let probe = "oxiterm.oxs.__probe";
            s.set_item(probe, "1").is_ok() && s.remove_item(probe).is_ok()
        });
        Self { mem: MemoryStorage::new(), use_browser }
    }

    #[cfg(target_arch = "wasm32")]
    fn local() -> Option<web_sys::Storage> {
        web_sys::window()?.local_storage().ok().flatten()
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn local() -> Option<web_sys::Storage> {
        None
    }
}

impl StorageBackend for BrowserStorage {
    fn get(&self, key: &str) -> Result<Option<String>, StorageError> {
        if !self.use_browser {
            return self.mem.get(key);
        }
        Self::local().ok_or(StorageError::Unavailable)?.get_item(key).map_err(|_| StorageError::Unavailable)
    }
    fn set(&self, key: &str, value: &str) -> Result<(), StorageError> {
        if !self.use_browser {
            return self.mem.set(key, value);
        }
        Self::local().ok_or(StorageError::Unavailable)?.set_item(key, value).map_err(|_| StorageError::Quota)
    }
    fn remove(&self, key: &str) -> Result<(), StorageError> {
        if !self.use_browser {
            return self.mem.remove(key);
        }
        Self::local().ok_or(StorageError::Unavailable)?.remove_item(key).map_err(|_| StorageError::Unavailable)
    }
    fn keys(&self) -> Result<Vec<String>, StorageError> {
        if !self.use_browser {
            return self.mem.keys();
        }
        let s = Self::local().ok_or(StorageError::Unavailable)?;
        let n = s.length().map_err(|_| StorageError::Unavailable)?;
        // Only this tab's own prefix matters to the host; foreign keys are listed but never read.
        Ok((0..n).filter_map(|i| s.key(i).ok().flatten()).collect())
    }
    fn persistent(&self) -> bool {
        self.use_browser
    }
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console, js_name = error)]
    fn console_error(s: &str);
}

/// Routes Rust panics to `console.error` (otherwise a wasm panic is a bare "unreachable").
fn install_panic_hook() {
    #[cfg(target_arch = "wasm32")]
    {
        use std::sync::Once;
        static ONCE: Once = Once::new();
        ONCE.call_once(|| std::panic::set_hook(Box::new(|info| console_error(&format!("oxiterm-web panic: {info}")))));
    }
}

/// The core running in the browser.
#[wasm_bindgen]
pub struct LocalApp {
    s: LocalSession,
}

#[wasm_bindgen]
impl LocalApp {
    /// `pages_json` is the server's page index (`{"pages": {"path": "THTML text", ...}, "dirs": [...]}`); times are
    /// `performance.now()` milliseconds.
    #[wasm_bindgen(constructor)]
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        pages_json: &str,
        start_page: &str,
        cols: u16,
        rows: u16,
        mobile: bool,
        actions: bool,
        app_token: &str,
        env_json: &str,
        now_ms: f64,
    ) -> Result<LocalApp, String> {
        install_panic_hook();
        let v: serde_json::Value = serde_json::from_str(pages_json).map_err(|e| format!("pages: {e}"))?;
        let pages: Vec<(String, String)> = v["pages"]
            .as_object()
            .ok_or("pages: no `pages` object")?
            .iter()
            .filter_map(|(k, t)| t.as_str().map(|t| (k.clone(), t.to_string())))
            .collect();
        let dirs: Vec<String> = v["dirs"].as_array().map(|a| a.iter().filter_map(|d| d.as_str().map(str::to_string)).collect()).unwrap_or_default();
        let scripts: Vec<(String, String)> = v["scripts"]
            .as_object()
            .map(|o| {
                o.iter()
                    .filter_map(|(k, s)| s.as_str().map(|s| (k.clone(), s.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        let cfg = LocalConfig { start_page: start_page.to_string(), cols, rows, mobile, actions, app_token: app_token.to_string() };
        // `{"http_allow": ["host", ...] | null, "http_loopback_test": false}`: what the server
        // allows page scripts to reach. Anything malformed means "nothing".
        let env_v: serde_json::Value = serde_json::from_str(env_json).unwrap_or(serde_json::Value::Null);
        let http_allow = env_v["http_allow"]
            .as_array()
            .map(|a| a.iter().filter_map(|h| h.as_str().map(str::to_string)).collect::<Vec<_>>());
        let env = PageScriptEnv {
            storage: Some(Arc::new(BrowserStorage::new()) as Arc<dyn StorageBackend>),
            http_allow,
            http_loopback_test: env_v["http_loopback_test"].as_bool().unwrap_or(false),
            http_limits: None,
            forbid_rust: env_v["forbid_rust"].as_bool().unwrap_or(false),
            ..Default::default()
        };
        Ok(LocalApp { s: LocalSession::new_with_env(&cfg, pages, dirs, scripts, env, now_ms)? })
    }

    /// Feeds one web-protocol input message (0x01/0x02/0x03/0x04/0x10/0x11/0x31).
    pub fn input(&mut self, bytes: &[u8], now_ms: f64) {
        self.s.input(bytes, now_ms);
    }

    /// Runs the loop (reply queue, tick) and paints the newest frame, if any, straight from
    /// the display list: no wire encode, no inflate.
    pub fn pump(&mut self, term: &mut WebTerminal, now_ms: f64) {
        self.s.pump(now_ms);
        if let Some(list) = self.s.take_frames().pop() {
            term.paint_list(&list);
        }
    }

    /// Repaints the last list (after a canvas resize that cleared the canvas).
    pub fn repaint(&mut self, term: &mut WebTerminal) {
        if let Some(list) = self.s.last_list() {
            term.paint_list(&list);
        }
    }

    /// Milliseconds until `pump` is next due, or `None` (`undefined` in JS) when idle.
    pub fn next_delay_ms(&self, now_ms: f64) -> Option<f64> {
        self.s.next_delay_ms(now_ms)
    }

    /// Side-channel messages since the last call: `[u32le len][bytes]` repeated. Same tags as
    /// the WebSocket protocol (0x30, 0x33..0x35, 0x37, 0x21) plus local-only 0xE0.
    pub fn take_messages(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        for m in self.s.take_messages() {
            out.extend_from_slice(&(m.len() as u32).to_le_bytes());
            out.extend_from_slice(&m);
        }
        out
    }

    /// Actions to forward to the proxy: `[{"id":n,"body":"<json payload>"}]`.
    pub fn take_actions(&mut self) -> String {
        let list: Vec<serde_json::Value> =
            self.s.take_actions().into_iter().map(|a| serde_json::json!({ "id": a.id, "body": a.body })).collect();
        serde_json::Value::Array(list).to_string()
    }

    /// The App Server answered action `id` with `json`. False when the text is not JSON.
    pub fn action_reply(&mut self, id: u32, json: &str) -> bool {
        match serde_json::from_str::<serde_json::Value>(json) {
            Ok(v) => {
                self.s.action_reply(id, v);
                true
            }
            Err(_) => {
                self.s.action_failed(id);
                false
            }
        }
    }

    /// Action `id` failed (network, non-200): no response, like a dead App Server.
    pub fn action_failed(&mut self, id: u32) {
        self.s.action_failed(id);
    }

    /// The page script's last error (compile error, trap, refused capability) or `undefined`.
    /// The page logs it to the console: in local mode the visitor runs the code themselves.
    pub fn script_error(&self) -> Option<String> {
        self.s.script_error()
    }

    /// `host:http` work for the page's `fetch` bridge, as JSON:
    /// `[{"id":n,"op":"fetch","method","url","headers":[[name,value]],"body","stream","timeout_ms"}]`
    /// and `{"id":n,"op":"cancel"}`. The URL was validated against the allowlist by the core.
    pub fn take_http(&mut self) -> String {
        let list: Vec<serde_json::Value> = self
            .s
            .take_http()
            .into_iter()
            .map(|o| match o {
                HttpOut::Fetch { id, method, url, headers, body, stream, timeout_ms } => serde_json::json!({
                    "id": id, "op": "fetch", "method": method, "url": url, "headers": headers, "body": body, "stream": stream, "timeout_ms": timeout_ms
                }),
                HttpOut::Cancel { id } => serde_json::json!({ "id": id, "op": "cancel" }),
            })
            .collect();
        serde_json::Value::Array(list).to_string()
    }

    /// The bridge reports request `id`: kind 1 head (`status` = HTTP status), 2 body text,
    /// 3 end, 4 error (`status` = 1 network, 2 timeout, 3 too large, 4 redirect, 6 bad response).
    /// False for a stale id. Call `pump` afterwards.
    pub fn http_event(&mut self, id: f64, kind: u8, status: u16, text: &str) -> bool {
        if !(id.is_finite() && id >= 0.0 && id < 9.0e15) {
            return false;
        }
        let ev = match kind {
            1 => HttpIn::Head { status },
            2 => HttpIn::Data(text.to_string()),
            3 => HttpIn::End,
            4 => HttpIn::Error(i32::from(status)),
            _ => return false,
        };
        self.s.http_event(id as u64, ev)
    }

    /// Hands a fetched diagram file (`assets/flow.mmd`) to the core's virtual file system.
    pub fn mount_asset(&mut self, rel: &str, bytes: &[u8]) -> bool {
        self.s.mount_asset(rel, bytes)
    }

    /// Re-emits media coordinates after the page cached a requested asset.
    pub fn media_refresh(&mut self) {
        self.s.media_refresh();
    }
}

/// `FontBundle::metrics()` as JSON: the same document `/oxiui/fonts.json` serves.
#[wasm_bindgen]
pub fn local_fonts_json() -> String {
    serde_json::to_string(oxiterm_renderer::text::bundle::FontBundle::metrics()).unwrap_or_default()
}

/// The bytes of an embedded face (`oxi-mono`, `oxi-sans`) for `new FontFace(id, bytes)`: the
/// core already carries them, so local mode never downloads them a second time.
#[wasm_bindgen]
pub fn local_font_bytes(id: &str) -> Vec<u8> {
    oxiterm_renderer::text::bundle::FontBundle::font_bytes(id).map(<[u8]>::to_vec).unwrap_or_default()
}
