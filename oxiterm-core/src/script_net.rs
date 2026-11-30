//! `host:storage@1` and `host:http@1` for `<script lang="oxs">` pages (stage U.ChatDemo, D-41).
//!
//! Both capabilities exist to let a page in **browser local mode** keep a visitor's own data
//! (here: an API key) in the browser and talk straight to an allowlisted HTTPS API, without any
//! of it passing through the OxiUI server. They are therefore **fail-closed**:
//!
//! * the providers are always registered (so a script that asks for them still starts and can
//!   render its own notice), but without a host environment every call answers status `19`
//!   (unavailable). Server-driven and SSH sessions never get an environment;
//! * a page must list `storage` / `http` in `caps="..."`; the default capability set of a page
//!   is still `ui` + `log` only;
//! * `host:http` reaches **only** exact `https` origins on the allowlist (see [`HttpPolicy`]):
//!   operator list (`OXITERM_HTTP_ALLOW`) intersected with the page's `http-hosts="..."`.
//!
//! Nothing here performs I/O. [`StorageBackend`] is the storage the embedder plugs in (the
//! browser's `localStorage` in `oxiterm-web`); HTTP is a **queue**: the guest's requests land in
//! an outbox the embedder drains ([`HttpOut`]), the embedder performs them (the browser's
//! `fetch`) and feeds [`HttpIn`] events back. Events are delivered to the guest between turns,
//! deterministically, exactly like timers.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use oxiscript_abi::idl::{IdlFn, Interface};
use oxiscript_runtime::{
    CallbackEvent, Capability, CapabilityProvider, HandleTable, HostError, Value,
};
use parking_lot::Mutex;

// ---------------------------------------------------------------------------------------------
// Status codes (host-defined, >= 16)
// ---------------------------------------------------------------------------------------------

/// `storage.get`: no such key. `http.request`: malformed request (method, url, header, body).
pub const STATUS_NOT_FOUND_OR_BAD_REQUEST: i32 = 16;
/// `storage`: bad key. `http`: host not on the allowlist.
pub const STATUS_BAD_KEY_OR_DENIED_HOST: i32 = 17;
/// A size, quota, count or rate limit.
pub const STATUS_LIMIT: i32 = 18;
/// The capability has no backend (server-driven / SSH mode) or the backend failed.
pub const STATUS_UNAVAILABLE: i32 = 19;

// ---------------------------------------------------------------------------------------------
// host:storage@1
// ---------------------------------------------------------------------------------------------

/// Largest key (bytes).
pub const STORAGE_MAX_KEY: usize = 128;
/// Largest value (bytes).
pub const STORAGE_MAX_VALUE: usize = 16 * 1024;
/// Largest total of keys + values of one app (bytes).
pub const STORAGE_MAX_APP_BYTES: usize = 64 * 1024;
/// Most keys of one app.
pub const STORAGE_MAX_KEYS: usize = 64;

/// A backend failure. The guest only ever sees status [`STATUS_UNAVAILABLE`] or [`STATUS_LIMIT`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageError {
    /// The store cannot be used at all.
    Unavailable,
    /// The store refused a write for lack of room (browser quota).
    Quota,
}

/// The storage the embedder plugs in: flat string keys and values. Implementations must not
/// panic (the browser's can throw: wrap every call).
pub trait StorageBackend: Send + Sync + std::fmt::Debug {
    fn get(&self, key: &str) -> Result<Option<String>, StorageError>;
    fn set(&self, key: &str, value: &str) -> Result<(), StorageError>;
    fn remove(&self, key: &str) -> Result<(), StorageError>;
    /// Every key in the store (the host filters by its app prefix).
    fn keys(&self) -> Result<Vec<String>, StorageError>;
    /// Values survive a reload of the tab.
    fn persistent(&self) -> bool;
}

/// In-memory backend: tests, and the fallback when the browser's storage is blocked (private
/// mode). Not persistent.
#[derive(Debug, Default)]
pub struct MemoryStorage {
    map: Mutex<BTreeMap<String, String>>,
}

impl MemoryStorage {
    pub fn new() -> Self {
        Self::default()
    }

    /// Everything stored (tests).
    pub fn snapshot(&self) -> BTreeMap<String, String> {
        self.map.lock().clone()
    }
}

impl StorageBackend for MemoryStorage {
    fn get(&self, key: &str) -> Result<Option<String>, StorageError> {
        Ok(self.map.lock().get(key).cloned())
    }
    fn set(&self, key: &str, value: &str) -> Result<(), StorageError> {
        self.map.lock().insert(key.to_string(), value.to_string());
        Ok(())
    }
    fn remove(&self, key: &str) -> Result<(), StorageError> {
        self.map.lock().remove(key);
        Ok(())
    }
    fn keys(&self) -> Result<Vec<String>, StorageError> {
        Ok(self.map.lock().keys().cloned().collect())
    }
    fn persistent(&self) -> bool {
        false
    }
}

/// The logical app a page belongs to: its page id without the `.thtml` extension and without a
/// `_mobile` suffix (so `demos/chat` and `demos/chat_mobile` share one namespace), every other
/// byte outside `[A-Za-z0-9_/-]` escaped as `~XX` (hex; in particular `:` and `.`, which keeps
/// the prefix below unambiguous and the mapping injective).
pub fn storage_namespace(page_id: &str) -> String {
    let p = page_id.strip_suffix(".thtml").unwrap_or(page_id);
    let p = p.strip_suffix("_mobile").unwrap_or(p);
    // Injective: `[A-Za-z0-9_/-]` stay, every other UTF-8 byte becomes `~XX` (`~` is never kept),
    // so `my.chat` (`my~2echat`) and `my_chat` never share a namespace.
    let mut out = String::with_capacity(p.len());
    for &b in p.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'/' | b'-') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("~{b:02x}"));
        }
    }
    out
}

/// The backend key prefix of an app. The namespace cannot contain `:`, so two apps never share
/// a prefix and a script can never name a key outside its own.
pub fn storage_prefix(ns: &str) -> String {
    format!("oxiterm.oxs.{ns}:")
}

fn valid_storage_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= STORAGE_MAX_KEY && !key.chars().any(char::is_control)
}

/// One app's view of a backend, with every cap enforced. Used by the capability and testable
/// without a runtime.
pub struct AppStorage {
    backend: Arc<dyn StorageBackend>,
    prefix: String,
}

impl AppStorage {
    pub fn new(backend: Arc<dyn StorageBackend>, ns: &str) -> Self {
        Self { backend, prefix: storage_prefix(ns) }
    }

    fn full(&self, key: &str) -> String {
        format!("{}{key}", self.prefix)
    }

    /// `Err(status)` carries the host status the guest sees.
    pub fn get(&self, key: &str) -> Result<String, i32> {
        if !valid_storage_key(key) {
            return Err(STATUS_BAD_KEY_OR_DENIED_HOST);
        }
        match self.backend.get(&self.full(key)) {
            Ok(Some(v)) => Ok(v),
            Ok(None) => Err(STATUS_NOT_FOUND_OR_BAD_REQUEST),
            Err(_) => Err(STATUS_UNAVAILABLE),
        }
    }

    pub fn set(&self, key: &str, value: &str) -> Result<(), i32> {
        if !valid_storage_key(key) {
            return Err(STATUS_BAD_KEY_OR_DENIED_HOST);
        }
        if value.len() > STORAGE_MAX_VALUE {
            return Err(STATUS_LIMIT);
        }
        let full = self.full(key);
        // Quota: every key of this app, with this key's old value replaced by the new one.
        let keys = self.backend.keys().map_err(|_| STATUS_UNAVAILABLE)?;
        let mut count = 0usize;
        let mut bytes = 0usize;
        let mut exists = false;
        for k in keys.iter().filter(|k| k.starts_with(&self.prefix)) {
            if *k == full {
                exists = true;
                continue;
            }
            count += 1;
            let v = self.backend.get(k).map_err(|_| STATUS_UNAVAILABLE)?.unwrap_or_default();
            bytes += k.len() - self.prefix.len() + v.len();
        }
        let _ = exists;
        count += 1;
        bytes += key.len() + value.len();
        if count > STORAGE_MAX_KEYS || bytes > STORAGE_MAX_APP_BYTES {
            return Err(STATUS_LIMIT);
        }
        self.backend.set(&full, value).map_err(|e| match e {
            StorageError::Quota => STATUS_LIMIT,
            StorageError::Unavailable => STATUS_UNAVAILABLE,
        })
    }

    pub fn remove(&self, key: &str) -> Result<(), i32> {
        if !valid_storage_key(key) {
            return Err(STATUS_BAD_KEY_OR_DENIED_HOST);
        }
        self.backend.remove(&self.full(key)).map_err(|_| STATUS_UNAVAILABLE)
    }

    pub fn persistent(&self) -> bool {
        self.backend.persistent()
    }
}

/// Registers `host:storage@1`.
pub struct StorageProvider {
    interface: Interface,
    backend: Mutex<Option<Arc<dyn StorageBackend>>>,
}

impl StorageProvider {
    pub fn new(interface: Interface) -> Arc<Self> {
        Arc::new(Self { interface, backend: Mutex::new(None) })
    }

    /// `None` = unavailable (every call answers status 19).
    pub fn set_backend(&self, backend: Option<Arc<dyn StorageBackend>>) {
        *self.backend.lock() = backend;
    }
}

impl CapabilityProvider for StorageProvider {
    fn interface(&self) -> &Interface {
        &self.interface
    }

    fn instantiate(&self, ctx: &oxiscript_runtime::capability::InstanceCtx) -> Box<dyn Capability> {
        let app = self.backend.lock().clone().map(|b| AppStorage::new(b, &storage_namespace(&ctx.namespace)));
        Box::new(StorageCap { app })
    }
}

struct StorageCap {
    app: Option<AppStorage>,
}

fn str_arg(args: &[Value], idx: usize) -> Result<&str, HostError> {
    match args.get(idx) {
        Some(Value::Str(s)) => Ok(s),
        _ => Err(HostError::Trap("expected str argument".to_string())),
    }
}

fn i32_arg(args: &[Value], idx: usize) -> Result<i32, HostError> {
    match args.get(idx) {
        Some(Value::I32(v)) => Ok(*v),
        _ => Err(HostError::Trap("expected i32 argument".to_string())),
    }
}

impl Capability for StorageCap {
    fn call(&mut self, func: &IdlFn, args: &[Value]) -> Result<Option<Value>, HostError> {
        if func.name == "persistent" {
            return Ok(Some(Value::I32(i32::from(self.app.as_ref().is_some_and(AppStorage::persistent)))));
        }
        let Some(app) = &self.app else {
            return Err(HostError::Status(STATUS_UNAVAILABLE));
        };
        match func.name.as_str() {
            "get" => app.get(str_arg(args, 0)?).map(|v| Some(Value::Str(v))).map_err(HostError::Status),
            "set" => app.set(str_arg(args, 0)?, str_arg(args, 1)?).map(|()| None).map_err(HostError::Status),
            "remove" => app.remove(str_arg(args, 0)?).map(|()| None).map_err(HostError::Status),
            other => Err(HostError::Trap(format!("storage: unexpected call `{other}`"))),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// host:http@1: the allowlist
// ---------------------------------------------------------------------------------------------

/// Largest URL (bytes).
pub const HTTP_MAX_URL: usize = 2048;
/// Most request headers.
pub const HTTP_MAX_HEADERS: usize = 16;
/// Largest header value (bytes).
pub const HTTP_MAX_HEADER_VALUE: usize = 2048;
/// Body bytes returned by one `read`.
pub const HTTP_READ_CHUNK: usize = 32 * 1024;

/// Why a URL or an allowlist entry was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UrlError {
    /// Not `https` (or `http` where the loopback test flag does not allow it).
    Scheme,
    /// Empty, too long, or contains a control character, space, backslash, `#` or non-ASCII.
    Malformed,
    /// `user:pass@host`.
    Userinfo,
    /// An IPv4/IPv6 literal.
    IpLiteral,
    /// A trailing dot, an empty label, a bad character, a single label.
    BadHost,
    /// A port that is not decimal, is 0, or is empty.
    BadPort,
    /// Well formed, but the origin is not on the allowlist.
    NotAllowed,
}

impl UrlError {
    /// The `request` status the guest sees.
    pub fn status(self) -> i32 {
        match self {
            UrlError::NotAllowed => STATUS_BAD_KEY_OR_DENIED_HOST,
            _ => STATUS_NOT_FOUND_OR_BAD_REQUEST,
        }
    }
}

/// An origin on the allowlist: exact scheme, host and port.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Origin {
    pub https: bool,
    pub host: String,
    pub port: u16,
}

impl Origin {
    /// `https://host` or `https://host:8443` (the port is omitted when it is the default).
    pub fn to_url_prefix(&self) -> String {
        let (scheme, default) = if self.https { ("https", 443) } else { ("http", 80) };
        if self.port == default {
            format!("{scheme}://{}", self.host)
        } else {
            format!("{scheme}://{}:{}", self.host, self.port)
        }
    }
}

fn is_ipv4_literal(host: &str) -> bool {
    // Browsers also read `0x7f.1`, `127.1`, `2130706433`: refuse anything made of digits, dots
    // and hex markers only.
    !host.is_empty() && host.chars().all(|c| c.is_ascii_digit() || c == '.' || c == 'x' || c == 'X')
}

/// A DNS host name: ASCII letters, digits, `-`, labels of 1..=63 bytes, at least two labels,
/// no leading/trailing dot, not an IP literal. Case is folded to lower.
fn parse_host(raw: &str) -> Result<String, UrlError> {
    if raw.is_empty() || raw.len() > 253 {
        return Err(UrlError::BadHost);
    }
    if raw.starts_with('[') || raw.contains(':') {
        return Err(UrlError::IpLiteral);
    }
    if !raw.is_ascii() {
        // IDN must be given in punycode (`xn--...`): the allowlist compares ASCII bytes only.
        return Err(UrlError::Malformed);
    }
    let host = raw.to_ascii_lowercase();
    if is_ipv4_literal(&host) {
        return Err(UrlError::IpLiteral);
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 {
        return Err(UrlError::BadHost);
    }
    for l in &labels {
        if l.is_empty() || l.len() > 63 || l.starts_with('-') || l.ends_with('-') {
            return Err(UrlError::BadHost);
        }
        if !l.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
            return Err(UrlError::BadHost);
        }
    }
    // A purely numeric last label is never a registrable TLD: `1.2.3.4` style names.
    if labels.last().is_some_and(|l| l.chars().all(|c| c.is_ascii_digit())) {
        return Err(UrlError::IpLiteral);
    }
    Ok(host)
}

fn parse_port(raw: &str) -> Result<u16, UrlError> {
    if raw.is_empty() || raw.len() > 5 || !raw.chars().all(|c| c.is_ascii_digit()) {
        return Err(UrlError::BadPort);
    }
    match raw.parse::<u16>() {
        Ok(0) | Err(_) => Err(UrlError::BadPort),
        Ok(p) => Ok(p),
    }
}

/// Splits `host[:port]`.
fn split_host_port(authority: &str) -> Result<(&str, Option<&str>), UrlError> {
    if authority.contains('@') {
        return Err(UrlError::Userinfo);
    }
    match authority.rsplit_once(':') {
        Some((h, p)) if !authority.starts_with('[') => Ok((h, Some(p))),
        _ => Ok((authority, None)),
    }
}

/// The set of origins a script may reach.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HttpPolicy {
    origins: Vec<Origin>,
    /// Tests only: `http://127.0.0.1:<port>` entries are honoured.
    loopback_http: bool,
}

impl HttpPolicy {
    /// Parses allowlist entries: `host`, `host:port`, `https://host[:port]` and, only with
    /// `loopback_http` (tests), `http://127.0.0.1:port`. Entries that do not parse are returned
    /// in the second value (never silently widened). Wildcards, IP literals (https), paths and
    /// userinfo are rejected.
    pub fn from_entries<S: AsRef<str>>(entries: &[S], loopback_http: bool) -> (Self, Vec<String>) {
        let mut origins = Vec::new();
        let mut rejected = Vec::new();
        for e in entries {
            match Self::parse_entry(e.as_ref().trim(), loopback_http) {
                Ok(o) => {
                    if !origins.contains(&o) {
                        origins.push(o);
                    }
                }
                Err(_) => rejected.push(e.as_ref().to_string()),
            }
        }
        origins.sort();
        (Self { origins, loopback_http }, rejected)
    }

    fn parse_entry(e: &str, loopback_http: bool) -> Result<Origin, UrlError> {
        if e.is_empty() || e.len() > 300 || !e.is_ascii() || e.chars().any(|c| c.is_control() || c == ' ') {
            return Err(UrlError::Malformed);
        }
        let lower = e.to_ascii_lowercase();
        let (https, rest) = if let Some(r) = lower.strip_prefix("https://") {
            (true, r)
        } else if let Some(r) = lower.strip_prefix("http://") {
            (false, r)
        } else if lower.contains("://") {
            return Err(UrlError::Scheme);
        } else {
            (true, lower.as_str())
        };
        if rest.contains(['/', '?', '#', '\\', '*', '%']) {
            return Err(UrlError::Malformed);
        }
        let (h, p) = split_host_port(rest)?;
        if !https {
            // Plain http is for a loopback test server only, and only when the flag says so.
            if !loopback_http || h != "127.0.0.1" {
                return Err(UrlError::Scheme);
            }
            let port = parse_port(p.ok_or(UrlError::BadPort)?)?;
            return Ok(Origin { https: false, host: h.to_string(), port });
        }
        let host = parse_host(h)?;
        let port = match p {
            Some(p) => parse_port(p)?,
            None => 443,
        };
        Ok(Origin { https: true, host, port })
    }

    /// The origins that are on both lists: this policy narrowed to what the page asks for.
    /// Entries of `page` that do not parse never widen anything.
    pub fn intersect_page<S: AsRef<str>>(&self, page: &[S]) -> Self {
        let (wanted, _) = Self::from_entries(page, self.loopback_http);
        let origins = self.origins.iter().filter(|o| wanted.origins.contains(o)).cloned().collect();
        Self { origins, loopback_http: self.loopback_http }
    }

    pub fn origins(&self) -> &[Origin] {
        &self.origins
    }

    pub fn is_empty(&self) -> bool {
        self.origins.is_empty()
    }

    /// Validates `url` and returns it in normalised form (`scheme://host[:port]/path?query`,
    /// host lower-cased, default port dropped), built from the parsed parts so a parser
    /// differential in the embedder cannot reach another host.
    pub fn check_url(&self, url: &str) -> Result<String, UrlError> {
        if url.is_empty() || url.len() > HTTP_MAX_URL {
            return Err(UrlError::Malformed);
        }
        if !url.is_ascii() || url.chars().any(|c| c.is_control() || matches!(c, ' ' | '\\' | '#' | '"' | '<' | '>')) {
            return Err(UrlError::Malformed);
        }
        let (scheme, rest) = url.split_once("://").ok_or(UrlError::Scheme)?;
        let https = match scheme.to_ascii_lowercase().as_str() {
            "https" => true,
            "http" if self.loopback_http => false,
            _ => return Err(UrlError::Scheme),
        };
        let cut = rest.find(['/', '?']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(cut);
        if authority.contains('%') {
            return Err(UrlError::Malformed);
        }
        let (h, p) = split_host_port(authority)?;
        let (host, port) = if https {
            (parse_host(h)?, match p { Some(p) => parse_port(p)?, None => 443 })
        } else {
            let h = h.to_ascii_lowercase();
            if h != "127.0.0.1" {
                return Err(UrlError::Scheme);
            }
            (h, parse_port(p.ok_or(UrlError::BadPort)?)?)
        };
        let origin = Origin { https, host, port };
        if !self.origins.contains(&origin) {
            return Err(UrlError::NotAllowed);
        }
        let tail = if tail.is_empty() || tail.starts_with('?') { format!("/{tail}") } else { tail.to_string() };
        Ok(format!("{}{tail}", origin.to_url_prefix()))
    }
}

// ---------------------------------------------------------------------------------------------
// host:http@1: request validation
// ---------------------------------------------------------------------------------------------

const FORBIDDEN_HEADERS: &[&str] = &[
    "host",
    "content-length",
    "connection",
    "keep-alive",
    "upgrade",
    "te",
    "trailer",
    "transfer-encoding",
    "cookie",
    "cookie2",
    "origin",
    "referer",
    "user-agent",
    "date",
    "dnt",
    "expect",
    "via",
    "accept-charset",
    "accept-encoding",
    "set-cookie",
];

/// Parses `"Name: value"` lines. Names are lower-cased. `Err` = malformed or forbidden.
pub fn parse_headers(raw: &str) -> Result<Vec<(String, String)>, ()> {
    let mut out: Vec<(String, String)> = Vec::new();
    if raw.is_empty() {
        return Ok(out);
    }
    for line in raw.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            continue;
        }
        let (name, value) = line.split_once(':').ok_or(())?;
        let name = name.trim().to_ascii_lowercase();
        let value = value.trim();
        if name.is_empty()
            || name.len() > 64
            || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            || FORBIDDEN_HEADERS.contains(&name.as_str())
            || name.starts_with("proxy-")
            || name.starts_with("sec-")
            || name.starts_with("access-control-")
            || name.starts_with("x-http-method")
        {
            return Err(());
        }
        // ASCII printable plus tab: no CR, LF, NUL or other controls, nothing a header parser
        // could read as a second header.
        if value.len() > HTTP_MAX_HEADER_VALUE || !value.chars().all(|c| c == '\t' || (' '..='~').contains(&c)) {
            return Err(());
        }
        if out.iter().any(|(n, _)| *n == name) || out.len() >= HTTP_MAX_HEADERS {
            return Err(());
        }
        out.push((name, value.to_string()));
    }
    Ok(out)
}

/// Request limits. Defaults suit a chat API; tests shrink them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HttpLimits {
    pub max_in_flight: usize,
    pub max_request_body: usize,
    /// Total response body (bytes) before the request is aborted with error 3.
    pub max_response_body: usize,
    pub timeout_ms: i64,
    /// Requests per `rate_window_ms`.
    pub rate_max: usize,
    pub rate_window_ms: i64,
}

impl Default for HttpLimits {
    fn default() -> Self {
        Self {
            max_in_flight: 4,
            max_request_body: 64 * 1024,
            max_response_body: 512 * 1024,
            timeout_ms: 120_000,
            rate_max: 30,
            rate_window_ms: 60_000,
        }
    }
}

/// Event kinds of `OnEvent`.
pub const KIND_HEAD: i32 = 1;
pub const KIND_DATA: i32 = 2;
pub const KIND_END: i32 = 3;
pub const KIND_ERROR: i32 = 4;

/// Error codes (the `status` of a kind 4 event).
pub const ERR_NETWORK: i32 = 1;
pub const ERR_TIMEOUT: i32 = 2;
pub const ERR_TOO_LARGE: i32 = 3;
pub const ERR_REDIRECT: i32 = 4;
pub const ERR_BAD_RESPONSE: i32 = 6;

/// What the embedder is asked to do.
#[derive(Clone, Debug, PartialEq)]
pub enum HttpOut {
    Fetch { id: u64, method: String, url: String, headers: Vec<(String, String)>, body: String, stream: bool, timeout_ms: i64 },
    Cancel { id: u64 },
}

/// What the embedder reports back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HttpIn {
    /// The response head arrived (`status` is the HTTP status).
    Head { status: u16 },
    /// A piece of the body, already decoded to text (UTF-8).
    Data(String),
    /// The body is complete.
    End,
    /// The request failed (`ERR_*`).
    Error(i32),
}

#[derive(Debug)]
struct ReqEntry {
    closure: u32,
    stream: bool,
    deadline_ms: i64,
    /// The whole body received so far (`read` is a pure function of it: idempotent).
    body: String,
    head_seen: bool,
    /// A Data event is queued and not yet delivered (coalesces further data).
    data_queued: bool,
    /// The last event (End/Error) was queued: nothing more is accepted.
    finished: bool,
    /// The last event was delivered: the entry only waits to be reaped.
    delivered_final: bool,
}

#[derive(Debug)]
struct QueuedEv {
    handle: u32,
    kind: i32,
    status: i32,
}

/// The live state of one instance's `host:http` capability, shared with the controller.
pub struct HttpInstState {
    epoch: u32,
    policy: Option<HttpPolicy>,
    limits: HttpLimits,
    now_ms: i64,
    reqs: HandleTable<ReqEntry>,
    events: VecDeque<QueuedEv>,
    releases: VecDeque<u32>,
    outbox: Vec<HttpOut>,
    rate: VecDeque<i64>,
    allow_events: bool,
    retired: Arc<Mutex<Vec<u64>>>,
}

const MAX_HTTP_RELEASES: usize = 256;

/// Largest request id (`epoch` 20 bits, handle 31 bits: below 2^51, exact in a JS number).
fn make_id(epoch: u32, handle: u32) -> u64 {
    (u64::from(epoch & 0xF_FFFF) << 31) | u64::from(handle & 0x7FFF_FFFF)
}

impl HttpInstState {
    fn new(epoch: u32, seed: u64, policy: Option<HttpPolicy>, limits: HttpLimits, now_ms: i64, retired: Arc<Mutex<Vec<u64>>>) -> Self {
        Self {
            epoch,
            policy,
            limits,
            now_ms,
            reqs: HandleTable::new(32, seed ^ 0xC2B2_AE3D_27D4_EB4F),
            events: VecDeque::new(),
            releases: VecDeque::new(),
            outbox: Vec::new(),
            rate: VecDeque::new(),
            allow_events: false,
            retired,
        }
    }

    /// A state with no capability behind it (tests, and the unavailable case).
    #[cfg(test)]
    fn for_test(policy: Option<HttpPolicy>, limits: HttpLimits) -> Self {
        Self::new(1, 7, policy, limits, 0, Arc::new(Mutex::new(Vec::new())))
    }

    pub fn set_now_ms(&mut self, now_ms: i64) {
        self.now_ms = now_ms;
    }

    pub fn set_allow_events(&mut self, on: bool) {
        self.allow_events = on;
    }

    /// Events or releases wait for the guest.
    pub fn has_pending_work(&self) -> bool {
        !self.events.is_empty() || !self.releases.is_empty()
    }

    pub fn has_pending_releases(&self) -> bool {
        !self.releases.is_empty()
    }

    /// The earliest moment the host must look again: now when work is queued, else the first
    /// request deadline.
    pub fn next_deadline_ms(&self) -> Option<i64> {
        if self.has_pending_work() {
            return Some(self.now_ms);
        }
        self.reqs.iter().filter(|(_, e)| !e.finished).map(|(_, e)| e.deadline_ms).min()
    }

    fn push_release(&mut self, closure: u32) -> Result<(), HostError> {
        if self.releases.len() >= MAX_HTTP_RELEASES {
            return Err(HostError::QueueFull(format!("more than {MAX_HTTP_RELEASES} http closures waiting for release")));
        }
        self.releases.push_back(closure);
        Ok(())
    }

    fn in_flight(&self) -> usize {
        self.reqs.iter().filter(|(_, e)| !e.delivered_final).count()
    }

    /// Validates and queues a request. `Err(status)`; the closure is released on every error.
    #[allow(clippy::too_many_arguments)]
    pub fn request(
        &mut self,
        method: &str,
        url: &str,
        headers: &str,
        body: &str,
        stream: bool,
        closure: u32,
    ) -> Result<u32, HostError> {
        let res = self.try_request(method, url, headers, body, stream, closure);
        if res.is_err() {
            self.push_release(closure)?;
        }
        res
    }

    fn try_request(
        &mut self,
        method: &str,
        url: &str,
        headers: &str,
        body: &str,
        stream: bool,
        closure: u32,
    ) -> Result<u32, HostError> {
        let Some(policy) = &self.policy else {
            return Err(HostError::Status(STATUS_UNAVAILABLE));
        };
        if !matches!(method, "GET" | "POST" | "PUT" | "PATCH" | "DELETE") {
            return Err(HostError::Status(STATUS_NOT_FOUND_OR_BAD_REQUEST));
        }
        let url = policy.check_url(url).map_err(|e| HostError::Status(e.status()))?;
        let headers = parse_headers(headers).map_err(|()| HostError::Status(STATUS_NOT_FOUND_OR_BAD_REQUEST))?;
        if body.len() > self.limits.max_request_body {
            return Err(HostError::Status(STATUS_LIMIT));
        }
        if method == "GET" && !body.is_empty() {
            return Err(HostError::Status(STATUS_NOT_FOUND_OR_BAD_REQUEST));
        }
        self.reap();
        if self.in_flight() >= self.limits.max_in_flight {
            return Err(HostError::Status(STATUS_LIMIT));
        }
        while self.rate.front().is_some_and(|t| self.now_ms - *t >= self.limits.rate_window_ms) {
            self.rate.pop_front();
        }
        if self.rate.len() >= self.limits.rate_max {
            return Err(HostError::Status(STATUS_LIMIT));
        }
        let entry = ReqEntry {
            closure,
            stream,
            deadline_ms: self.now_ms.saturating_add(self.limits.timeout_ms),
            body: String::new(),
            head_seen: false,
            data_queued: false,
            finished: false,
            delivered_final: false,
        };
        let Some(handle) = self.reqs.insert(entry) else {
            return Err(HostError::Status(STATUS_LIMIT));
        };
        self.rate.push_back(self.now_ms);
        self.outbox.push(HttpOut::Fetch {
            id: make_id(self.epoch, handle),
            method: method.to_string(),
            url,
            headers,
            body: body.to_string(),
            stream,
            timeout_ms: self.limits.timeout_ms,
        });
        Ok(handle)
    }

    /// The body bytes from `offset` on, at most [`HTTP_READ_CHUNK`], ending on a character
    /// boundary; empty when nothing is there yet. A pure function of the body received so far
    /// (the out-buffer protocol may call a host function twice). `offset` must be a character
    /// boundary the host handed out before (a previous offset plus the lengths returned).
    pub fn read(&mut self, handle: u32, offset: i32) -> Result<String, HostError> {
        let e = self.reqs.get(handle).ok_or(HostError::Denied)?;
        let off = usize::try_from(offset).map_err(|_| HostError::Status(STATUS_NOT_FOUND_OR_BAD_REQUEST))?;
        if off > e.body.len() || !e.body.is_char_boundary(off) {
            return Err(HostError::Status(STATUS_NOT_FOUND_OR_BAD_REQUEST));
        }
        let mut end = (off + HTTP_READ_CHUNK).min(e.body.len());
        while !e.body.is_char_boundary(end) {
            end -= 1;
        }
        Ok(e.body[off..end].to_string())
    }

    pub fn cancel(&mut self, handle: u32) -> Result<(), HostError> {
        let e = self.reqs.remove(handle).ok_or(HostError::Denied)?;
        self.events.retain(|q| q.handle != handle);
        if !e.delivered_final {
            self.push_release(e.closure)?;
            if !e.finished {
                self.outbox.push(HttpOut::Cancel { id: make_id(self.epoch, handle) });
            }
        }
        Ok(())
    }

    /// Reaps entries whose last event was delivered.
    fn reap(&mut self) {
        let done: Vec<u32> = self.reqs.iter().filter(|(_, e)| e.delivered_final).map(|(h, _)| h).collect();
        for h in done {
            self.reqs.remove(h);
        }
    }

    fn finish(&mut self, handle: u32, kind: i32, status: i32, cancel_fetch: bool) {
        let Some(e) = self.reqs.get_mut(handle) else { return };
        if e.finished {
            return;
        }
        e.finished = true;
        self.events.push_back(QueuedEv { handle, kind, status });
        if cancel_fetch {
            self.outbox.push(HttpOut::Cancel { id: make_id(self.epoch, handle) });
        }
    }

    /// Feeds one embedder report. Stale ids (another instance, a cancelled or unknown request)
    /// are ignored. Returns whether it was accepted.
    pub fn deliver(&mut self, id: u64, ev: HttpIn) -> bool {
        if (id >> 31) != u64::from(self.epoch & 0xF_FFFF) {
            return false;
        }
        let handle = (id & 0x7FFF_FFFF) as u32;
        let max_total = self.limits.max_response_body;
        let Some(e) = self.reqs.get_mut(handle) else { return false };
        if e.finished {
            return false;
        }
        match ev {
            HttpIn::Head { status } => {
                if e.head_seen {
                    return false;
                }
                e.head_seen = true;
                if (300..400).contains(&status) {
                    // Never follow, never surface: a redirect could name any host.
                    self.finish(handle, KIND_ERROR, ERR_REDIRECT, true);
                } else {
                    self.events.push_back(QueuedEv { handle, kind: KIND_HEAD, status: i32::from(status) });
                }
            }
            HttpIn::Data(s) => {
                if !e.head_seen {
                    // Data before the head is a broken embedder: refuse the request.
                    self.finish(handle, KIND_ERROR, ERR_BAD_RESPONSE, true);
                    return true;
                }
                e.body.push_str(&s);
                if e.body.len() > max_total {
                    e.body.clear();
                    self.finish(handle, KIND_ERROR, ERR_TOO_LARGE, true);
                    return true;
                }
                if e.stream && !e.data_queued && !s.is_empty() {
                    e.data_queued = true;
                    self.events.push_back(QueuedEv { handle, kind: KIND_DATA, status: 0 });
                }
            }
            HttpIn::End => {
                if !e.head_seen {
                    self.finish(handle, KIND_ERROR, ERR_BAD_RESPONSE, true);
                    return true;
                }
                if !e.stream && !e.body.is_empty() && !e.data_queued {
                    e.data_queued = true;
                    self.events.push_back(QueuedEv { handle, kind: KIND_DATA, status: 0 });
                }
                self.finish(handle, KIND_END, 0, false);
            }
            HttpIn::Error(code) => {
                self.finish(handle, KIND_ERROR, code.clamp(1, 99), false);
            }
        }
        true
    }

    /// Times out requests whose deadline passed (error 2, and the embedder is told to abort).
    pub fn expire(&mut self, now_ms: i64) {
        self.now_ms = now_ms;
        let due: Vec<u32> = self.reqs.iter().filter(|(_, e)| !e.finished && e.deadline_ms <= now_ms).map(|(h, _)| h).collect();
        for h in due {
            self.finish(h, KIND_ERROR, ERR_TIMEOUT, true);
        }
    }

    /// The embedder's work list, in order.
    pub fn take_outbox(&mut self) -> Vec<HttpOut> {
        std::mem::take(&mut self.outbox)
    }

    fn next_event(&mut self) -> Option<CallbackEvent> {
        // Finished requests are NOT reaped here: a script may still `read` the body after the
        // last event (the chat reads a big answer slice by slice from timers). They are reaped
        // when a new request needs the slot.
        if !self.allow_events || !self.releases.is_empty() {
            return None;
        }
        while let Some(q) = self.events.pop_front() {
            let Some(e) = self.reqs.get_mut(q.handle) else { continue };
            if q.kind == KIND_DATA {
                e.data_queued = false;
            }
            let closure = e.closure;
            if q.kind == KIND_END || q.kind == KIND_ERROR {
                e.delivered_final = true;
                let _ = self.push_release(closure);
            }
            return Some(CallbackEvent {
                callback: "OnEvent".to_string(),
                closure,
                args: vec![Value::I32(q.handle as i32), Value::I32(q.kind), Value::I32(q.status)],
            });
        }
        None
    }
}

impl Drop for HttpInstState {
    fn drop(&mut self) {
        // In-flight fetches of a dropped instance (reload, navigation) must be aborted.
        let ids: Vec<u64> = self.reqs.iter().filter(|(_, e)| !e.finished).map(|(h, _)| make_id(self.epoch, h)).collect();
        if !ids.is_empty() {
            self.retired.lock().extend(ids);
        }
    }
}

/// Registers `host:http@1`.
pub struct HttpProvider {
    interface: Interface,
    next_policy: Mutex<Option<HttpPolicy>>,
    limits: Mutex<HttpLimits>,
    now_ms: Mutex<i64>,
    epoch: AtomicU32,
    pending: Mutex<Option<Arc<Mutex<HttpInstState>>>>,
    retired: Arc<Mutex<Vec<u64>>>,
}

impl HttpProvider {
    pub fn new(interface: Interface) -> Arc<Self> {
        Arc::new(Self {
            interface,
            next_policy: Mutex::new(None),
            limits: Mutex::new(HttpLimits::default()),
            now_ms: Mutex::new(0),
            epoch: AtomicU32::new(0),
            pending: Mutex::new(None),
            retired: Arc::new(Mutex::new(Vec::new())),
        })
    }

    /// The policy the NEXT instance gets (`None` = unavailable).
    pub fn prepare_next(&self, policy: Option<HttpPolicy>) {
        *self.next_policy.lock() = policy;
    }

    pub fn set_limits(&self, limits: HttpLimits) {
        *self.limits.lock() = limits;
    }

    pub fn set_now_ms(&self, now_ms: i64) {
        *self.now_ms.lock() = now_ms;
    }

    pub fn clear_pending(&self) {
        *self.pending.lock() = None;
    }

    pub fn take_pending(&self) -> Option<Arc<Mutex<HttpInstState>>> {
        self.pending.lock().take()
    }

    /// Ids of fetches whose instance is gone.
    pub fn take_retired(&self) -> Vec<u64> {
        std::mem::take(&mut *self.retired.lock())
    }
}

impl CapabilityProvider for HttpProvider {
    fn interface(&self) -> &Interface {
        &self.interface
    }

    fn instantiate(&self, ctx: &oxiscript_runtime::capability::InstanceCtx) -> Box<dyn Capability> {
        let epoch = self.epoch.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
        let state = Arc::new(Mutex::new(HttpInstState::new(
            epoch,
            ctx.seed,
            self.next_policy.lock().clone(),
            *self.limits.lock(),
            *self.now_ms.lock(),
            Arc::clone(&self.retired),
        )));
        *self.pending.lock() = Some(Arc::clone(&state));
        Box::new(HttpCap { state })
    }
}

struct HttpCap {
    state: Arc<Mutex<HttpInstState>>,
}

impl Capability for HttpCap {
    fn call(&mut self, func: &IdlFn, args: &[Value]) -> Result<Option<Value>, HostError> {
        let mut st = self.state.lock();
        match func.name.as_str() {
            "request" => {
                let closure = i32_arg(args, 5)? as u32;
                // The closure is consumed by this call: a malformed argument list still has to
                // release it.
                let (method, url, headers, body) = match (str_arg(args, 0), str_arg(args, 1), str_arg(args, 2), str_arg(args, 3)) {
                    (Ok(a), Ok(b), Ok(c), Ok(d)) => (a, b, c, d),
                    _ => {
                        let _ = st.push_release(closure);
                        return Err(HostError::Trap("http: expected str arguments".to_string()));
                    }
                };
                let stream = i32_arg(args, 4)? != 0;
                st.request(method, url, headers, body, stream, closure).map(|h| Some(Value::I32(h as i32)))
            }
            "read" => st.read(i32_arg(args, 0)? as u32, i32_arg(args, 1)?).map(|s| Some(Value::Str(s))),
            "cancel" => st.cancel(i32_arg(args, 0)? as u32).map(|()| None),
            other => Err(HostError::Trap(format!("http: unexpected call `{other}`"))),
        }
    }

    fn take_events(&mut self, max: usize) -> Vec<CallbackEvent> {
        let mut st = self.state.lock();
        let mut out = Vec::new();
        while out.len() < max.min(8) {
            match st.next_event() {
                Some(ev) => {
                    out.push(ev);
                    // A final event queues a release; releases are drained before further events.
                    if st.has_pending_releases() {
                        break;
                    }
                }
                None => break,
            }
        }
        out
    }

    fn take_releases(&mut self, max: usize) -> Vec<u32> {
        let mut st = self.state.lock();
        let n = max.min(st.releases.len());
        st.releases.drain(..n).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(entries: &[&str]) -> HttpPolicy {
        let (p, rej) = HttpPolicy::from_entries(entries, false);
        assert!(rej.is_empty(), "{rej:?}");
        p
    }

    const G: &str = "generativelanguage.googleapis.com";

    #[test]
    fn allows_exact_https_host_and_normalises() {
        let p = policy(&[G]);
        assert_eq!(p.check_url(&format!("https://{G}/v1beta/models/x:streamGenerateContent?alt=sse")).unwrap(), format!("https://{G}/v1beta/models/x:streamGenerateContent?alt=sse"));
        // case and the explicit default port fold away
        assert_eq!(p.check_url("HTTPS://GenerativeLanguage.GoogleAPIs.com:443").unwrap(), format!("https://{G}/"));
        assert_eq!(p.check_url(&format!("https://{G}?a=1")).unwrap(), format!("https://{G}/?a=1"));
    }

    #[test]
    fn refuses_other_hosts_suffixes_and_lookalikes() {
        let p = policy(&[G]);
        for u in [
            "https://evil.example/".to_string(),
            format!("https://x.{G}/"),
            format!("https://{G}.evil.example/"),
            format!("https://evil.example/{G}"),
            format!("https://evil.example?{G}"),
            format!("https://evil{G}/"),
        ] {
            assert_eq!(p.check_url(&u), Err(UrlError::NotAllowed), "{u}");
        }
    }

    #[test]
    fn refuses_trailing_dot_userinfo_ip_and_ports() {
        let p = policy(&[G]);
        assert_eq!(p.check_url(&format!("https://{G}./")), Err(UrlError::BadHost));
        assert_eq!(p.check_url(&format!("https://user@{G}/")), Err(UrlError::Userinfo));
        assert_eq!(p.check_url(&format!("https://user:pw@{G}/")), Err(UrlError::Userinfo));
        assert_eq!(p.check_url(&format!("https://evil.example@{G}/")), Err(UrlError::Userinfo));
        assert_eq!(p.check_url(&format!("https://{G}@evil.example/")), Err(UrlError::Userinfo));
        for ip in ["https://127.0.0.1/", "https://8.8.8.8/", "https://[::1]/", "https://0x7f.1/", "https://2130706433/", "https://127.1/"] {
            assert!(matches!(p.check_url(ip), Err(UrlError::IpLiteral | UrlError::BadHost)), "{ip}");
        }
        // another port is another origin
        assert_eq!(p.check_url(&format!("https://{G}:8443/")), Err(UrlError::NotAllowed));
        assert_eq!(p.check_url(&format!("https://{G}:/")), Err(UrlError::BadPort));
        assert_eq!(p.check_url(&format!("https://{G}:0/")), Err(UrlError::BadPort));
        assert_eq!(p.check_url(&format!("https://{G}:99999/")), Err(UrlError::BadPort));
        assert_eq!(p.check_url(&format!("https://{G}:44a/")), Err(UrlError::BadPort));
    }

    #[test]
    fn refuses_plain_http_other_schemes_and_odd_characters() {
        let p = policy(&[G]);
        for u in [
            format!("http://{G}/"),
            format!("ftp://{G}/"),
            format!("//{G}/"),
            format!("javascript:alert(1)//{G}"),
            format!("https://{G}/a b"),
            format!("https://{G}/a\\b"),
            format!("https:\\\\{G}/"),
            format!("https://{G}/a#frag"),
            format!("https://{G}/\n"),
            format!("https://{G}/%0d%0a").replace("%0d%0a", "\r\nX: y"),
            format!("https://{G}%2f@evil.example/"),
            format!("https://{G}%00.evil.example/"),
            format!("https://{G}\u{FF0F}evil.example/"),
            String::new(),
            "x".repeat(HTTP_MAX_URL + 1),
        ] {
            assert!(p.check_url(&u).is_err(), "{u:?}");
        }
        assert_eq!(p.check_url(&format!("http://{G}/")), Err(UrlError::Scheme));
    }

    #[test]
    fn idn_must_be_punycode() {
        // an allowlist entry in Unicode is refused (never silently converted)
        let (p, rej) = HttpPolicy::from_entries(&["b\u{fc}cher.example", "xn--bcher-kva.example"], false);
        assert_eq!(rej, vec!["b\u{fc}cher.example".to_string()]);
        assert!(p.check_url("https://xn--bcher-kva.example/").is_ok());
        assert_eq!(p.check_url("https://b\u{fc}cher.example/"), Err(UrlError::Malformed));
        // a homoglyph of the allowed host is a different, refused host
        assert_eq!(policy(&[G]).check_url("https://generativelanguage.googleapis.c\u{3bf}m/"), Err(UrlError::Malformed));
    }

    #[test]
    fn allowlist_entries_are_strict() {
        let (p, rej) = HttpPolicy::from_entries(
            &[
                "*.example.com",
                "example.com/path",
                "user@example.com",
                "https://",
                "localhost",
                "127.0.0.1",
                "http://127.0.0.1:8080",
                "http://example.com",
                "ftp://example.com",
                "example.com.",
                "example.com:0",
                "exa mple.com",
                "[::1]",
                "ok.example.com",
                "OK.Example.com",
                "other.example.com:8443",
            ],
            false,
        );
        assert_eq!(rej.len(), 13, "{rej:?}");
        assert_eq!(p.origins().len(), 2);
        assert!(p.origins().iter().any(|o| o.host == "ok.example.com" && o.port == 443));
        assert!(p.origins().iter().any(|o| o.host == "other.example.com" && o.port == 8443));
        // the same list with ports is a different origin
        assert!(p.check_url("https://other.example.com:8443/x").is_ok());
        assert_eq!(p.check_url("https://other.example.com/x"), Err(UrlError::NotAllowed));
    }

    #[test]
    fn loopback_http_only_with_the_test_flag() {
        let (off, rej) = HttpPolicy::from_entries(&["http://127.0.0.1:9000"], false);
        assert_eq!(rej.len(), 1);
        assert_eq!(off.check_url("http://127.0.0.1:9000/x"), Err(UrlError::Scheme));
        let (on, rej) = HttpPolicy::from_entries(&["http://127.0.0.1:9000"], true);
        assert!(rej.is_empty());
        assert_eq!(on.check_url("http://127.0.0.1:9000/x").unwrap(), "http://127.0.0.1:9000/x");
        assert_eq!(on.check_url("http://127.0.0.1:9001/x"), Err(UrlError::NotAllowed));
        assert_eq!(on.check_url("http://127.0.0.2:9000/x"), Err(UrlError::Scheme));
        assert_eq!(on.check_url("http://localhost:9000/x"), Err(UrlError::Scheme));
        assert_eq!(on.check_url("https://127.0.0.1:9000/x"), Err(UrlError::IpLiteral));
    }

    #[test]
    fn page_list_only_narrows() {
        let op = policy(&[G, "b.example.com"]);
        let narrowed = op.intersect_page(&[G, "evil.example", "*.example.com"]);
        assert_eq!(narrowed.origins().len(), 1);
        assert!(narrowed.check_url(&format!("https://{G}/")).is_ok());
        assert_eq!(narrowed.check_url("https://b.example.com/"), Err(UrlError::NotAllowed));
        // a page that asks for nothing valid reaches nothing
        assert!(op.intersect_page::<&str>(&[]).is_empty());
    }

    #[test]
    fn header_parsing() {
        let h = parse_headers("Content-Type: application/json\nx-goog-api-key: abc").unwrap();
        assert_eq!(h, vec![("content-type".into(), "application/json".into()), ("x-goog-api-key".into(), "abc".into())]);
        for bad in [
            "Host: evil.example",
            "Cookie: a=b",
            "Origin: https://x",
            "Content-Length: 1",
            "Proxy-Authorization: x",
            "Sec-Fetch-Mode: x",
            "X-HTTP-Method-Override: DELETE",
            "NoColon",
            "X: a\u{0}b",
            "X: caf\u{e9}",
            "X: a\rb: c",
            ": empty",
            "Bad Name: x",
            "A: 1\nA: 2",
        ] {
            assert!(parse_headers(bad).is_err(), "{bad:?}");
        }
        let many: String = (0..=HTTP_MAX_HEADERS).map(|i| format!("x-h{i}: v\n")).collect();
        assert!(parse_headers(&many).is_err());
        assert!(parse_headers(&format!("x: {}", "a".repeat(HTTP_MAX_HEADER_VALUE + 1))).is_err());
    }

    // ---- the request state machine -------------------------------------------------------

    fn st(limits: HttpLimits) -> HttpInstState {
        HttpInstState::for_test(Some(policy(&[G])), limits)
    }
    fn url(path: &str) -> String {
        format!("https://{G}{path}")
    }
    fn req(s: &mut HttpInstState, stream: bool, closure: u32) -> u32 {
        s.request("POST", &url("/v1/x"), "x-goog-api-key: k", "{}", stream, closure).unwrap()
    }
    fn id_of(s: &mut HttpInstState) -> u64 {
        match s.take_outbox().remove(0) {
            HttpOut::Fetch { id, .. } => id,
            other => panic!("{other:?}"),
        }
    }
    fn drain(s: &mut HttpInstState) -> Vec<(i32, i32)> {
        s.set_allow_events(true);
        let mut out = Vec::new();
        while let Some(ev) = s.next_event() {
            let Value::I32(k) = ev.args[1] else { panic!() };
            let Value::I32(st) = ev.args[2] else { panic!() };
            out.push((k, st));
            // the runtime would drain the release here
            s.releases.clear();
        }
        out
    }

    #[test]
    fn unavailable_without_policy_and_closure_is_released() {
        let mut s = HttpInstState::for_test(None, HttpLimits::default());
        assert_eq!(s.request("GET", &url("/"), "", "", false, 42).unwrap_err(), HostError::Status(STATUS_UNAVAILABLE));
        assert_eq!(s.releases.iter().copied().collect::<Vec<_>>(), vec![42]);
        assert!(s.take_outbox().is_empty());
    }

    #[test]
    fn bad_requests_get_statuses_and_release_the_closure() {
        let mut s = st(HttpLimits::default());
        let big = "x".repeat(64 * 1024 + 1);
        let cases: Vec<(&str, String, &str, &str, i32)> = vec![
            ("TRACE", url("/"), "", "", 16),
            ("get", url("/"), "", "", 16),
            ("GET", "https://evil.example/".into(), "", "", 17),
            ("GET", format!("http://{G}/"), "", "", 16),
            ("GET", url("/"), "Host: x", "", 16),
            ("GET", url("/"), "", "body", 16),
            ("POST", url("/"), "", &big, 18),
        ];
        for (i, (m, u, h, b, want)) in cases.iter().enumerate() {
            let e = s.request(m, u, h, b, false, 100 + i as u32).unwrap_err();
            assert_eq!(e, HostError::Status(*want), "case {i}");
        }
        assert_eq!(s.releases.len(), cases.len());
        assert!(s.take_outbox().is_empty());
        assert_eq!(s.in_flight(), 0);
    }

    #[test]
    fn stream_delivers_head_data_end_in_order_and_releases_once() {
        let mut s = st(HttpLimits::default());
        let h = req(&mut s, true, 7);
        let id = id_of(&mut s);
        assert!(s.deliver(id, HttpIn::Head { status: 200 }));
        assert!(s.deliver(id, HttpIn::Data("ab".into())));
        assert!(s.deliver(id, HttpIn::Data("cd".into())), "second chunk coalesces into one Data event");
        assert!(s.deliver(id, HttpIn::End));
        assert_eq!(drain(&mut s), vec![(KIND_HEAD, 200), (KIND_DATA, 0), (KIND_END, 0)]);
        // the closure was queued for release exactly once (drain() clears; check via a fresh run)
        let mut s = st(HttpLimits::default());
        let h2 = req(&mut s, true, 9);
        let id = id_of(&mut s);
        s.deliver(id, HttpIn::Head { status: 200 });
        s.deliver(id, HttpIn::End);
        s.set_allow_events(true);
        while s.next_event().is_some() {}
        assert_eq!(s.releases.iter().copied().collect::<Vec<_>>(), vec![9]);
        let _ = (h, h2);
    }

    #[test]
    fn read_is_idempotent_and_chunks_on_char_boundaries() {
        let mut s = st(HttpLimits::default());
        let h = req(&mut s, true, 1);
        let id = id_of(&mut s);
        s.deliver(id, HttpIn::Head { status: 200 });
        let text = "\u{105}".repeat(HTTP_READ_CHUNK); // 2 bytes each: 64 KiB
        s.deliver(id, HttpIn::Data(text.clone()));
        let a = s.read(h, 0).unwrap();
        assert_eq!(a, s.read(h, 0).unwrap(), "reading twice gives the same chunk");
        assert!(a.len() <= HTTP_READ_CHUNK && a.len() % 2 == 0);
        let b = s.read(h, a.len() as i32).unwrap();
        assert_eq!(a.len() + b.len(), text.len());
        assert_eq!(s.read(h, text.len() as i32).unwrap(), "");
        // offsets inside a character, beyond the end or negative are refused
        assert!(s.read(h, 1).is_err() && s.read(h, text.len() as i32 + 1).is_err() && s.read(h, -1).is_err());
    }

    #[test]
    fn non_stream_delivers_the_whole_body_once() {
        let mut s = st(HttpLimits::default());
        req(&mut s, false, 1);
        let id = id_of(&mut s);
        s.deliver(id, HttpIn::Head { status: 200 });
        s.deliver(id, HttpIn::Data("a".into()));
        s.deliver(id, HttpIn::Data("b".into()));
        s.deliver(id, HttpIn::End);
        assert_eq!(drain(&mut s), vec![(KIND_HEAD, 200), (KIND_DATA, 0), (KIND_END, 0)]);
    }

    #[test]
    fn redirects_are_never_surfaced() {
        for status in [301u16, 302, 303, 307, 308] {
            let mut s = st(HttpLimits::default());
            req(&mut s, false, 1);
            let id = id_of(&mut s);
            assert!(s.deliver(id, HttpIn::Head { status }));
            assert!(!s.deliver(id, HttpIn::Data("<a href=https://evil.example>".into())), "{status}: nothing after a redirect is accepted");
            assert_eq!(drain(&mut s), vec![(KIND_ERROR, ERR_REDIRECT)]);
            assert!(matches!(s.take_outbox().as_slice(), [HttpOut::Cancel { .. }]));
        }
        // a 304 or 4xx is an ordinary response
        let mut s = st(HttpLimits::default());
        req(&mut s, false, 1);
        let id = id_of(&mut s);
        s.deliver(id, HttpIn::Head { status: 429 });
        assert_eq!(drain(&mut s)[0], (KIND_HEAD, 429));
    }

    #[test]
    fn response_size_limits_abort_the_request() {
        let limits = HttpLimits { max_response_body: 10, ..HttpLimits::default() };
        let mut s = st(limits);
        req(&mut s, true, 1);
        let id = id_of(&mut s);
        s.deliver(id, HttpIn::Head { status: 200 });
        s.deliver(id, HttpIn::Data("12345678".into()));
        s.deliver(id, HttpIn::Data("12345678".into()));
        assert!(!s.deliver(id, HttpIn::End), "nothing is accepted after the abort");
        let evs = drain(&mut s);
        assert_eq!(*evs.last().unwrap(), (KIND_ERROR, ERR_TOO_LARGE));
        assert!(s.take_outbox().iter().any(|o| matches!(o, HttpOut::Cancel { .. })));
    }

    #[test]
    fn timeouts_are_deterministic_and_cancel_the_fetch() {
        let limits = HttpLimits { timeout_ms: 1000, ..HttpLimits::default() };
        let mut s = st(limits);
        req(&mut s, true, 1);
        let id = id_of(&mut s);
        assert_eq!(s.next_deadline_ms(), Some(1000));
        s.expire(999);
        assert!(drain(&mut s).is_empty());
        s.expire(1000);
        assert_eq!(drain(&mut s), vec![(KIND_ERROR, ERR_TIMEOUT)]);
        assert_eq!(s.take_outbox(), vec![HttpOut::Cancel { id }]);
        // a late answer from the embedder is ignored
        assert!(!s.deliver(id, HttpIn::Head { status: 200 }));
        assert_eq!(s.next_deadline_ms(), None);
    }

    #[test]
    fn in_flight_and_rate_limits() {
        let mut s = st(HttpLimits { max_in_flight: 2, ..HttpLimits::default() });
        req(&mut s, false, 1);
        req(&mut s, false, 2);
        assert_eq!(s.request("GET", &url("/"), "", "", false, 3).unwrap_err(), HostError::Status(STATUS_LIMIT));
        // finishing one frees a slot once its last event was delivered
        let outs = s.take_outbox();
        let HttpOut::Fetch { id, .. } = &outs[0] else { panic!() };
        s.deliver(*id, HttpIn::Error(ERR_NETWORK));
        s.releases.clear(); // the runtime drains the refused request's release first
        assert_eq!(drain(&mut s), vec![(KIND_ERROR, ERR_NETWORK)]);
        req(&mut s, false, 4);

        let mut s = st(HttpLimits { rate_max: 3, rate_window_ms: 1000, max_in_flight: 100, ..HttpLimits::default() });
        for i in 0..3 {
            s.set_now_ms(i * 10);
            s.request("GET", &url("/"), "", "", false, 1).unwrap();
        }
        s.set_now_ms(500);
        assert_eq!(s.request("GET", &url("/"), "", "", false, 1).unwrap_err(), HostError::Status(STATUS_LIMIT));
        s.set_now_ms(1000);
        s.request("GET", &url("/"), "", "", false, 1).unwrap();
    }

    #[test]
    fn cancel_purges_events_releases_once_and_aborts_the_fetch() {
        let mut s = st(HttpLimits::default());
        let h = req(&mut s, true, 5);
        let id = id_of(&mut s);
        s.deliver(id, HttpIn::Head { status: 200 });
        s.cancel(h).unwrap();
        assert_eq!(s.take_outbox(), vec![HttpOut::Cancel { id }]);
        assert_eq!(s.releases.iter().copied().collect::<Vec<_>>(), vec![5]);
        assert!(drain(&mut s).is_empty(), "no event for a cancelled request");
        assert_eq!(s.cancel(h).unwrap_err(), HostError::Denied);
        assert!(!s.deliver(id, HttpIn::End));
    }

    #[test]
    fn stale_ids_of_another_instance_are_ignored() {
        let mut a = HttpInstState::new(1, 7, Some(policy(&[G])), HttpLimits::default(), 0, Arc::new(Mutex::new(Vec::new())));
        let mut b = HttpInstState::new(2, 7, Some(policy(&[G])), HttpLimits::default(), 0, Arc::new(Mutex::new(Vec::new())));
        a.request("GET", &url("/"), "", "", false, 1).unwrap();
        b.request("GET", &url("/"), "", "", false, 1).unwrap();
        let ia = id_of(&mut a);
        let ib = id_of(&mut b);
        assert_ne!(ia, ib);
        assert!(!b.deliver(ia, HttpIn::Head { status: 200 }), "an id of instance 1 never reaches instance 2");
        assert!(!a.deliver(ib, HttpIn::Head { status: 200 }));
        assert!(a.deliver(ia, HttpIn::Head { status: 200 }));
        assert!(ia < (1u64 << 53) && ib < (1u64 << 53), "ids are exact in a JS number");
    }

    #[test]
    fn dropping_an_instance_retires_its_in_flight_fetches() {
        let retired = Arc::new(Mutex::new(Vec::new()));
        let mut s = HttpInstState::new(3, 7, Some(policy(&[G])), HttpLimits::default(), 0, Arc::clone(&retired));
        s.request("GET", &url("/"), "", "", false, 1).unwrap();
        let id = id_of(&mut s);
        drop(s);
        assert_eq!(*retired.lock(), vec![id]);
    }

    #[test]
    fn data_before_head_is_a_bad_response() {
        let mut s = st(HttpLimits::default());
        req(&mut s, true, 1);
        let id = id_of(&mut s);
        s.deliver(id, HttpIn::Data("x".into()));
        assert_eq!(drain(&mut s), vec![(KIND_ERROR, ERR_BAD_RESPONSE)]);
    }

    // ---- storage -------------------------------------------------------------------------

    fn app(backend: &Arc<MemoryStorage>, page: &str) -> AppStorage {
        AppStorage::new(backend.clone(), &storage_namespace(page))
    }

    #[test]
    fn storage_namespaces_do_not_collide_and_share_across_mobile() {
        assert_eq!(storage_namespace("demos/chat.thtml"), "demos/chat");
        assert_eq!(storage_namespace("demos/chat_mobile.thtml"), "demos/chat");
        assert_eq!(storage_namespace("demos/chat_mobile"), "demos/chat");
        assert_eq!(storage_namespace("a.b:c"), "a~2eb~3ac");
        let m = Arc::new(MemoryStorage::new());
        let (a, b) = (app(&m, "app/one"), app(&m, "app/two"));
        a.set("key", "A").unwrap();
        b.set("key", "B").unwrap();
        assert_eq!(a.get("key").unwrap(), "A");
        assert_eq!(b.get("key").unwrap(), "B");
        a.remove("key").unwrap();
        assert_eq!(a.get("key"), Err(STATUS_NOT_FOUND_OR_BAD_REQUEST));
        assert_eq!(b.get("key").unwrap(), "B");
        // a key cannot reach into another prefix, and the app never sees foreign backend keys
        m.set("oxiterm_app_token", "secret").unwrap();
        assert_eq!(a.get("oxiterm_app_token"), Err(STATUS_NOT_FOUND_OR_BAD_REQUEST));
        assert_eq!(app(&m, "demos/chat").get("../two:key"), Err(STATUS_NOT_FOUND_OR_BAD_REQUEST));
        let c1 = app(&m, "demos/chat");
        c1.set("k", "v").unwrap();
        assert_eq!(app(&m, "demos/chat_mobile").get("k").unwrap(), "v");
        // `a.b` and `a` + key `b.c` style collisions cannot happen: `:` ends the namespace
        let x = app(&m, "a");
        x.set("b:c", "1").unwrap();
        assert_eq!(app(&m, "a_b").get("c"), Err(STATUS_NOT_FOUND_OR_BAD_REQUEST));
    }

    #[test]
    fn storage_caps() {
        let m = Arc::new(MemoryStorage::new());
        let a = app(&m, "app");
        assert_eq!(a.set("", "x"), Err(STATUS_BAD_KEY_OR_DENIED_HOST));
        assert_eq!(a.set(&"k".repeat(STORAGE_MAX_KEY + 1), "x"), Err(STATUS_BAD_KEY_OR_DENIED_HOST));
        assert_eq!(a.set("a\nb", "x"), Err(STATUS_BAD_KEY_OR_DENIED_HOST));
        assert_eq!(a.get(""), Err(STATUS_BAD_KEY_OR_DENIED_HOST));
        a.set("max", &"v".repeat(STORAGE_MAX_VALUE)).unwrap();
        assert_eq!(a.set("big", &"v".repeat(STORAGE_MAX_VALUE + 1)), Err(STATUS_LIMIT));
        // 16 KiB * 3 + keys fits 64 KiB, the fourth does not
        a.set("v2", &"v".repeat(STORAGE_MAX_VALUE)).unwrap();
        a.set("v3", &"v".repeat(STORAGE_MAX_VALUE)).unwrap();
        assert_eq!(a.set("v4", &"v".repeat(STORAGE_MAX_VALUE)), Err(STATUS_LIMIT));
        // overwriting replaces the old size
        a.set("v3", "small").unwrap();
        a.set("v4", &"v".repeat(STORAGE_MAX_VALUE - 100)).unwrap();
        // other apps have their own quota
        app(&m, "other").set("x", &"v".repeat(STORAGE_MAX_VALUE)).unwrap();
        // key count
        let m2 = Arc::new(MemoryStorage::new());
        let b = app(&m2, "many");
        for i in 0..STORAGE_MAX_KEYS {
            b.set(&format!("k{i}"), "1").unwrap();
        }
        assert_eq!(b.set("one-more", "1"), Err(STATUS_LIMIT));
        b.set("k0", "2").unwrap();
        b.remove("k1").unwrap();
        b.set("one-more", "1").unwrap();
    }

    #[test]
    fn storage_without_backend_is_unavailable_and_failures_do_not_panic() {
        #[derive(Debug)]
        struct Broken;
        impl StorageBackend for Broken {
            fn get(&self, _: &str) -> Result<Option<String>, StorageError> {
                Err(StorageError::Unavailable)
            }
            fn set(&self, _: &str, _: &str) -> Result<(), StorageError> {
                Err(StorageError::Quota)
            }
            fn remove(&self, _: &str) -> Result<(), StorageError> {
                Err(StorageError::Unavailable)
            }
            fn keys(&self) -> Result<Vec<String>, StorageError> {
                Ok(Vec::new())
            }
            fn persistent(&self) -> bool {
                false
            }
        }
        let a = AppStorage::new(Arc::new(Broken), "x");
        assert_eq!(a.get("k"), Err(STATUS_UNAVAILABLE));
        assert_eq!(a.set("k", "v"), Err(STATUS_LIMIT));
        assert_eq!(a.remove("k"), Err(STATUS_UNAVAILABLE));
        assert!(!a.persistent());
    }
}
